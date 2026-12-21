const MIN_BEAT_GAP_S: f64 = 0.05;

use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix_render::encode as export;
use animatix_render::offscreen::OffscreenRenderer;
use tracing::{error, info};

use super::render::export_debug_options;
use crate::build::load_and_build;
use crate::review::samples::all_keyframe_times;
mod animatic;
pub mod beats;
mod comparison;
mod handoff;
mod interactive;

use crate::frame_source::{
    DEFAULT_TOLERANCE, FrameView, frame_ink_fraction, render_frame_observable,
};

#[derive(clap::Args, Debug)]
pub struct StoryboardArgs {
    /// The input Animatix scene file (.amx)
    input: PathBuf,
    #[command(flatten)]
    set: crate::build::SetArgs,
    /// Original scene file to show in the left column.
    #[arg(long, conflicts_with = "cols")]
    compare: Option<PathBuf>,
    /// Compare this named scene at scene-local times in both files.
    #[arg(long, requires = "compare")]
    scene: Option<String>,
    /// Show the handoff leaving this named scene, including the middle of a timed overlap
    #[arg(long, conflicts_with_all = ["compare", "times"])]
    transition_from: Option<String>,
    /// Export a self-contained HTML storyboard with frame stepping and camera guides
    #[arg(long, group = "timed_storyboard", conflicts_with_all = ["compare", "times", "transition_from", "cuts", "cols", "max_frames", "fast", "min_ink", "tile_width", "tile_height", "max_width", "debug_bounds", "hold"])]
    interactive: bool,
    /// Review every chapter cut as adjacent output frames, followed by each chapter's midpoint
    #[arg(long, group = "timed_storyboard", conflicts_with_all = ["compare", "times", "transition_from", "cols", "max_frames", "fast", "min_ink"])]
    cuts: bool,
    /// Frame rate for --cuts (30 by default) or --interactive (20 by default)
    #[arg(long, requires = "timed_storyboard", default_value_if("interactive", "true", "20"), default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..))]
    fps: u32,
    /// Final hold in seconds for --cuts. Use 0 to end at the authored duration.
    #[arg(long, requires = "cuts", default_value_t = export::DEFAULT_HOLD_SECONDS,
            value_parser = crate::commands::check::parse_sample_time)]
    hold: f64,
    /// Number of columns in the grid (default: auto, up to 4)
    #[arg(short = 'c', long)]
    cols: Option<usize>,
    /// Tile width in pixels (defaults to 480 or half scene resolution)
    #[arg(long)]
    tile_width: Option<u32>,
    /// Tile height in pixels (defaults to 270 or half scene resolution)
    #[arg(long)]
    tile_height: Option<u32>,
    /// Comma-separated timestamps in seconds to sample (overrides automatic keyframe detection)
    #[arg(long, value_delimiter = ',')]
    times: Option<Vec<f64>>,
    /// Maximum number of frames to sample when auto-detecting (default: 8)
    #[arg(long, default_value_t = 8)]
    max_frames: usize,
    /// Maximum contact sheet width (default: 1536)
    #[arg(long, default_value_t = 1536)]
    max_width: u32,
    /// Minimum ink fraction for a frame to be included in the storyboard (default: 0.005)
    #[arg(long, default_value_t = 0.005)]
    min_ink: f64,
    /// Skip the ink scan when choosing automatic samples
    #[arg(long)]
    fast: bool,
    /// Draw per-node content bounding boxes for debugging
    #[arg(long)]
    debug_bounds: bool,
    /// Print a zero-GPU semantic beat table (or JSON with --format json) to stdout
    #[arg(long, conflicts_with_all = ["compare", "interactive", "animatic", "cuts", "transition_from", "times"])]
    plan: bool,
    /// Output format for --plan
    #[arg(long, value_enum, default_value_t = PlanFormat::Text, requires = "plan")]
    format: PlanFormat,
    /// Write structured semantic beat metadata (paired 1:1 with tile indices) to JSON
    #[arg(long)]
    beats_json: Option<PathBuf>,
    /// Export a lightweight self-contained HTML animatic (1 frame per semantic beat + optional audio)
    #[arg(long, conflicts_with_all = ["compare", "interactive", "cuts", "transition_from", "times", "cols", "tile_width", "tile_height", "max_width", "fast", "min_ink", "hold"])]
    animatic: bool,
    /// Output filename (defaults to `<name>_storyboard.png` or `<name>_storyboard.html`)
    #[arg(short, long)]
    output: Option<PathBuf>,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanFormat {
    Text,
    Json,
}

