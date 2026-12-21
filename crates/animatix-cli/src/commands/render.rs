use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix::timeline::DebugRenderOptions;
use animatix_render::encode as export;
use clap::Args as ClapArgs;
use clap::{Subcommand, ValueEnum};
use tracing::{error, info};

use crate::build::{SetArgs, load_and_build_for_export};

/// Incremental chapter assembly mode for `animatix render video`.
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

/// CLI argument bundle for `animatix render`.
#[derive(ClapArgs, Debug)]
pub struct RenderArgs {
    #[command(subcommand)]
    pub kind: RenderKind,
}

#[derive(Subcommand, Debug)]
pub enum RenderKind {
    /// Render a specific frame to an image file (PNG/JPEG/WebP)
    Image(ImageArgs),
    /// Render a scene to a video file
    Video(VideoArgs),
    /// Render a scene to an animated GIF file
    Gif(GifArgs),
    /// Generate an interactive HTML `<amx-player>` embed with GIF/poster fallback
    Embed(super::render_embed::EmbedArgs),
    /// Export an independent PNG/WebP frame sequence
    Frames(super::render_frames::FramesArgs),
}

#[derive(ClapArgs, Debug)]
pub struct ImageArgs {
    /// The input Animatix scene file (.amx)
    pub input: PathBuf,
    #[command(flatten)]
    pub set: SetArgs,

    /// Output image width (defaults to the configured canvas size, else 1280)
    #[arg(long)]
    pub width: Option<u32>,

    /// Output image height (defaults to the configured canvas size, else 720)
    #[arg(long)]
    pub height: Option<u32>,

    /// Render time in seconds
    #[arg(long, default_value_t = 0.0)]
    pub time: f64,

    /// Output filename
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Draw per-node content bounding boxes for debugging
    #[arg(long)]
    pub debug_bounds: bool,

    /// Convert the final rendered RGB image to grayscale, preserving alpha
    #[arg(long)]
    pub grayscale: bool,
}

#[derive(ClapArgs, Debug)]
pub struct VideoArgs {
    /// The input Animatix scene file (.amx)
    pub input: PathBuf,
    #[command(flatten)]
    pub set: SetArgs,

    /// Export a named chapter from a multi-scene composition
    #[arg(long, value_name = "NAME")]
    pub scene: Option<String>,

    /// Omit the audio track
    #[arg(long)]
    pub no_audio: bool,

    /// Output video width (defaults to the configured canvas size, else 1280)
    #[arg(long)]
    pub width: Option<u32>,

    /// Output video height (defaults to the configured canvas size, else 720)
    #[arg(long)]
    pub height: Option<u32>,

    /// Output framerate
    #[arg(long, default_value_t = 30)]
    pub fps: u32,

    /// Full export duration in seconds. If omitted, auto-detects from timeline length.
    #[arg(long)]
    pub duration: Option<f64>,

    /// Seconds to hold the last frame after the last animation ends. Applied only when
    /// --duration is omitted.
    #[arg(long, default_value_t = animatix_render::encode::DEFAULT_HOLD_SECONDS)]
    pub hold: f64,

    /// Output filename
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Draw per-node content bounding boxes for debugging
    #[arg(long)]
    pub debug_bounds: bool,

    /// Maximum render threads (auto or a number)
    #[arg(short = 'j', long, default_value = "auto")]
    pub threads: export::MaxRenderThreads,

    /// Video codec: auto, libx264, h264_nvenc, h264_vaapi, vp9
    #[arg(long, default_value = "auto")]
    pub codec: export::VideoCodec,

    /// libx264 preset: ultrafast, superfast, veryfast, faster, fast, medium, slow, slower,
    /// veryslow
    #[arg(long, default_value = "medium")]
    pub preset: export::H264Preset,

    /// Named export preset (720p30, 1080p30, 1080p60, 4k30). Overrides
    /// width/height/fps/codec/preset.
    #[arg(long)]
    pub export_preset: Option<String>,

    /// Incremental chapter export mode (bare `--incremental` implies `always`)
    #[arg(
        long,
        value_enum,
        num_args = 0..=1,
        default_value_t = IncrementalMode::Auto,
        default_missing_value = "always",
        require_equals = true,
        conflicts_with = "no_incremental"
    )]
    pub incremental: IncrementalMode,

    /// Force single-pass streaming export (alias for `--incremental=never`)
    #[arg(long, conflicts_with = "incremental")]
    pub no_incremental: bool,

    /// Chapter/audio cache directory (default: OS user cache dir `animatix/chapters`)
    #[arg(long, value_name = "DIR")]
    pub cache_dir: Option<PathBuf>,

    /// Additional file that affects rendering, such as an installed font (repeatable)
    #[arg(long = "dependency", value_name = "FILE")]
    pub dependency: Vec<PathBuf>,
}

#[derive(ClapArgs, Debug)]
pub struct GifArgs {
    /// The input Animatix scene file (.amx)
    pub input: PathBuf,
    #[command(flatten)]
    pub set: SetArgs,

    /// Output GIF width (defaults to the configured canvas size, else 640)
    #[arg(long)]
    pub width: Option<u32>,

