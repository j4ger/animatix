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

use crate::build::{SetArgs, load_and_build_for_export};
use crate::io_paths::{
    HoldSpec, derive_sibling_output, emit_summary, parse_hold_spec, parse_time_literal,
    resolve_scene_input,
};

/// Output format for `animatix render`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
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
    /// Input Animatix scene file (.amx) or project directory
    #[arg(default_value = ".")]
    pub input: PathBuf,

    #[command(flatten)]
    pub set: SetArgs,

    /// Output file or frame-sequence directory (defaults to sibling path beside input)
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

    /// Resting-frame PNG poster path (GIF) or fallback poster URL/path (HTML embed)
    #[arg(long, value_name = "PATH_OR_URL", help_heading = "GIF & Embed")]
    pub poster: Option<PathBuf>,

    /// Timestamp for the resting-frame PNG poster (defaults to end of timeline)
    #[arg(long, value_name = "TIME", value_parser = parse_time_literal, help_heading = "GIF & Embed")]
    pub poster_time: Option<f64>,

    /// URL or relative path to the `.amx` scene passed to `<amx-player src=...>`
    #[arg(long, value_name = "URL", help_heading = "HTML Embed")]
    pub src_url: Option<String>,

    /// URL of the Animatix Web SDK entry module (`amx-player.js`)
    #[arg(
        long,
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

    /// Select a Captions actor by label for `.srt` / `.vtt` export
    #[arg(long, value_name = "LABEL", help_heading = "Subtitles")]
    pub track: Option<String>,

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

    /// Skip already-present valid frames with matching dimensions and resume export
    #[arg(long, help_heading = "Frame Sequence")]
    pub resume: bool,

    /// Write `manifest.json` with frame timestamps and FFmpeg pattern beside the frames
    #[arg(long, help_heading = "Frame Sequence")]
    pub manifest: bool,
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
        let ext = out.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        return match ext.as_str() {
            "mp4" => Ok(RenderFormat::Mp4),
            "webm" => Ok(RenderFormat::Webm),
            "mov" => Ok(RenderFormat::Mov),
            "png" => Ok(RenderFormat::Png),
            "webp" => Ok(RenderFormat::Webp),
            "jpg" | "jpeg" => Ok(RenderFormat::Jpg),
            "gif" => Ok(RenderFormat::Gif),
            "html" | "htm" => Ok(RenderFormat::Html),
            "srt" => Ok(RenderFormat::Srt),
            "vtt" => Ok(RenderFormat::Vtt),
            "m4a" => Ok(RenderFormat::M4a),
            other => Err(format!(
                "unsupported render output extension '.{other}'; expected .mp4, .webm, .mov, .png, .webp, .jpg, .gif, .html, .srt, .vtt, .m4a, or a directory for frames"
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
    let format =
        match resolve_render_format(args.format, args.output.as_deref(), args.at, args.preset) {
            Ok(fmt) => fmt,
            Err(err) => {
                error!("{err}");
                std::process::exit(2);
            },
        };
    let resolved_input = match resolve_scene_input(&args.input) {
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
    let output_path = args
        .output
        .clone()
        .unwrap_or_else(|| default_output_path(&resolved_input, format, args.at));
    let theme = args.set.theme().map(str::to_owned);
    let appearance = args.set.appearance().map(str::to_owned);
    let explicit_canvas = args.set.canvas().is_some();
    let defines = args.set.clone().overrides();
    let preset_name = args.preset.map(CliExportPreset::as_str);

    if args.transparent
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
                args.width,
                args.height,
                args.at.unwrap_or(0.0),
                output_path,
                args.debug_bounds,
                args.grayscale,
                args.transparent,
                preset_name,
                explicit_canvas,
                &defines,
            );
        },
        RenderFormat::Mp4 | RenderFormat::Webm | RenderFormat::Mov => {
            let fps = args.fps.map(fps_to_u32).unwrap_or(30);
            let incremental =
                (args.incremental != IncrementalMode::Never).then_some(IncrementalRequest {
                    mode: args.incremental,
                    cache_dir: args.cache_dir.clone(),
                    dependencies: args.dependency.clone(),
                });
            run_video(
                &resolved_input,
                args.scene.as_deref(),
                args.no_audio,
                args.no_subtitles,
                args.width,
                args.height,
                fps,
                args.duration,
                args.hold,
                output_path,
                args.debug_bounds,
                export::ExportSettings {
                    max_render_threads: args.threads,
                    video_codec: args.codec,
                    h264_preset: args.encode_speed,
                    transparent: args.transparent,
                },
                preset_name,
                explicit_canvas,
                &defines,
                incremental,
            );
        },
        RenderFormat::Gif => {
            let fps = args.fps.map(fps_to_u32).unwrap_or(15);
            run_gif(
                &resolved_input,
                args.width,
                args.height,
                fps,
                args.duration,
                args.hold,
                output_path,
                args.debug_bounds,
                args.threads,
                args.transparent,
                preset_name,
                explicit_canvas,
                args.poster,
                args.poster_time,
                &defines,
            );
        },
        RenderFormat::Html => {
            let fallback_poster = args.poster.map(|p| p.display().to_string());
            super::render_embed::run_embed(super::render_embed::EmbedOptions {
                input: resolved_input,
                output: output_path,
                defines,
                theme,
                appearance,
                src_url: args.src_url,
                sdk_url: args.sdk_url,
                title: args.title,
                gif: args.gif,
                poster: fallback_poster,
                no_auto_theme: args.no_auto_theme,
                no_cues: args.no_cues,
                no_loop: args.no_loop,
                no_subtitles: args.no_subtitles,
            });
        },
        RenderFormat::Frames => {
            let fps = args.fps.unwrap_or_else(|| FpsRate::integer(30).expect("30 fps"));
            super::render_frames::run_frames(super::render_frames::FramesOptions {
                input: resolved_input,
                output: output_path,
                defines,
                fps,
                format: args.frame_format,
                start: args.start,
                end: args.end,
                include_end: args.include_end,
                hold: args.hold,
                pattern: args.pattern,
                resume: args.resume,
                manifest: args.manifest,
                scale: args.scale,
                width: args.width,
                height: args.height,
                export_preset: preset_name.map(str::to_owned),
                explicit_canvas,
                debug_bounds: args.debug_bounds,
                grayscale: args.grayscale,
                transparent: args.transparent,
            });
        },
        RenderFormat::Srt | RenderFormat::Vtt => {
            let sub_format = match format {
                RenderFormat::Srt => SubtitleFormat::Srt,
                _ => SubtitleFormat::Vtt,
            };
            if let Err(err) = run_subtitles(
                &resolved_input,
                &defines,
                args.track.as_deref(),
                sub_format,
                &output_path,
            ) {
                error!("{err}");
                std::process::exit(1);
            }
        },
        RenderFormat::M4a => {
            if let Err(err) =
                super::chapters::run_audio(&resolved_input, &defines, args.duration, &output_path)
            {
                error!("{err}");
                std::process::exit(1);
            }
            emit_summary(format!("Exported {}", output_path.display()));
        },
    }
}

