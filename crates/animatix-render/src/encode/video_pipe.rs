//! Subprocess FFmpeg video export used when the optional in-process `video`
//! (`rusty_ffmpeg` / libav C-header) feature is disabled.
//!
//! Streams raw RGBA frames directly from [`render_frames_streaming`] into an
//! `ffmpeg` child process over stdin, keeping one warm GPU context across the
//! entire render without requiring FFmpeg C development headers at build time.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use super::ffmpeg_sidecar::{self, FfmpegCapabilities};

use animatix::composition::Composition;
use animatix::timeline::{DebugRenderOptions, Timeline};
use tracing::info;

use crate::encode::impls::adaptive_thread_count;
use crate::encode::{ExportError, ExportOptions, ExportSettings, H264Preset, VideoCodec};
use crate::render_pipeline::{render_frames_streaming, render_frames_streaming_composition};

/// Render a single timeline to a video file via the system `ffmpeg` binary.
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

/// Render a single timeline to a video file via the system `ffmpeg` binary.
#[allow(clippy::too_many_arguments)]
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

/// Render a multi-scene composition to a video file via the system `ffmpeg` binary.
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

/// Render a multi-scene composition to a video file via the system `ffmpeg` binary.
#[allow(clippy::too_many_arguments)]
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
        VideoSource::Composition(composition),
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
    Composition(&'a Composition),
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

fn configure_video_codec_args(
    cmd: &mut Command,
    use_vp9: bool,
    settings: &ExportSettings,
    caps: Option<&FfmpegCapabilities>,
) {
    if use_vp9 {
        let vp9 = caps.and_then(|c| c.best_vp9_encoder()).unwrap_or("libvpx-vp9");
        cmd.args([
            "-c:v", vp9, "-crf", "30", "-b:v", "0", "-pix_fmt", "yuv420p",
        ]);
    } else {
        match settings.video_codec {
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
            VideoCodec::Auto | VideoCodec::Libx264 | VideoCodec::Vp9 => {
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
        }
    }
}

#[allow(clippy::too_many_arguments)]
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
        ..
    } = options;

    let total_frames = super::video_chapters::video_frame_count(duration, fps)
        .map_err(|_| ExportError::VideoEncode("Duration and FPS must be positive".into()))?;

    let ext = output_file
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| "mp4".to_owned());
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

    let mut cmd = ffmpeg_sidecar::command_for(&ffmpeg_bin);
    cmd.arg("-y").args(["-hide_banner", "-loglevel", "error"]);

    let use_vp9 = ext == "webm" || settings.video_codec == VideoCodec::Vp9;
    let use_vaapi = !use_vp9 && settings.video_codec == VideoCodec::H264Vaapi;
    if use_vaapi {
        cmd.args(["-vaapi_device", "/dev/dri/renderD128"]);
    }

    cmd.args(["-f", "rawvideo"])
        .args(["-pixel_format", "rgba"])
        .args(["-video_size", &format!("{width}x{height}")])
        .args(["-framerate", &fps.to_string()])
        .args(["-i", "pipe:0"]);

    configure_video_codec_args(&mut cmd, use_vp9, &settings, caps.as_ref());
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

    let num_threads = adaptive_thread_count(width, height, total_frames, false, false, &settings);
    info!("Encoding {total_frames} frames via ffmpeg pipe ({num_threads} render thread(s))...");

    let encode_frame = |frame: usize, scene_frame: crate::offscreen::RenderedFrame| {
        stdin.write_all(&scene_frame.rgba).map_err(|err| {
            ExportError::VideoEncode(format!("failed writing frame {frame} to ffmpeg: {err}"))
        })?;
        print!("\rEncoding video frame {}/{}", frame + 1, total_frames);
        std::io::stdout().flush()?;
        Ok(())
    };

    let render_res = match source {
        VideoSource::Timeline(timeline) => render_frames_streaming(
            timeline,
            width,
            height,
            fps,
            total_frames,
            num_threads,
            debug_options,
            progress,
            cancel,
            encode_frame,
        ),
        VideoSource::Composition(composition) => render_frames_streaming_composition(
            composition,
            width,
            height,
            fps,
            total_frames,
            num_threads,
            debug_options,
            progress,
            cancel,
            encode_frame,
        ),
    };

    drop(stdin);
    println!();

    let wait_output = child
        .wait_with_output()
        .map_err(|err| ExportError::VideoEncode(format!("failed waiting for ffmpeg: {err}")))?;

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
