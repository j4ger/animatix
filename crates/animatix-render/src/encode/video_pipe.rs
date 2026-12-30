//! Subprocess FFmpeg video export.
//!
//! Streams raw RGBA frames directly from `render_frames_streaming_*` into an
//! `ffmpeg` child process over stdin, keeping one warm GPU context across the
//! entire render and muxing any timeline/composition `Audio` segments and soft
//! `Captions` subtitle tracks in a single pass without requiring FFmpeg C
//! development headers at build time.

use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use animatix::composition::Composition;
use animatix::renderer::text::transcript::SubtitleFormat;
use animatix::timeline::{AudioSegment, DebugRenderOptions, SubtitleTrack, Timeline};
use tracing::info;

use super::audio_mix::{PreparedAudioMix, append_audio_stream_metadata, prepare_audio_mix};
use super::ffmpeg_sidecar::{self, FfmpegCapabilities};
use super::impls::{normalize_iso639_2_language, window_subtitle_tracks};
use super::video_chapters::{
    VideoFrameRange, chapter_metadata, video_chapter_frame_ranges, video_frame_count,
};
use crate::encode::impls::encode_worker_count;
use crate::encode::{ExportError, ExportOptions, ExportSettings, H264Preset, VideoCodec};
use crate::render_pipeline::{
    render_frames_streaming_composition_range_with_transparency,
    render_frames_streaming_composition_with_transparency,
    render_frames_streaming_with_transparency,
};

/// Render a single timeline to a video file via the FFmpeg sidecar binary.
pub fn render_video_timeline(
    timeline: Timeline,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    output_file: &Path,
) -> Result<(), ExportError> {
    render_video_timeline_with_options(
        timeline,
        width,
        height,
        fps,
        duration,
        output_file,
        DebugRenderOptions::default(),
        ExportOptions::default(),
    )
}

/// Render a single timeline to a video file via the FFmpeg sidecar binary.
pub fn render_video_timeline_with_options(
    timeline: Timeline,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    output_file: &Path,
    debug_options: DebugRenderOptions,
    options: ExportOptions<'_>,
) -> Result<(), ExportError> {
    encode_video_pipe(
        VideoSource::Timeline(&timeline),
        width,
        height,
        fps,
        duration,
        output_file,
        debug_options,
        options,
    )
}

/// Render a multi-scene composition to a video file via the FFmpeg sidecar binary.
pub fn render_video_composition(
    composition: &Composition,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    output_file: &Path,
) -> Result<(), ExportError> {
    render_video_composition_with_options(
        composition,
        width,
        height,
        fps,
        duration,
        output_file,
        DebugRenderOptions::default(),
        ExportOptions::default(),
    )
}

/// Render a multi-scene composition to a video file via the FFmpeg sidecar binary.
pub fn render_video_composition_with_options(
    composition: &Composition,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    output_file: &Path,
    debug_options: DebugRenderOptions,
    options: ExportOptions<'_>,
) -> Result<(), ExportError> {
    encode_video_pipe(
        VideoSource::Composition(composition, None),
        width,
        height,
        fps,
        duration,
        output_file,
        debug_options,
        options,
    )
}

/// Render a single named scene chapter from a composition on the full video's frame grid.
pub fn render_video_chapter_with_options(
    composition: &Composition,
    scene: &str,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    output_file: &Path,
    debug_options: DebugRenderOptions,
    options: ExportOptions<'_>,
) -> Result<(), ExportError> {
    let chapters = video_chapter_frame_ranges(composition, fps, duration)?;
    let Some((_, range)) = chapters.iter().find(|(name, _)| *name == scene) else {
        let available = chapters.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ");
        return Err(ExportError::VideoEncode(format!(
            "Unknown scene '{scene}'. Available scenes are {available}."
        )));
    };
    if range.is_empty() {
        return Err(ExportError::VideoEncode(format!(
            "Scene '{scene}' has no frames at {fps} FPS within the export duration"
        )));
    }
    encode_video_pipe(
        VideoSource::Composition(composition, Some(*range)),
        width,
        height,
        fps,
        duration,
        output_file,
        debug_options,
        options,
    )
}

