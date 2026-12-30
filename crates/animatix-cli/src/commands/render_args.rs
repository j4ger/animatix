//! CLI argument schema, export presets, and format enums for `animatix render`.

use std::path::PathBuf;

use animatix_render::encode as export;
use animatix_render::frame_sequence::{FpsRate, FrameFormat};
use clap::{Args as ClapArgs, ValueEnum};

use crate::build::SetArgs;
use crate::io_paths::{HoldSpec, parse_hold_spec, parse_time_literal};

/// Output format for `animatix render`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RenderFormat {
    Mp4,
    Webm,
    Mov,
    Png,
    Webp,
    Jpg,
    Gif,
    Html,
    Srt,
    Vtt,
    M4a,
    Frames,
}

impl RenderFormat {
    pub const fn ext(self) -> &'static str {
        use crate::output_format::OutputFormat;
        match self {
            Self::Mp4 => OutputFormat::Mp4.as_ext(),
            Self::Webm => OutputFormat::Webm.as_ext(),
            Self::Mov => OutputFormat::Mov.as_ext(),
            Self::Png => OutputFormat::Png.as_ext(),
            Self::Webp => OutputFormat::Webp.as_ext(),
            Self::Jpg => OutputFormat::Jpg.as_ext(),
            Self::Gif => OutputFormat::Gif.as_ext(),
            Self::Html => OutputFormat::Html.as_ext(),
            Self::Srt => OutputFormat::Srt.as_ext(),
            Self::Vtt => OutputFormat::Vtt.as_ext(),
            Self::M4a => OutputFormat::M4a.as_ext(),
            Self::Frames => "frames",
        }
    }

    pub const fn is_video(self) -> bool {
        matches!(self, Self::Mp4 | Self::Webm | Self::Mov)
    }
}

/// Named export preset mapped 1:1 to `animatix_render::encode::ExportPreset`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum CliExportPreset {
    #[value(name = "720p30")]
    P720_30,
    #[value(name = "1080p30")]
    P1080_30,
    #[value(name = "1080p60")]
    P1080_60,
    #[value(name = "4k30")]
    P4k30,
    #[value(name = "shorts-1080p")]
    Shorts1080p,
    #[value(name = "square-1080p")]
    Square1080p,
    #[value(name = "article-gif")]
    ArticleGif,
}

impl CliExportPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::P720_30 => "720p30",
            Self::P1080_30 => "1080p30",
            Self::P1080_60 => "1080p60",
            Self::P4k30 => "4k30",
            Self::Shorts1080p => "shorts-1080p",
            Self::Square1080p => "square-1080p",
            Self::ArticleGif => "article-gif",
        }
    }

    pub fn to_export_preset(self) -> &'static export::ExportPreset {
        export::ExportPreset::by_name(self.as_str())
            .expect("CliExportPreset matches ExportPreset::by_name")
    }
}

/// Incremental chapter assembly mode for MP4 export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum IncrementalMode {
    /// Use incremental chapter assembly when eligible; otherwise fall through silently.
    #[default]
    Auto,
    /// Require incremental chapter assembly and fail with an explicit error if ineligible.
    Always,
    /// Always use single-pass streaming export.
    Never,
}

/// Flattened CLI argument bundle for `animatix render`.
#[derive(ClapArgs, Debug)]
pub struct RenderArgs {
    #[command(flatten)]
    pub target: RenderTargetArgs,

    #[command(flatten)]
    pub canvas: RenderCanvasArgs,

    #[command(flatten)]
    pub encode: RenderEncodeArgs,

    #[command(flatten)]
    pub poster: RenderPosterArgs,

    #[command(flatten)]
    pub embed: RenderEmbedArgs,

    #[command(flatten)]
    pub subtitles: RenderSubtitleArgs,

    #[command(flatten)]
    pub frames: RenderFramesArgs,

    #[command(flatten)]
    pub batch: RenderBatchArgs,
}

/// Input, output, format, preset, and chapter/still target selection for `animatix render`.
#[derive(ClapArgs, Debug)]
pub struct RenderTargetArgs {
    /// Input Animatix scene file (.amx) or project directory
    #[arg(default_value = ".")]
    pub input: PathBuf,

    #[command(flatten)]
    pub set: SetArgs,

    /// Output file, directory, or batch path template (defaults to sibling path beside input)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Explicit output format (inferred from -o extension, --at, or --preset when omitted)
    #[arg(long, value_enum)]
    pub format: Option<RenderFormat>,