    /// Output GIF height (defaults to the configured canvas size, else 360)
    #[arg(long)]
    pub height: Option<u32>,

    /// Output framerate
    #[arg(long, default_value_t = 15)]
    pub fps: u32,

    /// Render duration in seconds. If omitted, auto-detects from timeline length.
    #[arg(long)]
    pub duration: Option<f64>,

    /// Seconds to hold the last frame after the last animation ends. Applied only when
    /// --duration is omitted.
    #[arg(long, default_value_t = 1.0)]
    pub hold: f64,

    /// Output filename
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Draw per-node content bounding boxes for debugging
    #[arg(long)]
    pub debug_bounds: bool,

    /// Maximum render threads (auto or a number)
    #[arg(short = 'j', long, default_value = "auto")]
    pub threads: export::MaxRenderThreads,

    /// Named export preset (article-gif, 720p30, 1080p30, 1080p60, 4k30). Overrides width/height/fps.
    #[arg(long)]
    pub export_preset: Option<String>,

    /// Also export a resting-frame PNG poster beside the GIF (automatic for --export-preset article-gif)
    #[arg(long, value_name = "PATH")]
    pub poster: Option<PathBuf>,

    /// Timestamp in seconds for the resting-frame PNG poster (defaults to end of timeline)
    #[arg(long, value_name = "SECS")]
    pub poster_time: Option<f64>,
}

pub fn dispatch(args: RenderArgs) {
    match args.kind {
        RenderKind::Image(args) => run_image(
            &args.input,
            args.width,
            args.height,
            args.time,
            args.output,
            args.debug_bounds,
            args.grayscale,
            &args.set.overrides(),
        ),
        RenderKind::Video(args) => {
            let mode = if args.no_incremental {
                IncrementalMode::Never
            } else {
                args.incremental
            };
            let incremental = (mode != IncrementalMode::Never).then_some(IncrementalRequest {
                mode,
                cache_dir: args.cache_dir.clone(),
                dependencies: args.dependency.clone(),
            });
            run_video(
                &args.input,
                args.scene.as_deref(),
                args.no_audio,
                args.width,
                args.height,
                args.fps,
                args.duration,
                args.hold,
                args.output,
                args.debug_bounds,
                export::ExportSettings {
                    max_render_threads: args.threads,
                    video_codec: args.codec,
                    h264_preset: args.preset,
                },
                args.export_preset.as_deref(),
                &args.set.overrides(),
                incremental,
            );
        },
        RenderKind::Gif(args) => run_gif(
            &args.input,
            args.width,
            args.height,
            args.fps,
            args.duration,
            args.hold,
            args.output,
            args.debug_bounds,
            args.threads,
            args.export_preset.as_deref(),
            args.poster,
            args.poster_time,
            &args.set.overrides(),
        ),
        RenderKind::Embed(args) => super::render_embed::run_embed(args),
        RenderKind::Frames(args) => super::render_frames::run_frames(args),
    }
}

/// Incremental chapter export request attached to `render video`.
pub struct IncrementalRequest {
    pub mode: IncrementalMode,
    pub cache_dir: Option<PathBuf>,
    pub dependencies: Vec<PathBuf>,
}

