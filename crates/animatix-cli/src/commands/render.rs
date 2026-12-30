//! Flattened `animatix render [INPUT] [-o OUTPUT]` command routing to video,
//! image, GIF, HTML embed, subtitle, audio, or frame-sequence export.

use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix::renderer::text::transcript::SubtitleFormat;
use animatix::timeline::DebugRenderOptions;
use animatix_render::encode as export;
use animatix_render::frame_sequence::{FpsRate, FrameFormat};
use clap::{Args as ClapArgs, ValueEnum};
use tracing::{error, info};

use super::export_spec::{
    fps_to_u32, preset_reflow_canvas, resolve_gif_spec, resolve_image_dimensions,
    resolve_video_spec,
};
use crate::build::{BuildOverrides, SetArgs, load_and_build_for_export};
use crate::io_paths::{
    HoldSpec, derive_sibling_output, emit_summary, parse_hold_spec, parse_time_literal,
    resolve_scene_input,
};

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

/// Structured render error carrying the CLI exit code (2 = usage/spec error, 1 = runtime error).
#[derive(Debug, Clone)]
pub(super) struct RenderError {
    pub exit_code: i32,
    pub message: String,
}

impl RenderError {
    pub(super) fn usage(message: impl Into<String>) -> Self {
        Self {
            exit_code: 2,
            message: message.into(),
        }
    }