    /// Named export preset (overrides width/height/fps/codec/encode-speed)
    #[arg(long, value_enum)]
    pub preset: Option<CliExportPreset>,

    /// Export a named chapter from a multi-scene composition
    #[arg(long, value_name = "NAME")]
    pub scene: Option<String>,

    /// Render a single still frame at this timestamp (e.g. `0`, `1.5`, `1.5s`, `400ms`)
    #[arg(long, value_name = "TIME", value_parser = parse_time_literal)]
    pub at: Option<f64>,
}

/// Output canvas dimensions, scaling, framerate, and timeline timing for `animatix render`.
#[derive(ClapArgs, Debug)]
pub struct RenderCanvasArgs {
    /// Output width in pixels (defaults to configured canvas size or preset)
    #[arg(long)]
    pub width: Option<u32>,

    /// Output height in pixels (defaults to configured canvas size or preset)
    #[arg(long)]
    pub height: Option<u32>,

    /// Uniform resolution multiplier applied to frame-sequence dimensions
    #[arg(long)]
    pub scale: Option<f64>,

    /// Output framerate (e.g. `30`, `29.97`, `30000/1001`; defaults to 30 for video/frames, 15 for GIF)
    #[arg(long)]
    pub fps: Option<FpsRate>,

    /// Full export duration (e.g. `10`, `10s`, `5000ms`). Auto-detects when omitted.
    #[arg(long, value_parser = parse_time_literal)]
    pub duration: Option<f64>,

    /// Final frame hold duration: `auto` (1s single-scene, 0s multi-scene) or time literal
    #[arg(long, default_value = "auto", value_parser = parse_hold_spec)]
    pub hold: HoldSpec,
}

/// Video/audio/subtitle encoding, incremental caching, and debug options for `animatix render`.
#[derive(ClapArgs, Debug)]
pub struct RenderEncodeArgs {
    /// Omit the audio track(s) from video output
    #[arg(long)]
    pub no_audio: bool,

    /// Omit embedded soft subtitle tracks from video and HTML output
    #[arg(long)]
    pub no_subtitles: bool,

    /// Maximum render threads (auto or a number)
    #[arg(short = 'j', long, default_value = "auto")]
    pub threads: export::MaxRenderThreads,

    /// Video codec: auto, libx264, h264_nvenc, h264_vaapi, vp9, prores_4444
    #[arg(long, default_value = "auto")]
    pub codec: export::VideoCodec,

    /// Software H.264 encode speed preset (ultrafast..veryslow)
    #[arg(long, default_value = "medium")]
    pub encode_speed: export::H264Preset,

    /// Incremental chapter export mode (bare `--incremental` implies `always`)
    #[arg(
        long,
        value_enum,
        num_args = 0..=1,
        default_value_t = IncrementalMode::Auto,
        default_missing_value = "always",
        require_equals = true
    )]
    pub incremental: IncrementalMode,

    /// Chapter/audio cache directory (default: OS user cache dir `animatix/chapters`)
    #[arg(long, value_name = "DIR")]
    pub cache_dir: Option<PathBuf>,

    /// Additional file that affects rendering, such as an installed font (repeatable)
    #[arg(long = "dependency", value_name = "FILE")]
    pub dependency: Vec<PathBuf>,

    /// Draw per-node content bounding boxes for debugging
    #[arg(long)]
    pub debug_bounds: bool,

    /// Convert rendered RGB channels to grayscale, preserving alpha
    #[arg(long)]
    pub grayscale: bool,

    /// Render with a transparent background (supported for webm, mov, png, webp, gif, frames)
    #[arg(long)]
    pub transparent: bool,
}

/// Resting-frame poster options shared by GIF and HTML embed exports.
#[derive(ClapArgs, Debug)]
pub struct RenderPosterArgs {
    /// Resting-frame PNG poster path (GIF) or fallback poster URL/path (HTML embed)
    #[arg(long, value_name = "PATH_OR_URL", help_heading = "GIF & Embed")]
    pub poster: Option<PathBuf>,

    /// Timestamp for the resting-frame PNG poster (defaults to end of timeline)
    #[arg(long, value_name = "TIME", value_parser = parse_time_literal, help_heading = "GIF & Embed")]
    pub poster_time: Option<f64>,
}