enum VideoSource<'a> {
    Timeline(&'a Timeline),
    Composition(&'a Composition, Option<VideoFrameRange>),
}

fn audio_segments(source: &VideoSource<'_>) -> Vec<AudioSegment> {
    match source {
        VideoSource::Timeline(timeline) => timeline.audio_segments().to_vec(),
        VideoSource::Composition(composition, _) => composition.audio_segments(),
    }
}

fn subtitle_tracks_for_window(
    source: &VideoSource<'_>,
    window: Range<f64>,
    duration: f64,
) -> Vec<SubtitleTrack> {
    let raw = match source {
        VideoSource::Timeline(timeline) => {
            let limit = timeline.declared_duration_seconds().unwrap_or_else(|| {
                duration
                    .max(timeline.playback_duration_seconds())
                    .max(timeline.caption_end_seconds())
            });
            timeline.subtitle_tracks(limit)
        },
        VideoSource::Composition(composition, _) => composition.subtitle_tracks(),
    };
    window_subtitle_tracks(&raw, window)
}

struct StagedSubtitles {
    _dir: tempfile::TempDir,
    files: Vec<(PathBuf, SubtitleTrack)>,
    demuxer: &'static str,
    codec: &'static str,
}

fn stage_subtitle_inputs(
    tracks: Vec<SubtitleTrack>,
    use_vp9: bool,
) -> Result<Option<StagedSubtitles>, ExportError> {
    if tracks.is_empty() {
        return Ok(None);
    }
    let dir = tempfile::tempdir().map_err(|err| {
        ExportError::VideoEncode(format!("cannot create subtitle staging dir: {err}"))
    })?;
    let (format, ext, demuxer, codec) = if use_vp9 {
        (SubtitleFormat::Vtt, "vtt", "webvtt", "webvtt")
    } else {
        (SubtitleFormat::Srt, "srt", "srt", "mov_text")
    };
    let mut files = Vec::with_capacity(tracks.len());
    for (idx, track) in tracks.into_iter().enumerate() {
        let path = dir.path().join(format!("sub_{idx}.{ext}"));
        std::fs::write(&path, format.encode(&track.cues)).map_err(|err| {
            ExportError::VideoEncode(format!(
                "cannot write staged subtitle {}: {err}",
                path.display()
            ))
        })?;
        files.push((path, track));
    }
    Ok(Some(StagedSubtitles {
        _dir: dir,
        files,
        demuxer,
        codec,
    }))
}

fn stage_chapter_metadata(
    ext: &str,
    source: &VideoSource<'_>,
    fps: u32,
    duration: f64,
) -> Result<Option<(tempfile::TempDir, PathBuf)>, ExportError> {
    if !matches!(ext, "mp4" | "mov") {
        return Ok(None);
    }
    let VideoSource::Composition(composition, None) = source else {
        return Ok(None);
    };
    let chapters: Vec<_> = video_chapter_frame_ranges(composition, fps, duration)?
        .into_iter()
        .filter(|(_, range)| !range.is_empty())
        .collect();
    if chapters.len() <= 1 {
        return Ok(None);
    }
    let dir = tempfile::tempdir().map_err(|err| {
        ExportError::VideoEncode(format!("cannot create chapter metadata dir: {err}"))
    })?;
    let meta_path = dir.path().join("chapters.ffmeta");
    std::fs::write(&meta_path, chapter_metadata(&chapters, fps))
        .map_err(|err| ExportError::VideoEncode(format!("cannot write chapter metadata: {err}")))?;
    Ok(Some((dir, meta_path)))
}

fn append_mux_inputs_and_maps(
    cmd: &mut Command,
    mode: ResolvedVideoMode,
    settings: &ExportSettings,
    caps: Option<&FfmpegCapabilities>,
    use_vp9: bool,
    audio_mix: Option<&PreparedAudioMix>,
    subtitles: Option<&StagedSubtitles>,
    chapter_meta_path: Option<&Path>,
) {
    let audio_input_count = audio_mix.map_or(0, |mix| mix.inputs.len());
    if let Some(mix) = audio_mix {
        for (idx, input) in mix.inputs.iter().enumerate() {
            if mix.looped.get(idx).copied().unwrap_or(false) {
                cmd.args(["-stream_loop", "-1"]);
            }
            cmd.arg("-i").arg(input);
        }
    }
    let sub_base_idx = 1 + audio_input_count;
    let sub_count = subtitles.map_or(0, |s| s.files.len());
    if let Some(subs) = subtitles {
        for (path, _) in &subs.files {
            cmd.args(["-f", subs.demuxer, "-i"]).arg(path);
        }
    }
    if let Some(meta_path) = chapter_meta_path {
        cmd.args(["-f", "ffmetadata", "-i"]).arg(meta_path);
    }

    if let Some(mix) = audio_mix {
        cmd.args(["-filter_complex", &mix.filter_complex]);
    }
    cmd.args(["-map", "0:v:0"]);
    if let Some(mix) = audio_mix {
        for stream in &mix.streams {
            cmd.args(["-map", &stream.pad]);
        }
    }
    for idx in 0..sub_count {
        cmd.args(["-map", &format!("{}:s:0", sub_base_idx + idx)]);
    }
    if chapter_meta_path.is_some() {
        let meta_idx = sub_base_idx + sub_count;
        cmd.args(["-map_chapters", &meta_idx.to_string()]);
    }

    configure_video_codec_args(cmd, mode, settings, caps);
    if let Some(mix) = audio_mix {
        if use_vp9 {
            cmd.args(["-c:a", "libopus", "-b:a", "128k"]);
        } else {
            cmd.args(["-c:a", "aac", "-b:a", "192k"]);
        }
        append_audio_stream_metadata(cmd, &mix.streams);
    }
    if let Some(subs) = subtitles {
        cmd.args(["-c:s", subs.codec]);
        for (idx, (_, track)) in subs.files.iter().enumerate() {
            let iso = track.language.as_deref().map(normalize_iso639_2_language).unwrap_or("und");
            let title = track.language.as_deref().unwrap_or(&track.label);
            cmd.args([&format!("-metadata:s:s:{idx}"), &format!("language={iso}")]);
            cmd.args([&format!("-metadata:s:s:{idx}"), &format!("title={title}")]);
            cmd.args([
                &format!("-metadata:s:s:{idx}"),
                &format!("handler_name={title}"),
            ]);
            let disp = if idx == 0 { "default" } else { "0" };
            cmd.args([&format!("-disposition:s:{idx}"), disp]);
        }
    }
}

fn h264_preset_name(preset: H264Preset) -> &'static str {
    match preset {
        H264Preset::Ultrafast => "ultrafast",
        H264Preset::Superfast => "superfast",
        H264Preset::Veryfast => "veryfast",
        H264Preset::Faster => "faster",
        H264Preset::Fast => "fast",
        H264Preset::Medium => "medium",
        H264Preset::Slow => "slow",
        H264Preset::Slower => "slower",
        H264Preset::Veryslow => "veryslow",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResolvedVideoMode {
    Vp9 { transparent: bool },
    ProRes4444,
    H264,
}

fn resolve_video_mode(
    ext: &str,
    settings: &ExportSettings,
) -> Result<ResolvedVideoMode, ExportError> {
    if settings.transparent {
        match (ext, settings.video_codec) {
            ("webm", VideoCodec::Auto | VideoCodec::Vp9) => {
                Ok(ResolvedVideoMode::Vp9 { transparent: true })
            },
            ("mov", VideoCodec::Auto | VideoCodec::ProRes4444) => Ok(ResolvedVideoMode::ProRes4444),
            ("webm", other) => Err(ExportError::VideoEncode(format!(
                "Transparent WebM export requires codec 'auto' or 'vp9', got '{other}'"
            ))),
            ("mov", other) => Err(ExportError::VideoEncode(format!(
                "Transparent MOV export requires codec 'auto' or 'prores_4444', got '{other}'"
            ))),
            (other_ext, _) => Err(ExportError::VideoEncode(format!(
                "Transparent video export is only supported for .webm (VP9) and .mov (ProRes 4444), got '.{other_ext}'"
            ))),
        }
    } else if ext == "webm" || settings.video_codec == VideoCodec::Vp9 {
        Ok(ResolvedVideoMode::Vp9 { transparent: false })
    } else if settings.video_codec == VideoCodec::ProRes4444 {
        if ext != "mov" {
            return Err(ExportError::VideoEncode(format!(
                "Codec 'prores_4444' requires a .mov container, got '.{ext}'"
            )));
        }
        Ok(ResolvedVideoMode::ProRes4444)
    } else {
        Ok(ResolvedVideoMode::H264)
    }
}

fn configure_video_codec_args(
    cmd: &mut Command,
    mode: ResolvedVideoMode,
    settings: &ExportSettings,
    caps: Option<&FfmpegCapabilities>,
) {
    match mode {
        ResolvedVideoMode::Vp9 { transparent } => {
            let vp9 = caps.and_then(|c| c.best_vp9_encoder()).unwrap_or("libvpx-vp9");
            if transparent {
                cmd.args([
                    "-c:v",
                    vp9,
                    "-crf",
                    "30",
                    "-b:v",
                    "0",
                    "-pix_fmt",
                    "yuva420p",
                    "-auto-alt-ref",
                    "0",
                ]);
            } else {
                cmd.args([
                    "-c:v", vp9, "-crf", "30", "-b:v", "0", "-pix_fmt", "yuv420p",
                ]);
            }
        },
        ResolvedVideoMode::ProRes4444 => {
            cmd.args([
                "-c:v",
                "prores_ks",
                "-profile:v",
                "4",
                "-vendor",
                "apl0",
                "-bits_per_mb",
                "8000",
                "-pix_fmt",
                "yuva444p10le",
            ]);
        },
        ResolvedVideoMode::H264 => match settings.video_codec {
            VideoCodec::H264Nvenc => {
                cmd.args([
                    "-c:v",
                    "h264_nvenc",
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                ]);
            },
            VideoCodec::H264Vaapi => {
                cmd.args([
                    "-vf",
                    "format=nv12,hwupload",
                    "-c:v",
                    "h264_vaapi",
                    "-movflags",
                    "+faststart",
                ]);
            },
            VideoCodec::Auto | VideoCodec::Libx264 | VideoCodec::Vp9 | VideoCodec::ProRes4444 => {
                let sw = if settings.video_codec == VideoCodec::Libx264 {
                    "libx264"
                } else {
                    caps.and_then(|c| c.best_mp4_software_encoder()).unwrap_or("libx264")
                };
                match sw {
                    "libx264" => {
                        cmd.args([
                            "-c:v",
                            "libx264",
                            "-preset",
                            h264_preset_name(settings.h264_preset),
                            "-crf",
                            "18",
                            "-pix_fmt",
                            "yuv420p",
                            "-movflags",
                            "+faststart",
                        ]);
                    },
                    "libopenh264" => {
                        cmd.args([
                            "-c:v",
                            "libopenh264",
                            "-b:v",
                            "6M",
                            "-pix_fmt",
                            "yuv420p",
                            "-movflags",
                            "+faststart",
                        ]);
                    },
                    other => {
                        cmd.args([
                            "-c:v",
                            other,
                            "-q:v",
                            "3",
                            "-pix_fmt",
                            "yuv420p",
                            "-movflags",
                            "+faststart",
                        ]);
                    },
                }
            },
        },
    }
}

fn encode_video_pipe(
    source: VideoSource<'_>,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    output_file: &Path,
    debug_options: DebugRenderOptions,
    options: ExportOptions<'_>,
) -> Result<(), ExportError> {
    let ExportOptions {
        settings,
        progress,
        cancel,
        skip_audio,
        skip_subtitles,
        ..
    } = options;

    if width == 0 || height == 0 {
        return Err(ExportError::VideoEncode("Video width and height must be positive".into()));
    }
    let full_frames = video_frame_count(duration, fps)?;
    let chapter = match source {
        VideoSource::Composition(_, range) => range,
        VideoSource::Timeline(_) => None,
    };
    let total_frames = chapter.map_or(full_frames, VideoFrameRange::len);
    let media_window = match chapter {
        Some(r) => {
            (f64::from(r.start_frame()) / f64::from(fps))
                ..(f64::from(r.end_frame()) / f64::from(fps))
        },
        None => 0.0..duration,
    };

    let ext = output_file
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| "mp4".to_owned());
    let mode = resolve_video_mode(&ext, &settings)?;
    let suffix = format!(".{ext}");
    let output = super::output::StagedOutput::new(output_file, ".animatix-", &suffix)?;

    let ffmpeg_bin = ffmpeg_sidecar::resolve_ffmpeg().map_err(ExportError::VideoEncode)?;
    let caps = ffmpeg_sidecar::probe_capabilities(&ffmpeg_bin).ok();
    info!(
        "Resolved FFmpeg sidecar: {} [source={}, sanitize_appimage_env={}]",
        ffmpeg_bin.path.display(),
        ffmpeg_bin.source,
        ffmpeg_bin.sanitize_appimage_env,
    );

    let use_vp9 = matches!(mode, ResolvedVideoMode::Vp9 { .. });
    let audio_sr = if use_vp9 { 48_000 } else { 44_100 };
    let audio_mix = if skip_audio {
        None
    } else {
        let segments = audio_segments(&source);
        prepare_audio_mix(
            &segments,
            media_window.clone(),
            1,
            audio_sr,
            chapter.is_none(),
            |event| options.warn(event),
        )?
    };
    let staged_subtitles = if skip_subtitles {
        None
    } else {
        let tracks = subtitle_tracks_for_window(&source, media_window, duration);
        stage_subtitle_inputs(tracks, use_vp9)?
    };
    let chapter_meta_dir = stage_chapter_metadata(&ext, &source, fps, duration)?;

    let mut cmd = ffmpeg_sidecar::command_for(&ffmpeg_bin);
    cmd.arg("-y").args(["-hide_banner", "-loglevel", "error"]);
    if mode == ResolvedVideoMode::H264 && settings.video_codec == VideoCodec::H264Vaapi {
        cmd.args(["-vaapi_device", "/dev/dri/renderD128"]);
    }
    cmd.args(["-f", "rawvideo"])
        .args(["-pixel_format", "rgba"])
        .args(["-video_size", &format!("{width}x{height}")])
        .args(["-framerate", &fps.to_string()])
        .args(["-i", "pipe:0"]);

    append_mux_inputs_and_maps(
        &mut cmd,
        mode,
        &settings,
        caps.as_ref(),
        use_vp9,
        audio_mix.as_ref(),
        staged_subtitles.as_ref(),
        chapter_meta_dir.as_ref().map(|(_, p)| p.as_path()),
    );

    cmd.arg(output.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child_guard = ChildKillGuard::new(cmd.spawn().map_err(|err| {
        ExportError::VideoEncode(format!(
            "failed to spawn ffmpeg ({}): {err}",
            ffmpeg_bin.path.display()
        ))
    })?);
    let stderr_handle = spawn_bounded_stderr_reader(
        child_guard.child_mut().and_then(|c| c.stderr.take()),
        MAX_STDERR_TAIL_BYTES,
    );
    let mut stdin = child_guard
        .child_mut()
        .and_then(|c| c.stdin.take())
        .ok_or_else(|| ExportError::VideoEncode("failed to open ffmpeg stdin pipe".into()))?;

    let num_threads = encode_worker_count(&settings);
    info!("Encoding {total_frames} frames via ffmpeg pipe (single GPU device, readback ring)...");

    let encode_frame = |frame: usize, scene_frame: crate::offscreen::RenderedFrame| {
        stdin.write_all(&scene_frame.rgba).map_err(|err| {
            ExportError::VideoEncode(format!("failed writing frame {frame} to ffmpeg: {err}"))
        })?;
        Ok(())
    };

    let render_res = match source {
        VideoSource::Timeline(timeline) => render_frames_streaming_with_transparency(
            timeline,
            width,
            height,
            fps,
            total_frames,
            num_threads,
            debug_options,
            settings.transparent,
            progress,
            cancel,
            encode_frame,
        ),
        VideoSource::Composition(composition, None) => {
            render_frames_streaming_composition_with_transparency(
                composition,
                width,
                height,
                fps,
                total_frames,
                num_threads,
                debug_options,
                settings.transparent,
                progress,
                cancel,
                encode_frame,
            )
        },
        VideoSource::Composition(composition, Some(range)) => {
            render_frames_streaming_composition_range_with_transparency(
                composition,
                width,
                height,
                fps,
                range.start_frame(),
                range.len(),
                num_threads,
                debug_options,
                settings.transparent,
                progress,
                cancel,
                encode_frame,
            )
        },
    };

    drop(stdin);
    if let Err(err) = render_res {
        child_guard.kill_and_reap();
        let _ = stderr_handle.join();
        drop(staged_subtitles);
        drop(chapter_meta_dir);
        return Err(err);
    }

    let status = child_guard
        .wait()
        .map_err(|err| ExportError::VideoEncode(format!("failed waiting for ffmpeg: {err}")))?;
    let stderr = stderr_handle
        .join()
        .unwrap_or_else(|_| "<stderr reader thread panicked>".to_string());

    drop(staged_subtitles);
    drop(chapter_meta_dir);

    if !status.success() {
        return Err(ExportError::VideoEncode(format!(
            "ffmpeg exited with {status}: {}",
            stderr.trim()
        )));
    }

    output.finish(cancel)?;
    info!("Video render complete!");
    Ok(())
}

const MAX_STDERR_TAIL_BYTES: usize = 64 * 1024;

struct ChildKillGuard(Option<std::process::Child>);

impl ChildKillGuard {
    fn new(child: std::process::Child) -> Self {
        Self(Some(child))
    }

    fn child_mut(&mut self) -> Option<&mut std::process::Child> {
        self.0.as_mut()
    }

    fn kill_and_reap(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        let mut child = self.0.take().expect("ChildKillGuard waited more than once");
        child.wait()
    }
}

impl Drop for ChildKillGuard {
    fn drop(&mut self) {
        self.kill_and_reap();
    }
}

fn spawn_bounded_stderr_reader(
    stderr: Option<std::process::ChildStderr>,
    max_tail_bytes: usize,
) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        use std::collections::VecDeque;
        use std::io::Read as _;

        let Some(mut stderr) = stderr else {
            return String::new();
        };
        let cap = max_tail_bytes.max(1);
        let mut tail = VecDeque::with_capacity(cap.min(8 * 1024));
        let mut truncated_bytes = 0u64;
        let mut chunk = [0u8; 8 * 1024];
        loop {
            match stderr.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let slice = &chunk[..n];
                    if slice.len() >= cap {
                        truncated_bytes += (tail.len() + slice.len() - cap) as u64;
                        tail.clear();
                        tail.extend(&slice[slice.len() - cap..]);
                    } else {
                        let overflow = (tail.len() + slice.len()).saturating_sub(cap);
                        if overflow > 0 {
                            truncated_bytes += overflow as u64;
                            drop(tail.drain(..overflow));
                        }
                        tail.extend(slice);
                    }
                },
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let bytes: Vec<u8> = tail.into_iter().collect();
        let body = String::from_utf8_lossy(&bytes);
        if truncated_bytes > 0 {
            format!("[... truncated {truncated_bytes} earlier bytes ...]\n{body}")
        } else {
            body.into_owned()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix::renderer::text::transcript::SubtitleCue;

    fn args_vec(cmd: &Command) -> Vec<String> {
        cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn transparent_webm_uses_vp9_yuva420p_and_disables_alt_ref() {
        let settings = ExportSettings {
            transparent: true,
            ..ExportSettings::default()
        };
        let mode = resolve_video_mode("webm", &settings).expect("webm transparent mode");
        assert_eq!(mode, ResolvedVideoMode::Vp9 { transparent: true });
        let mut cmd = Command::new("ffmpeg");
        configure_video_codec_args(&mut cmd, mode, &settings, None);
        let args = args_vec(&cmd);
        assert!(args.windows(2).any(|w| w == ["-pix_fmt", "yuva420p"]));
        assert!(args.windows(2).any(|w| w == ["-auto-alt-ref", "0"]));
    }

    #[test]
    fn transparent_mov_uses_prores_4444_yuva444p10le() {
        let settings = ExportSettings {
            transparent: true,
            ..ExportSettings::default()
        };
        let mode = resolve_video_mode("mov", &settings).expect("mov transparent mode");
        assert_eq!(mode, ResolvedVideoMode::ProRes4444);
        let mut cmd = Command::new("ffmpeg");
        configure_video_codec_args(&mut cmd, mode, &settings, None);
        let args = args_vec(&cmd);
        assert!(args.windows(2).any(|w| w == ["-c:v", "prores_ks"]));
        assert!(args.windows(2).any(|w| w == ["-profile:v", "4"]));
        assert!(args.windows(2).any(|w| w == ["-pix_fmt", "yuva444p10le"]));
    }

    #[test]
    fn transparent_rejects_mp4_and_h264_codecs() {
        let mp4_settings = ExportSettings {
            transparent: true,
            ..ExportSettings::default()
        };
        assert!(resolve_video_mode("mp4", &mp4_settings).is_err());

        let nvenc_settings = ExportSettings {
            transparent: true,
            video_codec: VideoCodec::H264Nvenc,
            ..ExportSettings::default()
        };
        assert!(resolve_video_mode("webm", &nvenc_settings).is_err());
        assert!(resolve_video_mode("mov", &nvenc_settings).is_err());

        let vp9_mov_settings = ExportSettings {
            transparent: true,
            video_codec: VideoCodec::Vp9,
            ..ExportSettings::default()
        };
        assert!(resolve_video_mode("mov", &vp9_mov_settings).is_err());
    }

    #[test]
    fn mux_args_map_soft_subtitles_and_iso_language_tags_for_mp4_and_webm() {
        let tracks = vec![
            SubtitleTrack {
                label: "subs_en".into(),
                language: Some("en-US".into()),
                cues: vec![SubtitleCue {
                    start_s: 0.0,
                    end_s: 1.0,
                    text: "Hello".into(),
                }],
            },
            SubtitleTrack {
                label: "subs_zh".into(),
                language: Some("zh-CN".into()),
                cues: vec![SubtitleCue {
                    start_s: 0.0,
                    end_s: 1.0,
                    text: "你好".into(),
                }],
            },
        ];

        let mp4_subs = stage_subtitle_inputs(tracks.clone(), false).unwrap().unwrap();
        let mut mp4_cmd = Command::new("ffmpeg");
        append_mux_inputs_and_maps(
            &mut mp4_cmd,
            ResolvedVideoMode::H264,
            &ExportSettings::default(),
            None,
            false,
            None,
            Some(&mp4_subs),
            None,
        );
        let mp4_args = args_vec(&mp4_cmd);
        assert!(mp4_args.windows(2).any(|w| w == ["-c:s", "mov_text"]));
        assert!(mp4_args.windows(2).any(|w| w == ["-metadata:s:s:0", "language=eng"]));
        assert!(mp4_args.windows(2).any(|w| w == ["-metadata:s:s:1", "language=zho"]));
        assert!(mp4_args.windows(2).any(|w| w == ["-disposition:s:0", "default"]));
        assert!(mp4_args.windows(2).any(|w| w == ["-disposition:s:1", "0"]));

        let webm_subs = stage_subtitle_inputs(tracks, true).unwrap().unwrap();
        let mut webm_cmd = Command::new("ffmpeg");
        append_mux_inputs_and_maps(
            &mut webm_cmd,
            ResolvedVideoMode::Vp9 { transparent: false },
            &ExportSettings::default(),
            None,
            true,
            None,
            Some(&webm_subs),
            None,
        );
        let webm_args = args_vec(&webm_cmd);
        assert!(webm_args.windows(2).any(|w| w == ["-f", "webvtt"]));
        assert!(webm_args.windows(2).any(|w| w == ["-c:s", "webvtt"]));
        assert!(webm_args.windows(2).any(|w| w == ["-metadata:s:s:0", "language=eng"]));
        assert!(webm_args.windows(2).any(|w| w == ["-metadata:s:s:1", "language=zho"]));
    }

    #[cfg(unix)]
    #[test]
    fn stderr_reader_drains_large_stream_without_deadlock_and_preserves_tail() {
        let child = Command::new("sh")
            .args([
                "-c",
                "dd if=/dev/zero bs=1024 count=256 >&2 2>/dev/null; cat >/dev/null; echo FINAL_FATAL_MARKER >&2; exit 1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn sh");
        let mut guard = ChildKillGuard::new(child);
        let reader =
            spawn_bounded_stderr_reader(guard.child_mut().and_then(|c| c.stderr.take()), 8 * 1024);
        let mut stdin = guard.child_mut().and_then(|c| c.stdin.take()).expect("stdin");
        let frame = vec![0u8; 64 * 1024];
        for _ in 0..8 {
            stdin.write_all(&frame).expect("write frame while stderr floods");
        }
        drop(stdin);
        let status = guard.wait().expect("wait");
        assert!(!status.success());
        let captured = reader.join().expect("join stderr reader");
        assert!(captured.contains("truncated"));
        assert!(captured.contains("FINAL_FATAL_MARKER"));
    }

    #[cfg(unix)]
    #[test]
    fn child_kill_guard_terminates_running_process_on_drop() {
        let start = std::time::Instant::now();
        {
            let child = Command::new("sh")
                .args(["-c", "sleep 30"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn sleep");
            let _guard = ChildKillGuard::new(child);
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }
}