pub fn run_image(
    input: &Path,
    width: Option<u32>,
    height: Option<u32>,
    time: f64,
    output: Option<PathBuf>,
    debug_bounds: bool,
    grayscale: bool,
    set: &[(String, String)],
) {
    info!("Rendering Animatix image: {}", input.display());
    let target = load_and_build_for_export(input, set);
    let (width, height) = output_dimensions(&target, width, height, (1280, 720));
    let output_file = output.unwrap_or_else(|| PathBuf::from(format!("animatix_{}s.png", time)));
    if image::ImageFormat::from_path(&output_file).is_err() {
        error!(
            "Error: unsupported image output '{}': expected an image extension such as .png, .webp, or .jpg",
            output_file.display()
        );
        std::process::exit(1);
    }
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
                    export::ExportOptions::default(),
                    grayscale,
                ),
                (Some(_), _) => {
                    tracing::warn!(
                        "--debug-bounds is not supported during multi-scene transition blends; rendering without bounds"
                    );
                    export::render_image_composition_with_grayscale(
                        comp,
                        width,
                        height,
                        time,
                        &output_file,
                        grayscale,
                    )
                },
                (None, None) => export::render_image_composition_with_grayscale(
                    comp,
                    width,
                    height,
                    time,
                    &output_file,
                    grayscale,
                ),
            }
        },
        BuildTarget::MultiScene(comp) => export::render_image_composition_with_grayscale(
            comp,
            width,
            height,
            time,
            &output_file,
            grayscale,
        ),
        BuildTarget::SingleScene(timeline) => {
            export::render_image_timeline_with_options_and_grayscale(
                timeline.clone(),
                width,
                height,
                time,
                &output_file,
                export_debug_options(debug_bounds),
                export::ExportOptions::default(),
                grayscale,
            )
        },
    };
    if let Err(e) = result {
        error!("Error: {e}");
        std::process::exit(1);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_video(
    input: &Path,
    scene: Option<&str>,
    no_audio: bool,
    width: Option<u32>,
    height: Option<u32>,
    fps: u32,
    duration: Option<f64>,
    hold: f64,
    output: Option<PathBuf>,
    debug_bounds: bool,
    settings: export::ExportSettings,
    export_preset: Option<&str>,
    set: &[(String, String)],
    incremental: Option<IncrementalRequest>,
) {
    if let Err(err) = super::setup::ensure_ffmpeg_for_render() {
        error!("{err}");
        std::process::exit(1);
    }

    if let Some(request) = incremental {
        match request.mode {
            IncrementalMode::Always => {
                let Some(output_file) = output else {
                    error!("render video --incremental requires -o/--output ending in .mp4");
                    std::process::exit(2);
                };
                let options = super::chapters::IncrementalOptions {
                    input: input.to_path_buf(),
                    output: output_file,
                    scene: scene.map(str::to_owned),
                    no_audio,
                    width,
                    height,
                    fps,
                    duration,
                    hold,
                    debug_bounds,
                    settings,
                    export_preset: export_preset.map(str::to_owned),
                    defines: set.to_vec(),
                    cache_dir: request.cache_dir,
                    dependencies: request.dependencies,
                };
                if let Err(err) = super::chapters::run_incremental(options) {
                    error!("{err}");
                    std::process::exit(1);
                }
                return;
            },
            IncrementalMode::Auto => {
                if let Some(output_file) = output.as_ref() {
                    let options = super::chapters::IncrementalOptions {
                        input: input.to_path_buf(),
                        output: output_file.clone(),
                        scene: scene.map(str::to_owned),
                        no_audio,
                        width,
                        height,
                        fps,
                        duration,
                        hold,
                        debug_bounds,
                        settings,
                        export_preset: export_preset.map(str::to_owned),
                        defines: set.to_vec(),
                        cache_dir: request.cache_dir,
                        dependencies: request.dependencies,
                    };
                    match super::chapters::try_run_incremental(options) {
                        Ok(true) => return,
                        Ok(false) => {
                            info!(
                                "Incremental chapter assembly ineligible; using single-pass export"
                            );
                        },
                        Err(err) => {
                            error!("{err}");
                            std::process::exit(1);
                        },
                    }
                }
            },
            IncrementalMode::Never => {},
        }
    }

    info!("Rendering Animatix video: {}", input.display());
    let target = load_and_build_for_export(input, set);
    let (width, height, fps, settings) =
        match effective_video_settings(&target, width, height, fps, settings, export_preset) {
            Ok(settings) => settings,
            Err(message) => {
                error!("{message}");
                std::process::exit(2);
            },
        };
    let effective_duration = export::export_duration_s(target.duration_s(), hold, duration);
    let output_file = output.unwrap_or_else(|| default_output_file("mp4"));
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
        return Ok((
            width,
            height,
            preset.fps,
            export::ExportSettings {
                video_codec: preset.video_codec,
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
pub fn run_gif(
    input: &Path,
    width: Option<u32>,
    height: Option<u32>,
    fps: u32,
    duration: Option<f64>,
    hold: f64,
    output: Option<PathBuf>,
    debug_bounds: bool,
    threads: export::MaxRenderThreads,
    export_preset: Option<&str>,
    poster: Option<PathBuf>,
    poster_time: Option<f64>,
    set: &[(String, String)],
) {
    info!("Rendering Animatix GIF: {}", input.display());
    let target = load_and_build_for_export(input, set);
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
    let output_file = output.unwrap_or_else(|| default_output_file("gif"));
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
        let poster_res = match &target {
            BuildTarget::MultiScene(comp) => export::render_image_composition_with_grayscale(
                comp,
                width,
                height,
                rest_time,
                &poster_path,
                false,
            ),
            BuildTarget::SingleScene(timeline) => {
                export::render_image_timeline_with_options_and_grayscale(
                    timeline.clone(),
                    width,
                    height,
                    rest_time,
                    &poster_path,
                    debug_options,
                    export::ExportOptions::default(),
                    false,
                )
            },
        };
        if let Err(e) = poster_res {
            error!("Poster render error: {e}");
            std::process::exit(1);
        }
        report_gif_delivery(&output_file, Some((&poster_path, rest_time)));
    } else if export_preset == Some(export::ExportPreset::ARTICLE_GIF.name) {
        report_gif_delivery(&output_file, None);
    }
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
        println!(
            "\nExported {} ({}{}) + poster {} (t={:.2}s)",
            gif_output.display(),
            size_label,
            budget,
            poster_path.display(),
            rest_time
        );
    } else {
        println!("\nExported {} ({}{})", gif_output.display(), size_label, budget);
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
    // Explicit and preset sizes are validated by the encoder. An inferred
    // dimension can be rounded to an even pixel count for YUV 4:2:0.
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

/// Generates a timestamped default filename when `--output` is omitted.
fn default_output_file(ext: &str) -> PathBuf {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    PathBuf::from(format!("animatix_{}.{ext}", now.as_secs()))
}
