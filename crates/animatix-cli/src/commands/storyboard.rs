const MIN_BEAT_GAP_S: f64 = 0.05;

use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix_render::encode as export;
use clap::{Args as ClapArgs, ValueEnum};
use tracing::{error, info};

use super::render::export_debug_options;
use crate::build::{BuildOverrides, load_and_build_for_export};
use crate::frame_source::{DEFAULT_TOLERANCE, FrameView, frame_ink_fraction};
use crate::io_paths::{
    HoldSpec, derive_sibling_output, emit_summary, parse_hold_spec, parse_time_literal,
    resolve_scene_input,
};
use crate::review::samples::all_keyframe_times;

mod animatic;
pub mod beats;
mod comparison;
mod handoff;
mod interactive;

/// Storyboard mode selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum StoryboardMode {
    /// Semantic beat contact sheet PNG (default for image output).
    Beats,
    /// Zero-GPU semantic beat table (stdout text or JSON).
    Plan,
    /// Lightweight self-contained HTML animatic (default for `.html` output).
    Animatic,
    /// Frame-accurate interactive HTML storyboard player.
    Interactive,
    /// Adjacent frames around every chapter cut (or handoff leaving `--scene`).
    Cuts,
}

#[derive(ClapArgs, Debug)]
struct StoryboardRawArgs {
    /// Input Animatix scene file (.amx) or project directory
    #[arg(default_value = ".")]
    input: PathBuf,
    #[command(flatten)]
    set: crate::build::SetArgs,
    /// Storyboard mode (inferred from -o extension when omitted: `.html` -> `animatic`, else `beats`)
    #[arg(long, value_enum)]
    mode: Option<StoryboardMode>,
    /// Original scene file to show in the left column (comparison contact sheet).
    #[arg(long, conflicts_with_all = ["cols", "mode"])]
    compare: Option<PathBuf>,
    /// Named scene to compare (`--compare`) or whose outgoing handoff to sample (`--mode cuts`).
    #[arg(long, value_name = "NAME")]
    scene: Option<String>,
    /// Frame rate for `--mode cuts` (30 by default) or `--mode interactive` (20 by default)
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    fps: Option<u32>,
    /// Final hold duration for `--mode cuts`: `auto` or time literal (e.g. `0`, `1s`, `500ms`)
    #[arg(long, value_parser = parse_hold_spec)]
    hold: Option<HoldSpec>,
    /// Number of columns in the contact-sheet grid (default: auto, up to 4)
    #[arg(short = 'c', long)]
    cols: Option<usize>,
    /// Tile width in pixels (defaults to 480 or half scene resolution)
    #[arg(long)]
    tile_width: Option<u32>,
    /// Tile height in pixels (defaults to 270 or half scene resolution)
    #[arg(long)]
    tile_height: Option<u32>,
    /// Comma-separated timestamps to sample (e.g. `0,1.5s,400ms`), overriding beat detection
    #[arg(long, value_delimiter = ',', value_parser = parse_time_literal)]
    at: Option<Vec<f64>>,
    /// Maximum number of frames/beats to sample when auto-detecting (default: 8)
    #[arg(long, default_value_t = 8)]
    max_frames: usize,
    /// Maximum contact sheet width (default: 1536)
    #[arg(long, default_value_t = 1536)]
    max_width: u32,
    /// Draw per-node content bounding boxes for debugging
    #[arg(long)]
    debug_bounds: bool,
    /// Output format for `--mode plan`
    #[arg(long, value_enum, default_value_t = PlanFormat::Text)]
    format: PlanFormat,
    /// Write structured semantic beat metadata (paired 1:1 with tile indices) to JSON
    #[arg(long)]
    beats_json: Option<PathBuf>,
    /// Output filename (defaults to sibling `<stem>_storyboard.png`, `_animatic.html`, etc.)
    #[arg(short, long)]
    output: Option<PathBuf>,
}