    pub(super) fn runtime(message: impl Into<String>) -> Self {
        Self {
            exit_code: 1,
            message: message.into(),
        }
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
        default_value = super::render_embed::DEFAULT_SDK_URL,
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

/// Determine target format from `--format`, `-o` path/extension, `--at`, or `--preset`.
pub fn resolve_render_format(
    explicit: Option<RenderFormat>,
    output: Option<&Path>,
    at: Option<f64>,
    preset: Option<CliExportPreset>,
) -> Result<RenderFormat, String> {
    if let Some(format) = explicit {
        return Ok(format);
    }
    if let Some(out) = output {
        let raw = out.to_string_lossy();
        if raw.ends_with('/') || raw.ends_with('\\') || out.is_dir() || out.extension().is_none() {
            return Ok(RenderFormat::Frames);
        }
        let ext = crate::output_format::normalized_ext(out).unwrap_or_default();
        return match crate::output_format::OutputFormat::from_ext(&ext) {
            Some(crate::output_format::OutputFormat::Mp4) => Ok(RenderFormat::Mp4),
            Some(crate::output_format::OutputFormat::Webm) => Ok(RenderFormat::Webm),
            Some(crate::output_format::OutputFormat::Mov) => Ok(RenderFormat::Mov),
            Some(crate::output_format::OutputFormat::Png) => Ok(RenderFormat::Png),
            Some(crate::output_format::OutputFormat::Webp) => Ok(RenderFormat::Webp),
            Some(crate::output_format::OutputFormat::Jpg) => Ok(RenderFormat::Jpg),
            Some(crate::output_format::OutputFormat::Gif) => Ok(RenderFormat::Gif),
            Some(crate::output_format::OutputFormat::Html) => Ok(RenderFormat::Html),
            Some(crate::output_format::OutputFormat::Srt) => Ok(RenderFormat::Srt),
            Some(crate::output_format::OutputFormat::Vtt) => Ok(RenderFormat::Vtt),
            Some(crate::output_format::OutputFormat::M4a) => Ok(RenderFormat::M4a),
            None => Err(format!(
                "unsupported render output extension '.{ext}'; expected .mp4, .webm, .mov, .png, .webp, .jpg, .gif, .html, .srt, .vtt, .m4a, or a directory for frames"
            )),
        };
    }
    if at.is_some() {
        return Ok(RenderFormat::Png);
    }
    if preset == Some(CliExportPreset::ArticleGif) {
        return Ok(RenderFormat::Gif);
    }
    Ok(RenderFormat::Mp4)
}

fn default_output_path(resolved_input: &Path, format: RenderFormat, at: Option<f64>) -> PathBuf {
    match format {
        RenderFormat::Mp4 => derive_sibling_output(resolved_input, ".mp4"),
        RenderFormat::Webm => derive_sibling_output(resolved_input, ".webm"),
        RenderFormat::Mov => derive_sibling_output(resolved_input, ".mov"),
        RenderFormat::Png => image_sibling_output(resolved_input, "png", at),
        RenderFormat::Webp => image_sibling_output(resolved_input, "webp", at),
        RenderFormat::Jpg => image_sibling_output(resolved_input, "jpg", at),
        RenderFormat::Gif => derive_sibling_output(resolved_input, ".gif"),
        RenderFormat::Html => derive_sibling_output(resolved_input, ".html"),
        RenderFormat::Srt => derive_sibling_output(resolved_input, ".srt"),
        RenderFormat::Vtt => derive_sibling_output(resolved_input, ".vtt"),
        RenderFormat::M4a => derive_sibling_output(resolved_input, ".m4a"),
        RenderFormat::Frames => derive_sibling_output(resolved_input, "_frames"),
    }
}

fn image_sibling_output(resolved_input: &Path, ext: &str, at: Option<f64>) -> PathBuf {
    match at {
        Some(t) if t > 0.0 => derive_sibling_output(resolved_input, &format!("_{t}s.{ext}")),
        _ => derive_sibling_output(resolved_input, &format!(".{ext}")),
    }
}

pub fn dispatch(args: RenderArgs) {
    if args.batch.data.is_some() {
        let resolved_input = match resolve_scene_input(&args.target.input) {
            Ok(path) if path == Path::new("-") => {
                error!(
                    "`animatix render` does not support stdin ('-'); pass a scene file or directory"
                );
                std::process::exit(2);
            },
            Ok(path) => path,
            Err(err) => {
                error!("{err}");
                std::process::exit(2);
            },
        };
        if let Err(err) = super::render_batch::run_batch_cli(args, &resolved_input) {
            error!("{}", err.message);
            std::process::exit(err.exit_code);
        }
        return;
    }
    let RenderArgs {
        target,
        canvas,
        encode,
        poster,
        embed,
        subtitles,
        frames,
        batch: _,
    } = args;
    let format = match resolve_render_format(
        target.format,
        target.output.as_deref(),
        target.at,
        target.preset,
    ) {
        Ok(fmt) => fmt,
        Err(err) => {
            error!("{err}");
            std::process::exit(2);
        },
    };
    let resolved_input = match resolve_scene_input(&target.input) {
        Ok(path) if path == Path::new("-") => {
            error!(
                "`animatix render` does not support stdin ('-'); pass a scene file or directory"
            );
            std::process::exit(2);
        },
        Ok(path) => path,
        Err(err) => {
            error!("{err}");
            std::process::exit(2);
        },
    };
    let output_path = target
        .output
        .clone()
        .unwrap_or_else(|| default_output_path(&resolved_input, format, target.at));
    if let Err(err) =
        crate::fs_atomic::ensure_not_self_overwrite(&output_path, [resolved_input.as_path()])
    {
        error!("Error: {err}");
        std::process::exit(2);
    }
    let theme = target.set.theme().map(str::to_owned);
    let appearance = target.set.appearance().map(str::to_owned);
    let overrides = target.set.clone().overrides();
    let explicit_canvas = overrides.canvas.is_some();
    let preset_name = target.preset.map(CliExportPreset::as_str);

    if encode.transparent
        && !matches!(
            format,
            RenderFormat::Webm
                | RenderFormat::Mov
                | RenderFormat::Png
                | RenderFormat::Webp
                | RenderFormat::Gif
                | RenderFormat::Frames
        )
    {
        error!(
            "Error: --transparent is not supported for format '{format:?}'. Supported formats: webm, mov, png, webp, gif, frames"
        );
        std::process::exit(2);
    }

    match format {
        RenderFormat::Png | RenderFormat::Webp | RenderFormat::Jpg => {
            run_image(
                &resolved_input,
                canvas.width,
                canvas.height,
                target.at.unwrap_or(0.0),
                output_path,
                encode.debug_bounds,
                encode.grayscale,
                encode.transparent,
                preset_name,
                explicit_canvas,
                &overrides,
            );
        },
        RenderFormat::Mp4 | RenderFormat::Webm | RenderFormat::Mov => {
            let fps = canvas.fps.map(fps_to_u32).unwrap_or(30);
            let incremental =
                (encode.incremental != IncrementalMode::Never).then_some(IncrementalRequest {
                    mode: encode.incremental,
                    cache_dir: encode.cache_dir.clone(),
                    dependencies: encode.dependency.clone(),
                });
            run_video(
                &resolved_input,
                target.scene.as_deref(),
                encode.no_audio,
                encode.no_subtitles,
                canvas.width,
                canvas.height,
                fps,
                canvas.duration,
                canvas.hold,
                output_path,
                encode.debug_bounds,
                export::ExportSettings {
                    max_render_threads: encode.threads,
                    video_codec: encode.codec,
                    h264_preset: encode.encode_speed,
                    transparent: encode.transparent,
                },
                preset_name,
                explicit_canvas,
                &overrides,
                incremental,
            );
        },
        RenderFormat::Gif => {
            let explicit_fps = canvas.fps.map(fps_to_u32);
            run_gif(
                &resolved_input,
                canvas.width,
                canvas.height,
                explicit_fps,
                canvas.duration,
                canvas.hold,
                output_path,
                encode.debug_bounds,
                encode.threads,
                encode.transparent,
                preset_name,
                explicit_canvas,
                poster.poster,
                poster.poster_time,
                &overrides,
            );
        },
        RenderFormat::Html => {
            let fallback_poster = poster.poster.map(|p| p.display().to_string());
            super::render_embed::run_embed(super::render_embed::EmbedOptions {
                input: resolved_input,
                output: output_path,
                overrides,
                theme,
                appearance,
                src_url: embed.src_url,
                sdk_url: embed.sdk_url,
                title: embed.title,
                gif: embed.gif,
                poster: fallback_poster,
                no_auto_theme: embed.no_auto_theme,
                no_cues: embed.no_cues,
                no_loop: embed.no_loop,
                no_subtitles: encode.no_subtitles,
                no_bundle: embed.no_bundle,
            });
        },
        RenderFormat::Frames => {
            let fps = canvas.fps.unwrap_or_else(|| FpsRate::integer(30).expect("30 fps"));
            super::render_frames::run_frames(super::render_frames::FramesOptions {
                input: resolved_input,
                output: output_path,
                overrides,
                fps,
                format: frames.frame_format,
                start: frames.start,
                end: frames.end,
                include_end: frames.include_end,
                hold: canvas.hold,
                pattern: frames.pattern,
                resume: frames.resume,
                manifest: frames.manifest,
                scale: canvas.scale,
                width: canvas.width,
                height: canvas.height,
                export_preset: preset_name.map(str::to_owned),
                explicit_canvas,
                debug_bounds: encode.debug_bounds,
                grayscale: encode.grayscale,
                transparent: encode.transparent,
            });
        },
        RenderFormat::Srt | RenderFormat::Vtt => {
            let sub_format = match format {
                RenderFormat::Srt => SubtitleFormat::Srt,
                _ => SubtitleFormat::Vtt,
            };
            if let Err(err) = run_subtitles(
                &resolved_input,
                &overrides,
                subtitles.track.as_deref(),
                sub_format,
                &output_path,
            ) {
                error!("{err}");
                std::process::exit(1);
            }
        },
        RenderFormat::M4a => {
            if let Err(err) = super::chapters::run_audio(
                &resolved_input,
                &overrides,
                canvas.duration,
                &output_path,
            ) {
                error!("{err}");
                std::process::exit(1);
            }
            emit_summary(format!("Exported {}", output_path.display()));
        },
    }
}

/// Build the scene for export and auto-sync logical canvas dimensions when the chosen preset
/// has a different orientation (landscape / portrait / square) than the scene's
/// authored canvas and the caller did not pass `--canvas`.
pub(super) fn load_and_build_with_preset_sync(
    input: &Path,
    overrides: &BuildOverrides,
    explicit_preset: Option<&str>,
    explicit_canvas: bool,
) -> (BuildTarget, BuildOverrides) {
    let (target, _graph, effective_overrides) = load_and_build_with_preset_sync_and_graph(
        input,
        overrides,
        explicit_preset,
        explicit_canvas,
    );
    (target, effective_overrides)
}

fn load_and_build_with_preset_sync_and_graph(
    input: &Path,
    overrides: &BuildOverrides,
    explicit_preset: Option<&str>,
    explicit_canvas: bool,
) -> (BuildTarget, animatix_syntax::module::ModuleGraph, BuildOverrides) {
    let (target, graph) = crate::build::load_and_build_for_export_with_graph(input, overrides);
    if let Some((pw, ph, preset_name, cw, ch)) =
        preset_reflow_canvas(&target, explicit_preset, explicit_canvas)
    {
        info!(
            "Reflowing logical canvas from {cw}x{ch} to {pw}x{ph} to match preset '{preset_name}'"
        );
        let effective = overrides.clone().with_canvas((pw, ph));
        let (rebuilt, rebuilt_graph) =
            crate::build::load_and_build_for_export_with_graph(input, &effective);
        return (rebuilt, rebuilt_graph, effective);
    }
    (target, graph, overrides.clone())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_image_target(
    target: &BuildTarget,
    width: Option<u32>,
    height: Option<u32>,
    time: f64,
    output_file: &Path,
    debug_bounds: bool,
    grayscale: bool,
    transparent: bool,
    export_preset: Option<&str>,
) -> Result<String, RenderError> {
    let (width, height) = resolve_image_dimensions(target, width, height, export_preset)
        .map_err(RenderError::usage)?;
    if image::ImageFormat::from_path(output_file).is_err() {
        return Err(RenderError::runtime(format!(
            "Error: unsupported image output '{}': expected an image extension such as .png, .webp, or .jpg",
            output_file.display()
        )));
    }
    let options = export::ExportOptions::with_settings(export::ExportSettings {
        transparent,
        ..Default::default()
    });
    info!("Output image: {}x{} at {}s -> {}", width, height, time, output_file.display());
    let result = match target {
        BuildTarget::MultiScene(comp) if debug_bounds && comp.has_scenes() => {
            let (scene_name, local_time_s, transition_blend) = comp.evaluate(time);
            match (transition_blend, comp.scenes.get(&scene_name)) {
                (None, Some(scene)) => export::render_image_timeline_with_options_and_grayscale(
                    scene.timeline.clone(),
                    width,
                    height,
                    local_time_s,
                    output_file,
                    export_debug_options(true),
                    options,
                    grayscale,
                ),
                _ => export::render_image_composition_with_options_and_grayscale(
                    comp,
                    width,
                    height,
                    time,
                    output_file,
                    options,
                    grayscale,
                ),
            }
        },
        BuildTarget::MultiScene(comp) => {
            export::render_image_composition_with_options_and_grayscale(
                comp,
                width,
                height,
                time,
                output_file,
                options,
                grayscale,
            )
        },
        BuildTarget::SingleScene(timeline) => {
            export::render_image_timeline_with_options_and_grayscale(
                timeline.clone(),
                width,
                height,
                time,
                output_file,
                export_debug_options(debug_bounds),
                options,
                grayscale,
            )
        },
    };
    result.map_err(|e| RenderError::runtime(format!("Error: {e}")))?;
    Ok(format!("Exported {} ({width}x{height} at {time:.2}s)", output_file.display()))
}

#[allow(clippy::too_many_arguments)]
fn run_image(
    input: &Path,
    width: Option<u32>,
    height: Option<u32>,
    time: f64,
    output_file: PathBuf,
    debug_bounds: bool,
    grayscale: bool,
    transparent: bool,
    export_preset: Option<&str>,
    explicit_canvas: bool,
    overrides: &BuildOverrides,
) {
    info!("Rendering Animatix image: {}", input.display());
    let (target, _) =
        load_and_build_with_preset_sync(input, overrides, export_preset, explicit_canvas);
    match render_image_target(
        &target,
        width,
        height,
        time,
        &output_file,
        debug_bounds,
        grayscale,
        transparent,
        export_preset,
    ) {
        Ok(summary) => emit_summary(summary),
        Err(err) => {
            error!("{}", err.message);
            std::process::exit(err.exit_code);
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_video_target(
    input: &Path,
    target: &BuildTarget,
    graph: &animatix_syntax::module::ModuleGraph,
    effective_overrides: &BuildOverrides,
    scene: Option<&str>,
    no_audio: bool,
    no_subtitles: bool,
    width: Option<u32>,
    height: Option<u32>,
    fps: u32,
    duration: Option<f64>,
    hold_spec: HoldSpec,
    output_file: &Path,
    debug_bounds: bool,
    settings: export::ExportSettings,
    export_preset: Option<&str>,
    incremental: Option<IncrementalRequest>,
) -> Result<String, RenderError> {
    crate::fs_atomic::ensure_not_self_overwrite(output_file, graph.loaded_paths())
        .map_err(|err| RenderError::usage(format!("Error: {err}")))?;
    let hold = hold_spec.resolve(target);

    if let Some(request) = incremental {
        let inc_options = super::chapters::IncrementalOptions {
            input: input.to_path_buf(),
            output: output_file.to_path_buf(),
            scene: scene.map(str::to_owned),
            no_audio,
            no_subtitles,
            width,
            height,
            fps,
            duration,
            hold,
            debug_bounds,
            settings,
            export_preset: export_preset.map(str::to_owned),
            overrides: effective_overrides.clone(),
            cache_dir: request.cache_dir,
            dependencies: request.dependencies,
        };
        match request.mode {
            IncrementalMode::Always => {
                super::chapters::run_incremental_with_loaded(inc_options, target, graph)
                    .map_err(RenderError::runtime)?;
                return Ok(format!("Exported {}", output_file.display()));
            },
            IncrementalMode::Auto => {
                match super::chapters::try_run_incremental_with_loaded(inc_options, target, graph) {
                    Ok(true) => return Ok(format!("Exported {}", output_file.display())),
                    Ok(false) => {
                        info!("Incremental chapter assembly ineligible; using single-pass export");
                    },
                    Err(err) => return Err(RenderError::runtime(err)),
                }
            },
            IncrementalMode::Never => {},
        }
    }

    let (width, height, fps, settings) =
        resolve_video_spec(target, width, height, fps, settings, export_preset)
            .map_err(RenderError::usage)?;
    let effective_duration = export::export_duration_s(target.duration_s(), hold, duration);
    let reported_duration = match (target, scene) {
        (BuildTarget::MultiScene(comp), Some(scene_name)) => {
            export::video_chapter_frame_ranges(comp, fps, effective_duration)
                .ok()
                .and_then(|chapters| {
                    chapters
                        .into_iter()
                        .find(|(name, _)| *name == scene_name)
                        .map(|(_, range)| f64::from(range.len()) / f64::from(fps.max(1)))
                })
                .unwrap_or(effective_duration)
        },
        _ => effective_duration,
    };
    info!(
        "Exporting {}x{} at {} FPS with {:.2}s duration to {}",
        width,
        height,
        fps,
        reported_duration,
        output_file.display()
    );
    let total_video_frames = ((reported_duration * f64::from(fps)).ceil() as u32).max(1);
    let mut progress_reporter =
        crate::fs_atomic::StderrFrameProgress::start("video", total_video_frames);
    let debug_options = export_debug_options(debug_bounds);
    let options = export::ExportOptions {
        settings,
        skip_audio: no_audio,
        skip_subtitles: no_subtitles,
        progress: progress_reporter.counter(),
        ..Default::default()
    };
    let result = match (target, scene) {
        (BuildTarget::MultiScene(comp), Some(scene)) => export::render_video_chapter_with_options(
            comp,
            scene,
            width,
            height,
            fps,
            effective_duration,
            output_file,
            debug_options,
            options,
        ),
        (BuildTarget::MultiScene(comp), None) => export::render_video_composition_with_options(
            comp,
            width,
            height,
            fps,
            effective_duration,
            output_file,
            debug_options,
            options,
        ),
        (BuildTarget::SingleScene(timeline), None) => export::render_video_timeline_with_options(
            timeline.clone(),
            width,
            height,
            fps,
            effective_duration,
            output_file,
            debug_options,
            options,
        ),
        (BuildTarget::SingleScene(_), Some(_)) => Err(export::ExportError::VideoEncode(
            "--scene requires a named scene in the composition".into(),
        )),
    };
    progress_reporter.finish();
    result.map_err(|e| RenderError::runtime(format!("Error: {e}")))?;
    Ok(format!(
        "Exported {} ({width}x{height}, {fps} fps, {reported_duration:.2}s)",
        output_file.display()
    ))
}

#[allow(clippy::too_many_arguments)]
fn run_video(
    input: &Path,
    scene: Option<&str>,
    no_audio: bool,
    no_subtitles: bool,
    width: Option<u32>,
    height: Option<u32>,
    fps: u32,
    duration: Option<f64>,
    hold_spec: HoldSpec,
    output_file: PathBuf,
    debug_bounds: bool,
    settings: export::ExportSettings,
    export_preset: Option<&str>,
    explicit_canvas: bool,
    overrides: &BuildOverrides,
    incremental: Option<IncrementalRequest>,
) {
    if let Err(err) = super::doctor::ensure_ffmpeg_for_render() {
        error!("{err}");
        std::process::exit(1);
    }

    info!("Rendering Animatix video: {}", input.display());
    let (target, graph, effective_overrides) =
        load_and_build_with_preset_sync_and_graph(input, overrides, export_preset, explicit_canvas);
    match render_video_target(
        input,
        &target,
        &graph,
        &effective_overrides,
        scene,
        no_audio,
        no_subtitles,
        width,
        height,
        fps,
        duration,
        hold_spec,
        &output_file,
        debug_bounds,
        settings,
        export_preset,
        incremental,
    ) {
        Ok(summary) => emit_summary(summary),
        Err(err) => {
            error!("{}", err.message);
            std::process::exit(err.exit_code);
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_gif_target(
    target: &BuildTarget,
    width: Option<u32>,
    height: Option<u32>,
    explicit_fps: Option<u32>,
    duration: Option<f64>,
    hold_spec: HoldSpec,
    output_file: &Path,
    debug_bounds: bool,
    threads: export::MaxRenderThreads,
    transparent: bool,
    export_preset: Option<&str>,
    poster: Option<PathBuf>,
    poster_time: Option<f64>,
) -> Result<String, RenderError> {
    let hold = hold_spec.resolve(target);
    let (width, height, fps) =
        resolve_gif_spec(target, width, height, explicit_fps, 15, export_preset)
            .map_err(RenderError::usage)?;
    let effective_duration = export::export_duration_s(target.duration_s(), hold, duration);
    info!(
        "Output configuration: {}x{} at {} FPS for {:.2}s -> {}",
        width,
        height,
        fps,
        effective_duration,
        output_file.display()
    );
    let total_gif_frames = ((effective_duration * f64::from(fps)).ceil() as u32).max(1);
    let mut progress_reporter =
        crate::fs_atomic::StderrFrameProgress::start("GIF", total_gif_frames);
    let debug_options = export_debug_options(debug_bounds);
    let mut options = export::ExportOptions::with_settings(export::ExportSettings {
        max_render_threads: threads,
        transparent,
        ..Default::default()
    });
    options.progress = progress_reporter.counter();
    let result = match target {
        BuildTarget::MultiScene(comp) => export::render_gif_composition_with_options(
            comp,
            width,
            height,
            fps,
            effective_duration,
            output_file,
            debug_options,
            options,
        ),
        BuildTarget::SingleScene(timeline) => export::render_gif_timeline_with_options(
            timeline.clone(),
            width,
            height,
            fps,
            effective_duration,
            output_file,
            debug_options,
            options,
        ),
    };
    progress_reporter.finish();
    result.map_err(|e| RenderError::runtime(format!("Error: {e}")))?;
    let resolved_poster = poster.or_else(|| {
        (export_preset == Some(export::ExportPreset::ARTICLE_GIF.name))
            .then(|| default_poster_path(output_file))
    });
    if let Some(poster_path) = resolved_poster {
        let rest_time = poster_time.unwrap_or_else(|| (target.duration_s() - 0.1).max(0.0));
        let poster_is_jpeg = poster_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg"));
        let poster_options = export::ExportOptions::with_settings(export::ExportSettings {
            max_render_threads: threads,
            transparent: transparent && !poster_is_jpeg,
            ..Default::default()
        });
        let poster_res = match target {
            BuildTarget::MultiScene(comp) => {
                export::render_image_composition_with_options_and_grayscale(
                    comp,
                    width,
                    height,
                    rest_time,
                    &poster_path,
                    poster_options,
                    false,
                )
            },
            BuildTarget::SingleScene(timeline) => {
                export::render_image_timeline_with_options_and_grayscale(
                    timeline.clone(),
                    width,
                    height,
                    rest_time,
                    &poster_path,
                    debug_options,
                    poster_options,
                    false,
                )
            },
        };
        poster_res.map_err(|e| RenderError::runtime(format!("Poster render error: {e}")))?;
        Ok(format_gif_delivery(output_file, Some((&poster_path, rest_time))))
    } else {
        Ok(format_gif_delivery(output_file, None))
    }
}

#[allow(clippy::too_many_arguments)]
fn run_gif(
    input: &Path,
    width: Option<u32>,
    height: Option<u32>,
    explicit_fps: Option<u32>,
    duration: Option<f64>,
    hold_spec: HoldSpec,
    output_file: PathBuf,
    debug_bounds: bool,
    threads: export::MaxRenderThreads,
    transparent: bool,
    export_preset: Option<&str>,
    explicit_canvas: bool,
    poster: Option<PathBuf>,
    poster_time: Option<f64>,
    overrides: &BuildOverrides,
) {
    info!("Rendering Animatix GIF: {}", input.display());
    let (target, _) =
        load_and_build_with_preset_sync(input, overrides, export_preset, explicit_canvas);
    match render_gif_target(
        &target,
        width,
        height,
        explicit_fps,
        duration,
        hold_spec,
        &output_file,
        debug_bounds,
        threads,
        transparent,
        export_preset,
        poster,
        poster_time,
    ) {
        Ok(summary) => emit_summary(summary),
        Err(err) => {
            error!("{}", err.message);
            std::process::exit(err.exit_code);
        },
    }
}

fn run_subtitles(
    input: &Path,
    overrides: &BuildOverrides,
    track: Option<&str>,
    format: SubtitleFormat,
    output: &Path,
) -> Result<(), String> {
    let target = load_and_build_for_export(input, overrides);
    let cues = target.subtitle_cues(track);
    if cues.is_empty() {
        return Err("no subtitle cues within the selected timeline and track".to_owned());
    }
    std::fs::write(output, format.encode(&cues))
        .map_err(|error| format!("could not write {}: {error}", output.display()))?;
    emit_summary(format!("Exported {} ({} cues)", output.display(), cues.len()));
    Ok(())
}

fn default_poster_path(gif_output: &Path) -> PathBuf {
    let stem = gif_output.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    gif_output.with_file_name(format!("{stem}_poster.png"))
}

fn format_gif_delivery(gif_output: &Path, poster: Option<(&Path, f64)>) -> String {
    let size_bytes = std::fs::metadata(gif_output).map(|m| m.len()).unwrap_or(0);
    let size_label = if size_bytes >= 1_048_576 {
        format!("{:.2} MB", size_bytes as f64 / 1_048_576.0)
    } else {
        format!("{:.0} KB", size_bytes as f64 / 1024.0)
    };
    let budget = if size_bytes > 5 * 1_048_576 {
        " (>5 MB: exceeds WeChat/Zhihu limit)"
    } else if size_bytes > 1_572_864 {
        " (ok for web; <5 MB)"
    } else {
        " (compact)"
    };
    if let Some((poster_path, rest_time)) = poster {
        format!(
            "Exported {} ({}{}) + poster {} (t={:.2}s)",
            gif_output.display(),
            size_label,
            budget,
            poster_path.display(),
            rest_time
        )
    } else {
        format!("Exported {} ({}{})", gif_output.display(), size_label, budget)
    }
}

pub(super) fn export_debug_options(draw_bounds: bool) -> DebugRenderOptions {
    DebugRenderOptions {
        compute_hit_regions: false,
        draw_bounds,
        ..Default::default()
    }
}

#[cfg(test)]
#[path = "render_args_tests.rs"]
mod tests;