/// Interactive HTML `<amx-player>` embed options.
#[derive(ClapArgs, Debug)]
pub struct RenderEmbedArgs {
    /// URL or relative path to the `.amx` scene passed to `<amx-player src=...>`
    #[arg(long, value_name = "URL", help_heading = "HTML Embed")]
    pub src_url: Option<String>,

    /// URL of the Animatix Web SDK entry module (`amx-player.js`)
    #[arg(
        long,
        visible_alias = "runtime-url",
        value_name = "URL",
        default_value = crate::commands::render_embed::DEFAULT_SDK_URL,
        help_heading = "HTML Embed"
    )]
    pub sdk_url: String,

    /// Accessible title for the embedded player and fallback image
    #[arg(long, value_name = "TEXT", help_heading = "HTML Embed")]
    pub title: Option<String>,

    /// Optional fallback animated GIF path/URL for HTML embed
    #[arg(long, value_name = "PATH_OR_URL", help_heading = "HTML Embed")]
    pub gif: Option<String>,

    /// Disable automatic `prefers-color-scheme` light/dark theme switching
    #[arg(long, help_heading = "HTML Embed")]
    pub no_auto_theme: bool,

    /// Disable dynamic `#cue:` chapter navigation buttons
    #[arg(long, help_heading = "HTML Embed")]
    pub no_cues: bool,

    /// Disable looping playback on `<amx-player>`
    #[arg(long, help_heading = "HTML Embed")]
    pub no_loop: bool,

    /// Do not copy local `.amx` imports and referenced assets into a standalone HTML output folder
    #[arg(long, help_heading = "HTML Embed")]
    pub no_bundle: bool,
}

/// Subtitle export options (`.srt` / `.vtt`).
#[derive(ClapArgs, Debug)]
pub struct RenderSubtitleArgs {
    /// Select a Captions actor by label for `.srt` / `.vtt` export
    #[arg(long, value_name = "LABEL", help_heading = "Subtitles")]
    pub track: Option<String>,
}

/// Frame-sequence directory export options.
#[derive(ClapArgs, Debug)]
pub struct RenderFramesArgs {
    /// Frame image format for directory sequence export: `png` or `webp`
    #[arg(long, default_value = "png", help_heading = "Frame Sequence")]
    pub frame_format: FrameFormat,

    /// Start timestamp for frame-sequence export (default `0s`)
    #[arg(long, default_value_t = 0.0, value_parser = parse_time_literal, help_heading = "Frame Sequence")]
    pub start: f64,

    /// End timestamp for frame-sequence export (defaults to `duration + hold`)
    #[arg(long, value_parser = parse_time_literal, help_heading = "Frame Sequence")]
    pub end: Option<f64>,

    /// Include the final resting frame at `end` (closed `[start, end]` interval)
    #[arg(long, help_heading = "Frame Sequence")]
    pub include_end: bool,

    /// Frame filename pattern (e.g. `frame_{index:06}.{ext}`, `shot_%04d.png`)
    #[arg(
        long,
        default_value = "frame_{index:06}.{ext}",
        help_heading = "Frame Sequence"
    )]
    pub pattern: String,

    /// Skip already-rendered outputs and resume export (for `--data`, requires a prior run with `--resume` or `--manifest`)
    #[arg(long, help_heading = "Batch & Frame Sequence")]
    pub resume: bool,

    /// Write `manifest.json` (frame sequence) or `batch-manifest.json` (`--data`) beside outputs
    #[arg(long, help_heading = "Batch & Frame Sequence")]
    pub manifest: bool,
}

/// Data-driven batch rendering options (`--data <FILE.json|FILE.csv>`).
#[derive(ClapArgs, Debug)]
pub struct RenderBatchArgs {
    /// Render multiple variants from a JSON or CSV dataset file
    #[arg(long, value_name = "FILE", help_heading = "Batch")]
    pub data: Option<PathBuf>,

    /// Validate dataset rows and build each variant without rendering (requires `--data`)
    #[arg(long, requires = "data", help_heading = "Batch")]
    pub dry_run: bool,

    /// Stop on the first failed row instead of continuing (requires `--data`)
    #[arg(long, requires = "data", help_heading = "Batch")]
    pub fail_fast: bool,
}

/// Incremental chapter export request attached to MP4 rendering.
pub struct IncrementalRequest {
    pub mode: IncrementalMode,
    pub cache_dir: Option<PathBuf>,
    pub dependencies: Vec<PathBuf>,
}