#[derive(Debug)]
pub struct StoryboardArgs {
    input: PathBuf,
    set: crate::build::SetArgs,
    mode: Option<StoryboardMode>,
    compare: Option<PathBuf>,
    scene: Option<String>,
    fps: Option<u32>,
    hold: HoldSpec,
    cols: Option<usize>,
    tile_width: Option<u32>,
    tile_height: Option<u32>,
    at: Option<Vec<f64>>,
    max_frames: usize,
    max_width: u32,
    debug_bounds: bool,
    format: PlanFormat,
    beats_json: Option<PathBuf>,
    output: Option<PathBuf>,
}

impl clap::FromArgMatches for StoryboardArgs {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        let raw = StoryboardRawArgs::from_arg_matches(matches)?;
        Self::validate(raw, matches)
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

impl clap::Args for StoryboardArgs {
    fn augment_args(cmd: clap::Command) -> clap::Command {
        StoryboardRawArgs::augment_args(cmd)
    }

    fn augment_args_for_update(cmd: clap::Command) -> clap::Command {
        StoryboardRawArgs::augment_args_for_update(cmd)
    }
}

impl StoryboardArgs {
    fn validate(raw: StoryboardRawArgs, matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        let conflict = |msg: &str| clap::Error::raw(clap::error::ErrorKind::ArgumentConflict, msg);
        if raw.fps.is_some()
            && !matches!(raw.mode, Some(StoryboardMode::Cuts | StoryboardMode::Interactive))
        {
            return Err(conflict(
                "`--fps` is only supported with `--mode cuts` or `--mode interactive`
",
            ));
        }
        if raw.hold.is_some() && raw.mode != Some(StoryboardMode::Cuts) {
            return Err(conflict(
                "`--hold` is only supported with `--mode cuts`
",
            ));
        }
        if raw.at.is_some()
            && matches!(
                raw.mode,
                Some(
                    StoryboardMode::Interactive
                        | StoryboardMode::Cuts
                        | StoryboardMode::Plan
                        | StoryboardMode::Animatic
                )
            )
        {
            return Err(conflict(
                "`--at` is only supported for contact-sheet storyboards (`--mode beats`)
",
            ));
        }
        if raw.cols.is_some()
            && matches!(
                raw.mode,
                Some(
                    StoryboardMode::Cuts
                        | StoryboardMode::Interactive
                        | StoryboardMode::Plan
                        | StoryboardMode::Animatic
                )
            )
        {
            return Err(conflict(
                "`--cols` is only supported for contact-sheet storyboards (`--mode beats`)
",
            ));
        }
        let explicit_max_frames =
            matches.value_source("max_frames") == Some(clap::parser::ValueSource::CommandLine);
        if explicit_max_frames
            && matches!(raw.mode, Some(StoryboardMode::Cuts | StoryboardMode::Interactive))
        {
            return Err(conflict(
                "`--max-frames` cannot be combined with `--mode cuts` or `--mode interactive`
",
            ));
        }
        Ok(Self {
            input: raw.input,
            set: raw.set,
            mode: raw.mode,
            compare: raw.compare,
            scene: raw.scene,
            fps: raw.fps,
            hold: raw.hold.unwrap_or(HoldSpec::Auto),
            cols: raw.cols,
            tile_width: raw.tile_width,
            tile_height: raw.tile_height,
            at: raw.at,
            max_frames: raw.max_frames,
            max_width: raw.max_width,
            debug_bounds: raw.debug_bounds,
            format: raw.format,
            beats_json: raw.beats_json,
            output: raw.output,
        })
    }
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanFormat {
    Text,
    Json,
}

pub enum Sampling<'a> {
    Auto,
    Times(Vec<f64>),
    Handoff(&'a str),
    Cuts { fps: u32, hold: HoldSpec },
}

pub fn run(args: StoryboardArgs) {
    let StoryboardArgs {
        input,
        set,
        mode,
        compare,
        scene,
        fps,
        hold,
        cols,
        tile_width,
        tile_height,
        at,
        max_frames,
        max_width,
        debug_bounds,
        format,
        beats_json,
        output,
    } = args;

    let resolved_input = match resolve_scene_input(&input) {
        Ok(path) => path,
        Err(err) => {
            error!("{err}");
            std::process::exit(2);
        },
    };
    let set = set.overrides();

    if let Some(before) = compare {
        let result = comparison::render(
            &before,
            &resolved_input,
            scene.as_deref(),
            &set,
            tile_width,
            tile_height,
            max_width,
            at,
            max_frames,
            debug_bounds,
            output,
        );
        finish_result(result);
        return;
    }

    let html_output = output.as_deref().is_some_and(is_html_path);
    let effective_mode = mode.unwrap_or(if html_output {
        StoryboardMode::Animatic
    } else {
        StoryboardMode::Beats
    });

    let result = match effective_mode {
        StoryboardMode::Plan => {
            let target = load_and_build_for_export(&resolved_input, &set);
            let extracted = beats::extract_semantic_beats(&target, None);
            if let Some(json_path) = beats_json.as_deref()
                && let Err(e) = beats::write_beats_json(&extracted, json_path)
            {
                error!("Error: {e}");
                std::process::exit(1);
            }
            match format {
                PlanFormat::Text => print!("{}", beats::format_plan_table(&extracted)),
                PlanFormat::Json => {
                    let payload = serde_json::json!({
                        "schema_version": 1,
                        "beat_count": extracted.len(),
                        "beats": extracted,
                    });
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&payload).expect("serialize beats plan")
                    );
                },
            }
            return;
        },
        StoryboardMode::Animatic => animatic::export_animatic(
            &resolved_input,
            &set,
            Some(max_frames.max(2)),
            debug_bounds,
            beats_json.as_deref(),
            output,
        ),
        StoryboardMode::Interactive => {
            interactive::export(&resolved_input, &set, fps.unwrap_or(20), output)
        },
        StoryboardMode::Cuts => {
            let sampling = if let Some(from) = scene.as_deref() {
                Sampling::Handoff(from)
            } else {
                Sampling::Cuts {
                    fps: fps.unwrap_or(30),
                    hold,
                }
            };
            render_storyboard(
                &resolved_input,
                sampling,
                &set,
                cols,
                tile_width,
                tile_height,
                max_width,
                max_frames,
                debug_bounds,
                beats_json.as_deref(),
                output,
            )
        },
        StoryboardMode::Beats => {
            let sampling = match at {
                Some(times) => Sampling::Times(times),
                None => Sampling::Auto,
            };
            render_storyboard(
                &resolved_input,
                sampling,
                &set,
                cols,
                tile_width,
                tile_height,
                max_width,
                max_frames,
                debug_bounds,
                beats_json.as_deref(),
                output,
            )
        },
    };
    finish_result(result);
}

