//! Subprocess FFmpeg video export.
//!
//! Streams raw RGBA frames directly from `render_frames_streaming_*` into an
//! `ffmpeg` child process over stdin, keeping one warm GPU context across the
//! entire render and muxing any timeline/composition `Audio` segments in a
//! single pass without requiring FFmpeg C development headers at build time.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use animatix::composition::Composition;
use animatix::timeline::{AudioSegment, DebugRenderOptions, Timeline};
use tracing::info;

use super::audio_mix::prepare_audio_mix;
use super::ffmpeg_sidecar::{self, FfmpegCapabilities};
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
    let audio_window = match chapter {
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
        prepare_audio_mix(&segments, audio_window, 1, audio_sr, chapter.is_none(), |event| {
            options.warn(event)
        })?
    };

    let chapter_meta_dir = if matches!(ext.as_str(), "mp4" | "mov") {
        if let VideoSource::Composition(composition, None) = source {
            let chapters: Vec<_> = video_chapter_frame_ranges(composition, fps, duration)?
                .into_iter()
                .filter(|(_, range)| !range.is_empty())
                .collect();
            if chapters.len() > 1 {
                let dir = tempfile::tempdir().map_err(|err| {
                    ExportError::VideoEncode(format!("cannot create chapter metadata dir: {err}"))
                })?;
                let meta_path = dir.path().join("chapters.ffmeta");
                std::fs::write(&meta_path, chapter_metadata(&chapters, fps)).map_err(|err| {
                    ExportError::VideoEncode(format!("cannot write chapter metadata: {err}"))
                })?;
                Some((dir, meta_path))
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let mut cmd = ffmpeg_sidecar::command_for(&ffmpeg_bin);
    cmd.arg("-y").args(["-hide_banner", "-loglevel", "error"]);

    let use_vaapi =
        mode == ResolvedVideoMode::H264 && settings.video_codec == VideoCodec::H264Vaapi;
    if use_vaapi {
        cmd.args(["-vaapi_device", "/dev/dri/renderD128"]);
    }

    cmd.args(["-f", "rawvideo"])
        .args(["-pixel_format", "rgba"])
        .args(["-video_size", &format!("{width}x{height}")])
        .args(["-framerate", &fps.to_string()])
        .args(["-i", "pipe:0"]);

    let audio_input_count = audio_mix.as_ref().map_or(0, |mix| mix.inputs.len());
    if let Some(mix) = &audio_mix {
        for (idx, input) in mix.inputs.iter().enumerate() {
            if mix.looped.get(idx).copied().unwrap_or(false) {
                cmd.args(["-stream_loop", "-1"]);
            }
            cmd.arg("-i").arg(input);
        }
    }
    if let Some((_, meta_path)) = &chapter_meta_dir {
        cmd.args(["-f", "ffmetadata", "-i"]).arg(meta_path);
    }

    if let Some(mix) = &audio_mix {
        cmd.args(["-filter_complex", &mix.filter_complex])
            .args(["-map", "0:v:0", "-map", "[aout]"]);
    } else if chapter_meta_dir.is_some() {
        cmd.args(["-map", "0:v:0"]);
    }
    if chapter_meta_dir.is_some() {
        let meta_idx = 1 + audio_input_count;
        cmd.args(["-map_chapters", &meta_idx.to_string()]);
    }

    configure_video_codec_args(&mut cmd, mode, &settings, caps.as_ref());
    if audio_mix.is_some() {
        if use_vp9 {
            cmd.args(["-c:a", "libopus", "-b:a", "128k"]);
        } else {
            cmd.args(["-c:a", "aac", "-b:a", "192k"]);
        }
    }

    cmd.arg(output.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|err| {
        ExportError::VideoEncode(format!(
            "failed to spawn ffmpeg ({}): {err}",
            ffmpeg_bin.path.display()
        ))
    })?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| ExportError::VideoEncode("failed to open ffmpeg stdin pipe".into()))?;

    let num_threads = encode_worker_count(&settings);
    info!("Encoding {total_frames} frames via ffmpeg pipe (single GPU device, readback ring)...");

    let encode_frame = |frame: usize, scene_frame: crate::offscreen::RenderedFrame| {
        stdin.write_all(&scene_frame.rgba).map_err(|err| {
            ExportError::VideoEncode(format!("failed writing frame {frame} to ffmpeg: {err}"))
        })?;
        print!("\rEncoding video frame {}/{}", frame + 1, total_frames);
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
    println!();
    let _ = std::io::stdout().flush();

    let wait_output = child
        .wait_with_output()
        .map_err(|err| ExportError::VideoEncode(format!("failed waiting for ffmpeg: {err}")))?;

    drop(chapter_meta_dir);

    render_res?;
    if !wait_output.status.success() {
        let stderr = String::from_utf8_lossy(&wait_output.stderr);
        return Err(ExportError::VideoEncode(format!(
            "ffmpeg exited with {}: {}",
            wait_output.status,
            stderr.trim()
        )));
    }

    output.finish(cancel)?;
    info!("Video render complete!");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