pub enum Sampling<'a> {
    Auto,
    Times(Vec<f64>),
    Handoff(&'a str),
    Cuts { fps: u32, hold: f64 },
}

pub fn run(args: StoryboardArgs) {
    let StoryboardArgs {
        input,
        set,
        compare,
        scene,
        transition_from,
        interactive,
        cuts,
        fps,
        hold,
        cols,
        tile_width,
        tile_height,
        times,
        max_frames,
        max_width,
        min_ink,
        fast,
        debug_bounds,
        plan,
        format,
        beats_json,
        animatic,
        output,
    } = args;
    let set = set.overrides();
    let html_output = output.as_deref().is_some_and(is_html_path);
    if plan {
        let (target, _) = load_and_build(&input, &set);
        let beats = beats::extract_semantic_beats(&target, None);
        if let Some(json_path) = beats_json.as_deref()
            && let Err(e) = beats::write_beats_json(&beats, json_path)
        {
            error!("Error: {e}");
            std::process::exit(1);
        }
        match format {
            PlanFormat::Text => print!("{}", beats::format_plan_table(&beats)),
            PlanFormat::Json => {
                let payload = serde_json::json!({
                    "schema_version": 1,
                    "beat_count": beats.len(),
                    "beats": beats,
                });
                println!(
                    "{}",
                    serde_json::to_string_pretty(&payload).expect("serialize beats plan")
                );
            },
        }
        return;
    }
    let result = if animatic {
        animatic::export_animatic(
            &input,
            &set,
            Some(max_frames.max(2)),
            debug_bounds,
            beats_json.as_deref(),
            output,
        )
    } else if interactive {
        interactive::export(&input, &set, fps, output)
    } else if html_output {
        if compare.is_some()
            || cuts
            || transition_from.is_some()
            || times.is_some()
            || cols.is_some()
            || tile_width.is_some()
            || tile_height.is_some()
            || fast
            || debug_bounds
        {
            Err(
                "HTML output uses interactive storyboard mode and cannot be combined with contact-sheet options; use an image output extension (such as .png) or omit contact-sheet flags"
                    .to_string(),
            )
        } else {
            interactive::export(&input, &set, 20, output)
        }
    } else if let Some(before) = compare {
        comparison::render(
            &before,
            &input,
            scene.as_deref(),
            &set,
            tile_width,
            tile_height,
            max_width,
            min_ink,
            fast,
            times,
            max_frames,
            debug_bounds,
            output,
        )
    } else {
        let sampling = if cuts {
            Sampling::Cuts { fps, hold }
        } else if let Some(from) = &transition_from {
            Sampling::Handoff(from)
        } else if let Some(times) = times {
            Sampling::Times(times)
        } else {
            Sampling::Auto
        };
        if let Some(json_path) = beats_json.as_deref() {
            let (target, _) = load_and_build(&input, &set);
            let extracted = beats::extract_semantic_beats(&target, Some(max_frames.max(2)));
            if let Err(e) = beats::write_beats_json(&extracted, json_path) {
                error!("Error: {e}");
                std::process::exit(1);
            }
        }
        render_storyboard(
            &input,
            sampling,
            &set,
            cols,
            tile_width,
            tile_height,
            max_width,
            min_ink,
            fast,
            max_frames,
            debug_bounds,
            output,
        )
    };
    match result {
        Ok((output_file, frame_count)) => {
            info!("Storyboard saved to {} ({} frames)", output_file.display(), frame_count);
        },
        Err(e) => {
            error!("Error: {e}");
            std::process::exit(1);
        },
    }
}