fn finish_result(result: Result<(PathBuf, usize), String>) {
    match result {
        Ok((output_file, frame_count)) => {
            info!("Storyboard saved to {} ({} frames)", output_file.display(), frame_count);
            emit_summary(format!(
                "Storyboard saved to {} ({frame_count} frames)",
                output_file.display()
            ));
        },
        Err(e) => {
            error!("Error: {e}");
            std::process::exit(1);
        },
    }
}

/// Same output as [`run`], without printing or exiting, for `audit --storyboard`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_storyboard(
    input: &Path,
    sampling: Sampling<'_>,
    set: &BuildOverrides,
    cols: Option<usize>,
    tile_width: Option<u32>,
    tile_height: Option<u32>,
    max_width: u32,
    max_frames: usize,
    debug_bounds: bool,
    beats_json: Option<&Path>,
    output: Option<PathBuf>,
) -> Result<(PathBuf, usize), String> {
    info!("Generating storyboard for {}", input.display());
    let target = load_and_build_for_export(input, set);
    let canvas_size = target.configured_canvas_size();
    let (default_tw, default_th) = canvas_size
        .map(|(w, h)| ((w / 2).clamp(320, 640), (h / 2).clamp(180, 360)))
        .unwrap_or((480, 270));
    let mut tile_width = tile_width.unwrap_or(default_tw);
    let height_was_explicit = tile_height.is_some();
    let mut tile_height = tile_height.unwrap_or(default_th);
    let canvas = target.canvas_dimensions();
    let render_width = Some(canvas.width);
    let render_height = Some(canvas.height);

    let cols = if matches!(sampling, Sampling::Cuts { .. }) {
        Some(2)
    } else {
        cols
    };
    let effective_cols = (cols.unwrap_or(4).max(1)).min(u32::MAX as usize) as u32;
    let margin = 12_u32;
    let gutter = 8_u32;
    let available_width = max_width
        .saturating_sub(2 * margin)
        .saturating_sub(effective_cols.saturating_sub(1).saturating_mul(gutter));
    let max_tile_width = (available_width / effective_cols).max(1);
    if tile_width > max_tile_width {
        tile_width = max_tile_width;
    }
    if !height_was_explicit {
        let aspect = default_th as f64 / default_tw.max(1) as f64;
        tile_height = ((tile_width as f64 * aspect).round() as u32).max(1);
    }

    let output_file = output.unwrap_or_else(|| derive_sibling_output(input, "_storyboard.png"));
    if image::ImageFormat::from_path(&output_file).is_err() {
        return Err(format!(
            "unsupported storyboard output '{}': expected an image extension (such as .png, .webp, or .jpg) or .html for an animatic",
            output_file.display()
        ));
    }

    let mut settings = export::StoryboardSettings {
        cols,
        tile_width,
        tile_height,
        render_width,
        render_height,
        times: Vec::new(),
        gutter: 8,
        margin: 12,
        header_height: 24,
        labels: None,
    };

    let debug_options = export_debug_options(debug_bounds);
    let duration = target.duration_s();
    let render_at = |times, mut settings: export::StoryboardSettings| {
        settings.times = times;
        match &target {
            BuildTarget::SingleScene(timeline) => export::render_storyboard_timeline(
                timeline.clone(),
                &settings,
                &output_file,
                debug_options,
            ),
            BuildTarget::MultiScene(comp) => {
                export::render_storyboard_composition(comp, &settings, &output_file, debug_options)
            },
        }
    };

    let result = match sampling {
        Sampling::Cuts { fps, hold } => {
            let BuildTarget::MultiScene(comp) = &target else {
                return Err("--mode cuts requires a composition with named scenes".into());
            };
            let hold_s = hold.resolve(&target);
            let authored_end = (hold_s == 0.0).then_some(duration);
            let end = export::export_duration_s(duration, hold_s, authored_end);
            export::render_storyboard_cuts(comp, fps, end, &settings, &output_file, debug_options)
        },
        Sampling::Handoff(from) => render_at(handoff::sample_times(&target, from)?, settings),
        Sampling::Times(times) => {
            if let Some(json_path) = beats_json {
                let extracted = beats::extract_semantic_beats(&target, Some(max_frames.max(2)));
                beats::write_beats_json(&extracted, json_path)?;
            }
            render_at(times, settings)
        },
        Sampling::Auto if max_frames == 0 => return Err("--max-frames must be positive".into()),
        Sampling::Auto if max_frames == 1 => {
            if let Some(json_path) = beats_json {
                let extracted = beats::extract_semantic_beats(&target, Some(2));
                beats::write_beats_json(&extracted, json_path)?;
            }
            render_at(vec![duration], settings)
        },
        Sampling::Auto
            if matches!(target, BuildTarget::SingleScene(_))
                && !all_keyframe_times(&target).iter().any(|&t| t > 0.0 && t < duration) =>
        {
            if let Some(json_path) = beats_json {
                let extracted = beats::extract_semantic_beats(&target, Some(max_frames.max(2)));
                beats::write_beats_json(&extracted, json_path)?;
            }
            const PROBE_COUNT: usize = 9;
            let count = if max_frames < 3 {
                max_frames.min(PROBE_COUNT)
            } else {
                PROBE_COUNT
            };
            settings.times = if count == 1 || duration <= 0.0 {
                vec![duration]
            } else {
                (0..count).map(|i| duration * (i as f64 / (count - 1) as f64)).collect()
            };
            export::render_storyboard_interval(
                &target,
                &settings,
                max_frames,
                &output_file,
                debug_options,
                |frame| {
                    FrameView::new(frame.width, frame.height, &frame.rgba).is_some_and(|view| {
                        f64::from(frame_ink_fraction(&view, DEFAULT_TOLERANCE)) >= 0.005
                    })
                },
            )
        },
        Sampling::Auto => {
            let extracted = beats::extract_semantic_beats(&target, Some(max_frames.max(2)));
            if let Some(json_path) = beats_json {
                beats::write_beats_json(&extracted, json_path)?;
            }
            if !extracted.is_empty() {
                let times = extracted.iter().map(|b| b.global_time_s).collect();
                settings.labels = Some(extracted.iter().map(beats::tile_header_label).collect());
                render_at(times, settings)
            } else {
                let times = compute_auto_storyboard_times(&target, max_frames);
                render_at(times, settings)
            }
        },
    };

    result.map(|frame_count| (output_file, frame_count)).map_err(|e| e.to_string())
}

