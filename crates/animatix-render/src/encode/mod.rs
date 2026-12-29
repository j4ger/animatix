//! Shared export settings, progress, errors, and format entry points.
//! Video encoding and audio mixing run via the resolved FFmpeg CLI sidecar.

#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
mod audio_mix;
#[cfg(not(target_arch = "wasm32"))]
pub mod ffmpeg_download;
#[cfg(not(target_arch = "wasm32"))]
pub mod ffmpeg_sidecar;
#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
pub mod gif;
#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
pub mod image;
#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
pub mod storyboard;
#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
mod video_chapters;
#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
pub mod video_pipe;

mod export_error;
mod impls;
#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
mod output;
#[cfg(feature = "raster-encode")]
pub mod raster;
#[cfg(test)]
mod tests;

#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
pub use gif::{
    render_gif_composition, render_gif_composition_with_options, render_gif_timeline,
    render_gif_timeline_with_options,
};
#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
pub use image::{
    render_image_composition, render_image_composition_with_grayscale,
    render_image_composition_with_options_and_grayscale, render_image_timeline,
    render_image_timeline_with_options, render_image_timeline_with_options_and_grayscale,
};
#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
pub use storyboard::{
    StoryboardSettings, assemble_labeled_grid, render_storyboard_comparison,
    render_storyboard_composition, render_storyboard_cuts, render_storyboard_interval,
    render_storyboard_timeline, save_storyboard_from_frames,
};

#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
pub use video_chapters::{VideoFrameRange, chapter_metadata, video_chapter_frame_ranges};
#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
pub use video_pipe::{
    render_video_chapter_with_options, render_video_composition,
    render_video_composition_with_options, render_video_timeline,
    render_video_timeline_with_options,
};

pub use export_error::{ExportError, ExportWarning};

pub use impls::{
    DEFAULT_HOLD_SECONDS, export_duration_s, normalize_iso639_2_language, output_dimensions,
    window_subtitle_tracks,
};

#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
pub use audio_mix::{AudioTrackGroup, group_audio_tracks, render_mixed_audio};

use std::sync::atomic::{AtomicBool, AtomicU32};

/// Export configuration settings.
#[derive(Debug, Clone, Copy)]
pub struct ExportSettings {
    /// Render thread limit. `Auto` picks based on format, resolution, and duration.
    pub max_render_threads: MaxRenderThreads,
    /// Video encoder selection. `Auto` uses libx264 for H.264 or libvpx-vp9 for WebM.
    pub video_codec: VideoCodec,
    /// libx264 quality-speed preset. Ignored for hardware encoders.
    pub h264_preset: H264Preset,
    /// Export with a transparent background (alpha channel).
    pub transparent: bool,
}

/// Per-export settings and optional caller-owned progress and cancellation.
/// The GUI shares those values with its UI thread; `None` disables a channel.
#[derive(Debug, Clone, Copy, Default)]
pub struct ExportOptions<'a> {
    /// Encoder and thread configuration.
    pub settings: ExportSettings,
    /// Number of frames completed so far, updated by the render threads.
    pub progress: Option<&'a AtomicU32>,
    /// Set by the caller to stop the export; the frame loop checks it per frame.
    pub cancel: Option<&'a AtomicBool>,
    /// Receives export preflight warnings in UI clients. Other clients log them.
    pub warnings: Option<&'a std::sync::mpsc::Sender<String>>,
    /// Receives the same preflight warning with structured time and source data.
    pub warning_events: Option<&'a std::sync::mpsc::Sender<ExportWarning>>,
    /// Omit the audio track(s) from video exports.
    pub skip_audio: bool,
    /// Omit embedded soft subtitle track(s) from video exports.
    pub skip_subtitles: bool,
}

/// A named resolution/fps/codec preset shared by CLI and GUI export paths.
#[derive(Debug, Clone, Copy)]
pub struct ExportPreset {
    /// Stable lowercase preset name, e.g. `"720p30"`.
    pub name: &'static str,
    /// Output width in pixels.
    pub width: u32,
    /// Output height in pixels.
    pub height: u32,
    /// Output framerate.
    pub fps: u32,
    /// Encoder selection.
    pub video_codec: VideoCodec,
    /// libx264 speed preset.
    pub h264_preset: H264Preset,
}

/// Render thread limit for exports.
#[derive(Debug, Clone, Copy)]
pub enum MaxRenderThreads {
    /// Automatically choose thread count based on workload.
    Auto,
    /// Use a fixed number of threads.
    Fixed(usize),
}

/// Video encoder selection for MP4/WebM/MOV exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    /// Portable software default: libx264 for H.264, libvpx-vp9 for WebM, prores_ks for transparent MOV.
    /// FFmpeg may list hardware encoders even when they cannot initialize.
    Auto,
    /// Software H.264 encoder (libx264).
    Libx264,
    /// NVIDIA hardware H.264 encoder (h264_nvenc).
    H264Nvenc,
    /// VAAPI hardware H.264 encoder (h264_vaapi).
    H264Vaapi,
    /// Software VP9 encoder (libvpx-vp9) for WebM.
    Vp9,
    /// Apple ProRes 4444 (`prores_ks`, profile 4, `yuva444p10le`) for MOV with alpha.
    ProRes4444,
}

/// libx264 quality-speed preset.
///
/// Slower presets produce smaller files at the cost of encoding time.
/// Ignored for hardware encoders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H264Preset {
    /// Fastest, largest file size.
    Ultrafast,
    /// Very fast encode.
    Superfast,
    /// Fast encode.
    Veryfast,
    /// Slightly faster than default.
    Faster,
    /// Fast preset.
    Fast,
    /// Default balance of speed and quality.
    Medium,
    /// Slower, better compression.
    Slow,
    /// Even slower, better compression.
    Slower,
    /// Slowest, best compression.
    Veryslow,
}