/// Same output as [`run`], without printing or exiting, for `audit --storyboard`.
pub(crate) fn render_storyboard(
    input: &Path,
    sampling: Sampling<'_>,
    set: &[(String, String)],
    cols: Option<usize>,
    tile_width: Option<u32>,
    tile_height: Option<u32>,
    max_width: u32,
    min_ink: f64,
    fast: bool,
    max_frames: usize,
    debug_bounds: bool,
    output: Option<PathBuf>,
) -> Result<(PathBuf, usize), String> {
    info!("Generating storyboard for {}", input.display());
    let (target, _) = load_and_build(input, set);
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

    // Bound the contact sheet width using the exporter's maximum of four
    // columns when the count is unspecified.
    let cols = if matches!(sampling, Sampling::Cuts { .. }) {
        Some(2)
    } else {
        cols
    };
    let effective_cols = cols.unwrap_or(4).max(1) as u32;
    let margin = 12_u32;
    let gutter = 8_u32;
    let available_width = max_width
        .saturating_sub(2 * margin)
        .saturating_sub((effective_cols - 1) * gutter);
    let max_tile_width = (available_width / effective_cols).max(1);
    if tile_width > max_tile_width {
        tile_width = max_tile_width;
    }
    if !height_was_explicit {
        let aspect = default_th as f64 / default_tw.max(1) as f64;
        tile_height = ((tile_width as f64 * aspect).round() as u32).max(1);
    }

    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("storyboard");
    let output_file = output.unwrap_or_else(|| PathBuf::from(format!("{}_storyboard.png", stem)));
    if image::ImageFormat::from_path(&output_file).is_err() {
        return Err(format!(
            "unsupported storyboard output '{}': expected an image extension (such as .png, .webp, or .jpg) or .html for an interactive storyboard",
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
                return Err("--cuts requires a composition with named scenes".into());
            };
            let authored_end = (hold == 0.0).then_some(duration);
            let end = export::export_duration_s(duration, hold, authored_end);
            export::render_storyboard_cuts(comp, fps, end, &settings, &output_file, debug_options)
        },
        Sampling::Auto if max_frames == 0 => return Err("--max-frames must be positive".into()),
        Sampling::Auto if !all_keyframe_times(&target).iter().any(|&t| t > 0.0 && t < duration) => {
            // Probe eighths of a cue-free interval. Fast mode only renders candidates
            // that fit within the requested contact sheet.
            const PROBE_COUNT: usize = 9;
            let count = if max_frames < 3 || fast {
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
                    fast || FrameView::new(frame.width, frame.height, &frame.rgba).is_some_and(
                        |view| f64::from(frame_ink_fraction(&view, DEFAULT_TOLERANCE)) >= min_ink,
                    )
                },
            )
        },
        Sampling::Handoff(from) => render_at(handoff::sample_times(&target, from)?, settings),
        Sampling::Times(times) => render_at(times, settings),
        Sampling::Auto if max_frames == 1 => render_at(vec![duration], settings),
        Sampling::Auto => {
            let extracted = beats::extract_semantic_beats(&target, Some(max_frames.max(2)));
            if !extracted.is_empty() && fast {
                let times = extracted.iter().map(|b| b.global_time_s).collect();
                settings.labels = Some(extracted.iter().map(beats::tile_header_label).collect());
                render_at(times, settings)
            } else {
                let times = select_storyboard_times(&target, max_frames, min_ink, fast);
                settings.labels = Some(
                    times
                        .iter()
                        .enumerate()
                        .filter_map(|(idx, &t)| {
                            extracted
                                .iter()
                                .min_by(|a, b| {
                                    (a.global_time_s - t)
                                        .abs()
                                        .partial_cmp(&(b.global_time_s - t).abs())
                                        .unwrap_or(std::cmp::Ordering::Equal)
                                })
                                .map(|b| {
                                    format!("#{:02} {} @{} {:.1}s", idx + 1, b.scene, b.label, t)
                                })
                        })
                        .collect(),
                );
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

    if duration_s <= 0.001 {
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

/// Select storyboard times from keyframe intervals.
///
/// Avoid often-empty keyframe boundaries. Fast mode uses interval midpoints;
/// otherwise select the richest rendered interior above `min_ink`, up to
/// `max_frames`.
pub(crate) fn select_storyboard_times(
    target: &BuildTarget,
    max_frames: usize,
    min_ink: f64,
    fast: bool,
) -> Vec<f64> {
    let max_frames = max_frames.max(2);
    let mut key_times = all_keyframe_times(target);
    let duration_s = target.duration_s();

    if duration_s <= 0.001 {
        return vec![0.0];
    }

    key_times.dedup_by(|a, b| (*a - *b).abs() < 0.001);

    let mut boundaries = vec![0.0];
    boundaries.extend(key_times);
    boundaries.push(duration_s);
    boundaries.dedup_by(|a, b| (*a - *b).abs() < 0.001);

    let mut intervals: Vec<(f64, f64)> = boundaries
        .windows(2)
        .filter_map(|pair| {
            let gap = pair[1] - pair[0];
            (gap >= 0.01).then_some((pair[0], pair[1]))
        })
        .collect();
    if intervals.is_empty() {
        return vec![duration_s * 0.5];
    }

    // At most one tile per interval, evenly spread when there are too many.
    if intervals.len() > max_frames {
        let total = intervals.len();
        intervals =
            (0..max_frames).map(|i| intervals[i * (total - 1) / (max_frames - 1)]).collect();
    }

    let mut selected = Vec::new();
    if fast {
        for (start, end) in &intervals {
            selected.push(start + (end - start) * 0.5);
        }
    } else {
        let mut renderer = match OffscreenRenderer::new() {
            Ok(renderer) => renderer,
            // No GPU: fall back to midpoints rather than failing the command.
            Err(_) => return select_storyboard_times(target, max_frames, min_ink, true),
        };
        let dimensions = target.canvas_dimensions();
        for (start, end) in &intervals {
            let gap = end - start;
            let mut best_t = start + gap * 0.5;
            let mut best_ink = 0.0_f32;
            for fraction in [0.25_f64, 0.5, 0.75] {
                let t = start + gap * fraction;
                if let Ok(observable) =
                    render_frame_observable(&mut renderer, target, dimensions, t)
                    && let Some(view) = FrameView::new(
                        observable.frame.width,
                        observable.frame.height,
                        &observable.frame.rgba,
                    )
                {
                    let ink = frame_ink_fraction(&view, DEFAULT_TOLERANCE);
                    if ink > best_ink {
                        best_ink = ink;
                        best_t = t;
                    }
                }
            }
            if best_ink >= min_ink as f32 {
                selected.push(best_t);
            }
        }
        if selected.is_empty() {
            selected.push(
                intervals
                    .iter()
                    .map(|(start, end)| start + (end - start) * 0.5)
                    .fold(0.0_f64, f64::max),
            );
        }
    }

    // Backfill to the requested frame count by splitting the largest gaps.
    while selected.len() < max_frames {
        selected.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mut split_at = 0;
        let mut max_gap = 0.0;
        for i in 0..selected.len().saturating_sub(1) {
            let gap = selected[i + 1] - selected[i];
            if gap > max_gap {
                max_gap = gap;
                split_at = i + 1;
            }
        }
        if max_gap <= MIN_BEAT_GAP_S {
            break;
        }
        let midpoint = selected[split_at - 1] + max_gap * 0.5;
        selected.insert(split_at, midpoint);
    }

    selected.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    selected.dedup_by(|a, b| (*a - *b).abs() < 0.02);
    selected
}

fn is_html_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
}