/// Automatically select a diverse set of keyframe beat timestamps and the resting frame.
pub fn compute_auto_storyboard_times(target: &BuildTarget, max_frames: usize) -> Vec<f64> {
    let max_frames = max_frames.max(2);
    let mut key_times = all_keyframe_times(target);
    let duration_s = target.duration_s();

    if !duration_s.is_finite() || duration_s <= 0.001 {
        return vec![0.0];
    }

    key_times.dedup_by(|a, b| (*a - *b).abs() < 0.001);

    if key_times.is_empty() {
        let step = duration_s / (max_frames - 1) as f64;
        return (0..max_frames).map(|i| i as f64 * step).collect();
    }

    let step = duration_s / (max_frames - 1) as f64;
    let mut selected = Vec::with_capacity(max_frames);
    selected.push(0.0);

    let mut used_keys = std::collections::HashSet::new();

    for i in 1..(max_frames - 1) {
        let ideal_t = i as f64 * step;
        let mut best_k_idx = None;
        let mut best_key = None;
        let mut best_dist = step * 0.40;

        for (k_idx, &kt) in key_times.iter().enumerate() {
            if kt <= MIN_BEAT_GAP_S
                || kt >= duration_s - MIN_BEAT_GAP_S
                || used_keys.contains(&k_idx)
            {
                continue;
            }
            let dist = (kt - ideal_t).abs();
            if dist < best_dist {
                best_dist = dist;
                best_key = Some(kt);
                best_k_idx = Some(k_idx);
            }
        }

        if let Some(idx) = best_k_idx {
            used_keys.insert(idx);
        }

        selected.push(best_key.unwrap_or(ideal_t));
    }

    selected.push(duration_s);
    selected.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    selected.dedup_by(|a, b| (*a - *b).abs() < 0.02);

    while selected.len() < max_frames {
        let mut max_gap = 0.0;
        let mut insert_idx = 0;
        let mut midpoint = 0.0;
        for i in 0..(selected.len() - 1) {
            let gap = selected[i + 1] - selected[i];
            if gap > max_gap {
                max_gap = gap;
                insert_idx = i + 1;
                midpoint = selected[i] + gap / 2.0;
            }
        }
        if max_gap <= MIN_BEAT_GAP_S {
            break;
        }
        selected.insert(insert_idx, midpoint);
    }

    selected
}

fn is_html_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
}