fn fps_to_u32(fps: FpsRate) -> u32 {
    (fps.numerator / f64::from(fps.denominator.max(1))).round().max(1.0) as u32
}

/// Build the scene for export and auto-sync `__canvas` when the chosen preset
/// has a different orientation (landscape / portrait / square) than the scene's
/// authored canvas and the caller did not pass `--canvas`.
pub(super) fn load_and_build_with_preset_sync(
    input: &Path,
    defines: &[(String, String)],
    explicit_preset: Option<&str>,
    explicit_canvas: bool,
) -> (BuildTarget, Vec<(String, String)>) {
    let (target, _graph, effective_defines) =
        load_and_build_with_preset_sync_and_graph(input, defines, explicit_preset, explicit_canvas);
    (target, effective_defines)
}

fn load_and_build_with_preset_sync_and_graph(
    input: &Path,
    defines: &[(String, String)],
    explicit_preset: Option<&str>,
    explicit_canvas: bool,
) -> (BuildTarget, animatix_syntax::module::ModuleGraph, Vec<(String, String)>) {
    let (target, graph) = crate::build::load_and_build_for_export_with_graph(input, defines);
    let mut effective_defines = defines.to_vec();
    if explicit_canvas {
        return (target, graph, effective_defines);
    }
    let Ok(Some(preset)) = resolve_preset(&target, explicit_preset) else {
        return (target, graph, effective_defines);
    };
    let (cw, ch) = target
        .configured_canvas_size()
        .unwrap_or((target.canvas_dimensions().width, target.canvas_dimensions().height));
    if preset.width.cmp(&preset.height) != cw.cmp(&ch) {
        info!(
            "Reflowing logical canvas from {cw}x{ch} to {}x{} to match preset '{}'",
            preset.width, preset.height, preset.name
        );
        effective_defines.push(("__canvas".into(), format!("{}x{}", preset.width, preset.height)));
        let (rebuilt, rebuilt_graph) =
            crate::build::load_and_build_for_export_with_graph(input, &effective_defines);
        return (rebuilt, rebuilt_graph, effective_defines);
    }
    (target, graph, effective_defines)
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
    set: &[(String, String)],
) {
    info!("Rendering Animatix image: {}", input.display());
    let (target, _) = load_and_build_with_preset_sync(input, set, export_preset, explicit_canvas);
    let (width, height) = match resolve_preset(&target, export_preset) {
        Ok(Some(preset)) => export::output_dimensions(
            target.canvas_dimensions(),
            width,
            height,
            (preset.width, preset.height),
        ),
        Ok(None) => output_dimensions(&target, width, height, (1280, 720)),
        Err(message) => {
            error!("{message}");
            std::process::exit(2);
        },
    };
    if image::ImageFormat::from_path(&output_file).is_err() {
        error!(
            "Error: unsupported image output '{}': expected an image extension such as .png, .webp, or .jpg",
            output_file.display()
        );
        std::process::exit(1);
    }
    let options = export::ExportOptions::with_settings(export::ExportSettings {
        transparent,
        ..Default::default()
    });
    info!("Output image: {}x{} at {}s -> {}", width, height, time, output_file.display());
    let result = match &target {
        BuildTarget::MultiScene(comp) if debug_bounds && comp.has_scenes() => {
            let (scene_name, local_time_s, transition_blend) = comp.evaluate(time);
            match (transition_blend, comp.scenes.get(&scene_name)) {
                (None, Some(scene)) => export::render_image_timeline_with_options_and_grayscale(
                    scene.timeline.clone(),
                    width,
                    height,
                    local_time_s,
                    &output_file,
                    export_debug_options(true),
                    options,
                    grayscale,
                ),
                _ => export::render_image_composition_with_options_and_grayscale(
                    comp,
                    width,
                    height,
                    time,
                    &output_file,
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
                &output_file,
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
                &output_file,
                export_debug_options(debug_bounds),
                options,
                grayscale,
            )
        },
    };
    if let Err(e) = result {
        error!("Error: {e}");
        std::process::exit(1);
    }
    emit_summary(format!("Exported {} ({width}x{height} at {time:.2}s)", output_file.display()));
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
    set: &[(String, String)],
    incremental: Option<IncrementalRequest>,
) {
    if let Err(err) = super::doctor::ensure_ffmpeg_for_render() {
        error!("{err}");
        std::process::exit(1);
    }

    info!("Rendering Animatix video: {}", input.display());
    let (target, graph, effective_defines) =
        load_and_build_with_preset_sync_and_graph(input, set, export_preset, explicit_canvas);
    let hold = hold_spec.resolve(&target);

    if let Some(request) = incremental {
        let inc_options = super::chapters::IncrementalOptions {
            input: input.to_path_buf(),
            output: output_file.clone(),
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
            defines: effective_defines,
            cache_dir: request.cache_dir,
            dependencies: request.dependencies,
        };
        match request.mode {
            IncrementalMode::Always => {
                if let Err(err) =
                    super::chapters::run_incremental_with_loaded(inc_options, &target, &graph)
                {
                    error!("{err}");
                    std::process::exit(1);
                }
                emit_summary(format!("Exported {}", output_file.display()));
                return;
            },
            IncrementalMode::Auto => {
                match super::chapters::try_run_incremental_with_loaded(inc_options, &target, &graph)
                {
                    Ok(true) => {
                        emit_summary(format!("Exported {}", output_file.display()));
                        return;
                    },
                    Ok(false) => {
                        info!("Incremental chapter assembly ineligible; using single-pass export");
                    },
                    Err(err) => {
                        error!("{err}");
                        std::process::exit(1);
                    },
                }
            },
            IncrementalMode::Never => {},
        }
    }

    let (width, height, fps, settings) =
        match effective_video_settings(&target, width, height, fps, settings, export_preset) {
            Ok(settings) => settings,
            Err(message) => {
                error!("{message}");
                std::process::exit(2);
            },
        };
    let effective_duration = export::export_duration_s(target.duration_s(), hold, duration);
    info!(
        "Exporting {}x{} at {} FPS with {:.2}s full duration to {}",
        width,
        height,
        fps,
        effective_duration,
        output_file.display()
    );
    let debug_options = export_debug_options(debug_bounds);
    let options = export::ExportOptions {
        settings,
        skip_audio: no_audio,
        skip_subtitles: no_subtitles,
        ..Default::default()
    };
    let result = match (&target, scene) {
        (BuildTarget::MultiScene(comp), Some(scene)) => export::render_video_chapter_with_options(
            comp,
            scene,
            width,
            height,
            fps,
            effective_duration,
            &output_file,
            debug_options,
            options,
        ),
        (BuildTarget::MultiScene(comp), None) => export::render_video_composition_with_options(
            comp,
            width,
            height,
            fps,
            effective_duration,
            &output_file,
            debug_options,
            options,
        ),
        (BuildTarget::SingleScene(timeline), None) => export::render_video_timeline_with_options(
            timeline.clone(),
            width,
            height,
            fps,
            effective_duration,
            &output_file,
            debug_options,
            options,
        ),
        (BuildTarget::SingleScene(_), Some(_)) => Err(export::ExportError::VideoEncode(
            "--scene requires a named scene in the composition".into(),
        )),
    };
    if let Err(e) = result {
        error!("Error: {e}");
        std::process::exit(1);
    }
    emit_summary(format!(
        "Exported {} ({width}x{height}, {fps} fps, {effective_duration:.2}s)",
        output_file.display()
    ));
}

pub(super) fn effective_video_settings(
    target: &BuildTarget,
    width: Option<u32>,
    height: Option<u32>,
    fps: u32,
    settings: export::ExportSettings,
    export_preset: Option<&str>,
) -> Result<(u32, u32, u32, export::ExportSettings), String> {
    if let Some(preset) = resolve_preset(target, export_preset)? {
        let (width, height) =
            video_output_dimensions(target, width, height, (preset.width, preset.height));
        let video_codec = if settings.transparent {
            settings.video_codec
        } else {
            preset.video_codec
        };
        return Ok((
            width,
            height,
            preset.fps,
            export::ExportSettings {
                video_codec,
                h264_preset: preset.h264_preset,
                ..settings
            },
        ));
    }
    let fallback = target.configured_canvas_size().unwrap_or((1280, 720));
    let (width, height) = video_output_dimensions(target, width, height, fallback);
    Ok((width, height, fps, settings))
}

#[allow(clippy::too_many_arguments)]
fn run_gif(
    input: &Path,
    width: Option<u32>,
    height: Option<u32>,
    fps: u32,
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
    set: &[(String, String)],
) {
    info!("Rendering Animatix GIF: {}", input.display());
    let (target, _) = load_and_build_with_preset_sync(input, set, export_preset, explicit_canvas);
    let hold = hold_spec.resolve(&target);
    let (width, height, fps) = match resolve_preset(&target, export_preset) {
        Ok(Some(preset)) => {
            let (w, h) = export::output_dimensions(
                target.canvas_dimensions(),
                width,
                height,
                (preset.width, preset.height),
            );
            (w, h, preset.fps)
        },
        Ok(None) => {
            let (w, h) = output_dimensions(&target, width, height, (640, 360));
            (w, h, fps)
        },
        Err(message) => {
            error!("{message}");
            std::process::exit(2);
        },
    };
    let effective_duration = export::export_duration_s(target.duration_s(), hold, duration);
    info!(
        "Output configuration: {}x{} at {} FPS for {:.2}s -> {}",
        width,
        height,
        fps,
        effective_duration,
        output_file.display()
    );
    let debug_options = export_debug_options(debug_bounds);
    let options = export::ExportOptions::with_settings(export::ExportSettings {
        max_render_threads: threads,
        transparent,
        ..Default::default()
    });
    let result = match &target {
        BuildTarget::MultiScene(comp) => export::render_gif_composition_with_options(
            comp,
            width,
            height,
            fps,
            effective_duration,
            &output_file,
            debug_options,
            options,
        ),
        BuildTarget::SingleScene(timeline) => export::render_gif_timeline_with_options(
            timeline.clone(),
            width,
            height,
            fps,
            effective_duration,
            &output_file,
            debug_options,
            options,
        ),
    };
    if let Err(e) = result {
        error!("Error: {e}");
        std::process::exit(1);
    }
    let resolved_poster = poster.or_else(|| {
        (export_preset == Some(export::ExportPreset::ARTICLE_GIF.name))
            .then(|| default_poster_path(&output_file))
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
        let poster_res = match &target {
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
        if let Err(e) = poster_res {
            error!("Poster render error: {e}");
            std::process::exit(1);
        }
        report_gif_delivery(&output_file, Some((&poster_path, rest_time)));
    } else {
        report_gif_delivery(&output_file, None);
    }
}

fn run_subtitles(
    input: &Path,
    defines: &[(String, String)],
    track: Option<&str>,
    format: SubtitleFormat,
    output: &Path,
) -> Result<(), String> {
    let target = load_and_build_for_export(input, defines);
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

fn report_gif_delivery(gif_output: &Path, poster: Option<(&Path, f64)>) {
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
        emit_summary(format!(
            "Exported {} ({}{}) + poster {} (t={:.2}s)",
            gif_output.display(),
            size_label,
            budget,
            poster_path.display(),
            rest_time
        ));
    } else {
        emit_summary(format!("Exported {} ({}{})", gif_output.display(), size_label, budget));
    }
}

pub(super) fn export_debug_options(draw_bounds: bool) -> DebugRenderOptions {
    DebugRenderOptions {
        compute_hit_regions: false,
        draw_bounds,
        ..Default::default()
    }
}

fn output_dimensions(
    target: &BuildTarget,
    width: Option<u32>,
    height: Option<u32>,
    fallback: (u32, u32),
) -> (u32, u32) {
    export::output_dimensions(
        target.canvas_dimensions(),
        width,
        height,
        target.configured_canvas_size().unwrap_or(fallback),
    )
}

fn video_output_dimensions(
    target: &BuildTarget,
    width: Option<u32>,
    height: Option<u32>,
    fallback: (u32, u32),
) -> (u32, u32) {
    let (w, h) = export::output_dimensions(target.canvas_dimensions(), width, height, fallback);
    match (width, height) {
        (Some(_), None) => (w, h.saturating_add(h % 2)),
        (None, Some(_)) => (w.saturating_add(w % 2), h),
        _ => (w, h),
    }
}

fn resolve_preset(
    target: &BuildTarget,
    explicit: Option<&str>,
) -> Result<Option<export::ExportPreset>, String> {
    let configured = match target {
        BuildTarget::SingleScene(timeline) => timeline.export_preset(),
        BuildTarget::MultiScene(composition) => composition
            .scenes
            .values()
            .next()
            .and_then(|scene| scene.timeline.export_preset()),
    };
    explicit
        .or(configured)
        .map(|name| {
            export::ExportPreset::by_name(name).copied().ok_or_else(|| {
                let source = if explicit.is_some() {
                    ""
                } else {
                    " from config"
                };
                format!("Unknown export preset '{name}'{source}")
            })
        })
        .transpose()
}
