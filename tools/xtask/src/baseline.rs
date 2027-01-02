//! `cargo xtask baseline`: visual regression snapshots and comparison.

use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix::timeline::{DebugRenderOptions, SceneDimensions};
use animatix_render::offscreen::{OffscreenRenderer, RenderedFrame};
use clap::Args as ClapArgs;
use sha2::{Digest, Sha256};
use tracing::{error, warn};

use crate::baseline_regions::{self, RegionDiffResult, RegionSpec};

/// Per-channel tolerance (0.02 ≈ 5/255) that ignores dithering and rounding.
const DEFAULT_TOLERANCE: f64 = 0.02;

/// CLI argument bundle for `cargo xtask baseline`.
#[derive(ClapArgs, Debug)]
pub struct BaselineArgs {
    /// Path to the .amx file
    pub input: PathBuf,

    /// Update or generate baseline snapshots
    #[arg(long)]
    pub update: bool,

    /// Precise sample times in seconds (comma-separated, overrides auto keyframes)
    #[arg(long, value_delimiter = ',')]
    pub times: Option<Vec<f64>>,

    /// Maximum number of frames to sample when auto-detecting (default: 8)
    #[arg(long, default_value_t = 8)]
    pub max_frames: usize,

    /// Differing pixel ratio threshold (default: 0.001)
    #[arg(long, default_value_t = 0.001)]
    pub threshold: f64,

    /// Output snapshot width in pixels (defaults to the logical canvas width)
    #[arg(long)]
    pub width: Option<u32>,

    /// Output snapshot height in pixels (defaults to the logical canvas height)
    #[arg(long)]
    pub height: Option<u32>,

    /// Output format (text or json)
    #[arg(long, value_enum, default_value = "text")]
    pub format: OutputFormat,

    /// Override a build-time variable: `--set NAME=VALUE` (repeatable)
    #[arg(long = "set", value_parser = parse_set_pair)]
    pub set: Vec<(String, String)>,

    /// Region-scoped diff budget: `[label=]x,y,w,h:max_diff[@tolerance]` (repeatable)
    #[arg(long = "region", value_parser = baseline_regions::parse_region_spec)]
    pub region: Vec<RegionSpec>,

    /// JSON file defining region-scoped diff budgets
    #[arg(long = "regions-file")]
    pub regions_file: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
}

fn parse_set_pair(raw: &str) -> Result<(String, String), String> {
    let (name, value) =
        raw.split_once('=').ok_or_else(|| format!("expected NAME=VALUE, got '{raw}'"))?;
    Ok((name.trim().to_string(), value.trim().to_string()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Debug)]
struct FrameComparison {
    time_s: f64,
    changed_fraction: f32,
    unscoped_changed_fraction: Option<f32>,
    regions: Vec<RegionDiffResult>,
    baseline_path: String,
    diff_image_path: Option<String>,
}

#[derive(Debug)]
struct BaselineOutcome {
    exit_code: i32,
    json_value: serde_json::Value,
    text_summary: String,
}

#[derive(Debug)]
struct ManifestData {
    frames: Vec<(usize, f64, String)>,
    regions: Vec<RegionSpec>,
}

/// Install no plugins; `xtask` snapshots the built-in language surface only.
fn load_target(input: &Path, defines: &[(String, String)]) -> Result<BuildTarget, String> {
    let mut graph = animatix_syntax::module::ModuleGraph::new();
    let (mut raw, mapped) = animatix::resource_paths::load(&mut graph, input, None, None)
        .map_err(|err| format!("cannot load {}: {err}", input.display()))?;
    let context = animatix::extension_context::ExtensionContext::new();
    let type_diagnostics = raw.typecheck_with_callables(context.callable_descriptors());
    let program = mapped.unwrap_or(raw);
    let expanded = program.expand_components().map_err(|error| {
        type_diagnostics
            .iter()
            .chain(error.diagnostics.iter())
            .map(animatix_syntax::diagnostics::format_diagnostic)
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    if type_diagnostics.iter().any(|diagnostic| diagnostic.is_error()) {
        return Err("the program contains build errors".into());
    }
    let context = std::sync::Arc::new(context);
    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &program.namespaces,
        Some(input),
        animatix::timeline::BuildOptions::default()
            .with_asset_cache(animatix_render::video_assets::native_asset_cache())
            .with_context(context)
            .with_defines(defines)
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    for diagnostic in &report.diagnostics {
        let formatted = animatix_syntax::diagnostics::format_diagnostic(diagnostic);
        if diagnostic.is_error() {
            error!("{formatted}");
        } else {
            warn!("{formatted}");
        }
    }
    if report.diagnostics.iter().any(|diagnostic| diagnostic.is_error()) {
        return Err("the program contains build errors".into());
    }
    Ok(report.output)
}

fn resolve_sample_times(
    target: &BuildTarget,
    times: Option<Vec<f64>>,
    max_frames: usize,
) -> Vec<f64> {
    let mut resolved = match times {
        Some(times) => times,
        None => keyframe_sample_times(target, max_frames),
    };
    if resolved.is_empty() {
        resolved.push(0.0);
    }
    resolved.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    resolved.dedup_by(|a, b| (*a - *b).abs() < 0.0001);
    resolved
}

fn target_duration_s(target: &BuildTarget) -> f64 {
    match target {
        BuildTarget::SingleScene(timeline) => timeline.playback_duration_seconds(),
        BuildTarget::MultiScene(composition) => composition.global_duration_s,
    }
}

fn keyframe_sample_times(target: &BuildTarget, max_frames: usize) -> Vec<f64> {
    let duration_s = target_duration_s(target);
    if duration_s <= 0.001 {
        return vec![0.0];
    }
    let mut times = all_keyframe_times(target);
    times.insert(0, 0.0);
    times.push(duration_s);
    times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    times.dedup_by(|a, b| *a == *b);
    thin_to_cap(times, max_frames.max(2))
}

fn all_keyframe_times(target: &BuildTarget) -> Vec<f64> {
    let mut times = match target {
        BuildTarget::SingleScene(timeline) => timeline.keyframe_times_s(),
        BuildTarget::MultiScene(composition) => {
            let mut times = Vec::new();
            for (name, scene) in &composition.scenes {
                let start_s = composition.scene_start_times.get(name).copied().unwrap_or(0.0);
                times.push(start_s);
                for t in scene.timeline.keyframe_times_s() {
                    times.push(animatix::time::add_seconds(start_s, t));
                }
            }
            times
        },
    };
    times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    times.dedup_by(|a, b| *a == *b);
    times
}

/// Keep the first/last sample and thin the interior evenly.
fn thin_to_cap(times: Vec<f64>, cap: usize) -> Vec<f64> {
    if times.len() <= cap || cap < 2 {
        return times;
    }
    let last_index = times.len() - 1;
    (0..cap)
        .map(|i| times[(i * last_index).div_ceil(cap - 1).min(last_index)])
        .collect()
}

fn render_frame(
    renderer: &mut OffscreenRenderer,
    target: &BuildTarget,
    dimensions: SceneDimensions,
    time_s: f64,
) -> Result<RenderedFrame, String> {
    match target {
        BuildTarget::SingleScene(timeline) => renderer
            .render_canvas_observable(timeline, time_s, dimensions, DebugRenderOptions::default())
            .map(|(frame, _)| frame),
        BuildTarget::MultiScene(composition) => {
            if !composition.has_scenes() {
                return Err("composition has no scenes to render".into());
            }
            let (scene_name, local_time_s, blend) = composition.evaluate(time_s);
            if let Some(blend) = blend {
                let from = composition
                    .scenes
                    .get(&blend.from_scene)
                    .ok_or_else(|| format!("scene '{}' not found", blend.from_scene))?;
                let to = composition
                    .scenes
                    .get(&blend.to_scene)
                    .ok_or_else(|| format!("scene '{}' not found", blend.to_scene))?;
                renderer.render_canvas_transition(
                    &from.timeline,
                    blend.from_local,
                    &to.timeline,
                    blend.to_local,
                    blend.progress as f32,
                    blend.id.clone(),
                    blend.easing,
                    dimensions,
                    DebugRenderOptions::default(),
                )
            } else {
                let scene = composition
                    .scenes
                    .get(&scene_name)
                    .ok_or_else(|| format!("scene '{scene_name}' not found"))?;
                renderer
                    .render_canvas_observable(
                        &scene.timeline,
                        local_time_s,
                        dimensions,
                        DebugRenderOptions::default(),
                    )
                    .map(|(frame, _)| frame)
            }
        },
    }
}

fn parse_and_validate_manifest(
    manifest_path: &Path,
    input: &Path,
    current_sha256: &str,
    current_res: (u32, u32),
    current_times: &[f64],
) -> Result<ManifestData, String> {
    if !manifest_path.is_file() {
        return Err(format!(
            "baseline manifest not found at {} — run with --update to generate baseline snapshots",
            manifest_path.display()
        ));
    }
    let content = std::fs::read_to_string(manifest_path)
        .map_err(|e| format!("cannot read manifest {}: {e}", manifest_path.display()))?;
    let json: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| format!("corrupt manifest JSON in {}: {e}", manifest_path.display()))?;

    let source_sha = json
        .get("source_sha256")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "manifest missing 'source_sha256'".to_string())?;
    if source_sha != current_sha256 {
        return Err(format!(
            "source changed for {} (baseline sha256: {source_sha}, current: {current_sha256}) — run with --update after reviewing the diff",
            input.display()
        ));
    }

    let res_arr = json
        .get("resolution")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "manifest missing 'resolution'".to_string())?;
    if res_arr.len() != 2 {
        return Err("invalid 'resolution' in manifest".to_string());
    }
    let m_w = res_arr[0].as_u64().unwrap_or(0) as u32;
    let m_h = res_arr[1].as_u64().unwrap_or(0) as u32;
    if (m_w, m_h) != current_res {
        return Err(format!(
            "resolution mismatch for {}: baseline was {m_w}x{m_h}, current is {}x{} — run with --update to record new resolution",
            input.display(),
            current_res.0,
            current_res.1,
        ));
    }

    let times_arr = json
        .get("times")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "manifest missing 'times'".to_string())?;
    let m_times: Vec<f64> = times_arr.iter().filter_map(|v| v.as_f64()).collect();
    if m_times.len() != current_times.len()
        || !m_times.iter().zip(current_times).all(|(a, b)| (a - b).abs() < 0.001)
    {
        return Err(format!(
            "sample times mismatch for {}: baseline had {m_times:?}, current has {current_times:?} — run with --update to record new sample times",
            input.display()
        ));
    }

    let frames_arr = json
        .get("frames")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "manifest missing 'frames'".to_string())?;
    let mut frames = Vec::with_capacity(frames_arr.len());
    for item in frames_arr {
        let idx =
            item.get("index")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "manifest frame missing 'index'".to_string())? as usize;
        let t = item
            .get("time_s")
            .and_then(|v| v.as_f64())
            .ok_or_else(|| "manifest frame missing 'time_s'".to_string())?;
        let p = item
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "manifest frame missing 'path'".to_string())?;
        frames.push((idx, t, p.to_string()));
    }

    let regions: Vec<RegionSpec> = match json.get("regions") {
        Some(value) => baseline_regions::regions_from_json_value(value)
            .map_err(|e| format!("invalid 'regions' in manifest: {e}"))?,
        None => Vec::new(),
    };

    Ok(ManifestData { frames, regions })
}

fn pixel_channel_differs(a: [u8; 4], b: [u8; 4], tol: u8) -> bool {
    a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > tol)
}

/// A borrowed RGBA8 frame in row-major order (4 bytes per pixel).
struct FrameView<'a> {
    width: u32,
    rgba: &'a [u8],
}

impl<'a> FrameView<'a> {
    fn new(width: u32, height: u32, rgba: &'a [u8]) -> Option<Self> {
        (rgba.len() >= width as usize * height as usize * 4).then_some(Self { width, rgba })
    }

    fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y as usize * self.width as usize) + x as usize) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

#[allow(clippy::too_many_arguments)]
fn update_baseline(
    renderer: &mut OffscreenRenderer,
    target: &BuildTarget,
    dimensions: SceneDimensions,
    sample_times: &[f64],
    snapshots_dir: &Path,
    stem: &str,
    source_sha256: &str,
    threshold: f64,
    regions: &[RegionSpec],
) -> Result<BaselineOutcome, String> {
    std::fs::create_dir_all(snapshots_dir).map_err(|e| {
        format!("failed to create baseline directory {}: {e}", snapshots_dir.display())
    })?;

    let mut frames_meta = Vec::with_capacity(sample_times.len());
    let mut json_frames = Vec::with_capacity(sample_times.len());

    for (index, &time_s) in sample_times.iter().enumerate() {
        let frame = render_frame(renderer, target, dimensions, time_s)
            .map_err(|e| format!("failed to render frame at {time_s:.3}s: {e}"))?;

        let filename = format!("frame_{index:04}_{time_s:.3}s.png");
        let png_path = snapshots_dir.join(&filename);
        let rel_path = format!("snapshots/{stem}/{filename}");

        let img =
            image::RgbaImage::from_raw(dimensions.width, dimensions.height, frame.rgba.to_vec())
                .ok_or_else(|| format!("invalid frame buffer size for {filename}"))?;
        img.save(&png_path)
            .map_err(|e| format!("failed to save snapshot {}: {e}", png_path.display()))?;

        let diff_filename = format!("frame_{index:04}_{time_s:.3}s.diff.png");
        let _ = std::fs::remove_file(snapshots_dir.join(diff_filename));

        frames_meta.push(serde_json::json!({
            "index": index,
            "time_s": time_s,
            "path": rel_path,
        }));
        json_frames.push(serde_json::json!({
            "time_s": time_s,
            "changed_fraction": 0.0,
            "baseline": rel_path,
        }));
    }

    let mut manifest_val = serde_json::json!({
        "source_sha256": source_sha256,
        "times": sample_times,
        "resolution": [dimensions.width, dimensions.height],
        "threshold": threshold,
        "frames": frames_meta,
    });
    if !regions.is_empty() {
        manifest_val["regions"] = baseline_regions::regions_to_json_value(regions);
    }
    let manifest_str = serde_json::to_string_pretty(&manifest_val)
        .map_err(|e| format!("failed to serialize manifest: {e}"))?;
    std::fs::write(snapshots_dir.join("manifest.json"), manifest_str)
        .map_err(|e| format!("failed to write manifest: {e}"))?;

    let json_value = serde_json::json!({
        "kind": "baseline",
        "verdict": "updated",
        "schema_version": 3,
        "frames": json_frames,
        "summary": {
            "total_frames": sample_times.len(),
            "differing_frames": 0,
            "threshold": threshold,
        }
    });
    Ok(BaselineOutcome {
        exit_code: 0,
        json_value,
        text_summary: format!(
            "Baseline updated for {} ({} frames, resolution {}x{}, threshold: {threshold})",
            snapshots_dir.display(),
            sample_times.len(),
            dimensions.width,
            dimensions.height,
        ),
    })
}

#[allow(clippy::too_many_arguments)]
fn compare_baseline(
    renderer: &mut OffscreenRenderer,
    target: &BuildTarget,
    dimensions: SceneDimensions,
    sample_times: &[f64],
    snapshots_dir: &Path,
    stem: &str,
    manifest: &ManifestData,
    threshold: f64,
    regions: &[RegionSpec],
    input_display: &str,
) -> Result<BaselineOutcome, String> {
    let mut comparisons = Vec::with_capacity(sample_times.len());
    let mut differing_count = 0usize;
    let tol_u8 = (DEFAULT_TOLERANCE.clamp(0.0, 1.0) * 255.0).round() as u8;

    for (index, &time_s) in sample_times.iter().enumerate() {
        let frame = render_frame(renderer, target, dimensions, time_s)
            .map_err(|e| format!("failed to render frame at {time_s:.3}s: {e}"))?;

        let manifest_frame = manifest
            .frames
            .iter()
            .find(|(i, _, _)| *i == index)
            .ok_or_else(|| format!("frame {index} not found in manifest"))?;
        let base_rel_path = &manifest_frame.2;
        let base_full_path = {
            let p = Path::new(base_rel_path);
            if p.is_file() {
                p.to_path_buf()
            } else {
                snapshots_dir.join(p.file_name().unwrap_or(p.as_os_str()))
            }
        };
        if !base_full_path.is_file() {
            return Err(format!(
                "baseline snapshot not found at {} — run with --update to regenerate",
                base_full_path.display()
            ));
        }

        let base_img = image::open(&base_full_path)
            .map_err(|e| format!("cannot open baseline image {}: {e}", base_full_path.display()))?
            .to_rgba8();
        if base_img.width() != dimensions.width || base_img.height() != dimensions.height {
            return Err(format!(
                "baseline image {} dimensions {}x{} do not match scene {}x{}",
                base_full_path.display(),
                base_img.width(),
                base_img.height(),
                dimensions.width,
                dimensions.height
            ));
        }

        let cur_view = FrameView::new(dimensions.width, dimensions.height, &frame.rgba)
            .ok_or_else(|| "invalid current frame buffer".to_string())?;
        let base_view = FrameView::new(dimensions.width, dimensions.height, base_img.as_raw())
            .ok_or_else(|| "invalid baseline frame buffer".to_string())?;
        let partitioned = baseline_regions::compare_partitioned(
            dimensions.width,
            dimensions.height,
            &frame.rgba,
            base_img.as_raw(),
            DEFAULT_TOLERANCE,
            threshold,
            regions,
        );
        let changed_fraction = partitioned.whole_changed_fraction;
        let has_diff = partitioned.has_diff;

        let diff_filename = format!("frame_{index:04}_{time_s:.3}s.diff.png");
        let diff_path = snapshots_dir.join(&diff_filename);
        let diff_rel_path = format!("snapshots/{stem}/{diff_filename}");
        if has_diff {
            differing_count += 1;
            let mut diff_img = image::RgbaImage::new(dimensions.width, dimensions.height);
            for y in 0..dimensions.height {
                for x in 0..dimensions.width {
                    let cur_p = cur_view.pixel(x, y);
                    let base_p = base_view.pixel(x, y);
                    let alpha = if pixel_channel_differs(cur_p, base_p, tol_u8) {
                        [255, 0, 0, 255]
                    } else {
                        cur_p
                    };
                    diff_img.put_pixel(x, y, image::Rgba(alpha));
                }
            }
            diff_img
                .save(&diff_path)
                .map_err(|e| format!("failed to save diff image {}: {e}", diff_path.display()))?;
            comparisons.push(FrameComparison {
                time_s,
                changed_fraction,
                unscoped_changed_fraction: (!regions.is_empty())
                    .then_some(partitioned.unscoped_changed_fraction),
                regions: partitioned.region_results,
                baseline_path: base_rel_path.clone(),
                diff_image_path: Some(diff_rel_path),
            });
        } else {
            let _ = std::fs::remove_file(&diff_path);
            comparisons.push(FrameComparison {
                time_s,
                changed_fraction,
                unscoped_changed_fraction: (!regions.is_empty())
                    .then_some(partitioned.unscoped_changed_fraction),
                regions: partitioned.region_results,
                baseline_path: base_rel_path.clone(),
                diff_image_path: None,
            });
        }
    }

    let total = sample_times.len();
    let passed = differing_count == 0;
    let mut json_frames = Vec::with_capacity(total);
    for comparison in &comparisons {
        let mut obj = serde_json::json!({
            "time_s": comparison.time_s,
            "changed_fraction": comparison.changed_fraction,
            "baseline": comparison.baseline_path,
        });
        if let Some(unscoped) = comparison.unscoped_changed_fraction {
            obj["unscoped_changed_fraction"] = serde_json::json!(unscoped);
        }
        if !comparison.regions.is_empty() {
            obj["regions"] = serde_json::Value::Array(
                comparison.regions.iter().map(RegionDiffResult::to_json_value).collect(),
            );
        }
        if let Some(diff) = &comparison.diff_image_path {
            obj["diff_image"] = serde_json::Value::String(diff.clone());
        }
        json_frames.push(obj);
    }
    let json_value = serde_json::json!({
        "kind": "baseline",
        "verdict": if passed { "passed" } else { "failed" },
        "schema_version": 3,
        "frames": json_frames,
        "summary": {
            "total_frames": total,
            "differing_frames": differing_count,
            "threshold": threshold,
        }
    });
    let text_summary = if passed {
        format!(
            "Baseline check PASSED for {input_display} ({total} frames checked, 0 differing, threshold: {threshold})"
        )
    } else {
        let mut text = format!("Baseline check FAILED for {input_display}:\n");
        for comparison in &comparisons {
            if let Some(diff_img) = &comparison.diff_image_path {
                text.push_str(&format!(
                    "  time {:.3}s: changed fraction {:.4} > threshold {:.4} (diff: {diff_img})\n",
                    comparison.time_s, comparison.changed_fraction, threshold
                ));
            }
        }
        text.push_str(&format!(
            "{total} frame(s) checked: {differing_count} differing (threshold: {threshold})\nRun `cargo xtask baseline {input_display} --update` after reviewing the diff to accept these changes."
        ));
        text
    };
    Ok(BaselineOutcome {
        exit_code: if passed { 0 } else { 1 },
        json_value,
        text_summary,
    })
}

fn execute_baseline(args: BaselineArgs) -> Result<BaselineOutcome, String> {
    let BaselineArgs {
        input,
        update,
        times,
        max_frames,
        threshold,
        width,
        height,
        format: _,
        set,
        region,
        regions_file,
    } = args;
    if !input.is_file() {
        return Err(format!("source file does not exist: {}", input.display()));
    }
    let source_bytes = std::fs::read(&input)
        .map_err(|e| format!("cannot read source file {}: {e}", input.display()))?;
    let source_sha256 = sha256_hex(&source_bytes);

    let target = load_target(&input, &set)?;
    let canvas = target.canvas_dimensions();
    let (scene_width, scene_height) = animatix_render::encode::output_dimensions(
        canvas,
        width,
        height,
        (canvas.width, canvas.height),
    );
    let dimensions = SceneDimensions {
        width: scene_width,
        height: scene_height,
    };
    let sample_times = resolve_sample_times(&target, times, max_frames);
    let mut renderer =
        OffscreenRenderer::new().map_err(|e| format!("no rendering adapter available: {e}"))?;

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let input_rel = input.strip_prefix(&cwd).unwrap_or(&input);
    let mut key_path = input_rel.to_path_buf();
    key_path.set_extension("");
    let snapshot_key = key_path.to_string_lossy().replace('\\', "/");
    let snapshots_dir = PathBuf::from("snapshots").join(&snapshot_key);
    let manifest_path = snapshots_dir.join("manifest.json");

    if update {
        let regions = baseline_regions::resolve_regions(
            &input,
            &snapshots_dir,
            &region,
            regions_file.as_deref(),
            &[],
        )?;
        update_baseline(
            &mut renderer,
            &target,
            dimensions,
            &sample_times,
            &snapshots_dir,
            &snapshot_key,
            &source_sha256,
            threshold,
            &regions,
        )
    } else {
        let manifest = parse_and_validate_manifest(
            &manifest_path,
            &input,
            &source_sha256,
            (scene_width, scene_height),
            &sample_times,
        )?;
        let regions = baseline_regions::resolve_regions(
            &input,
            &snapshots_dir,
            &region,
            regions_file.as_deref(),
            &manifest.regions,
        )?;
        compare_baseline(
            &mut renderer,
            &target,
            dimensions,
            &sample_times,
            &snapshots_dir,
            &snapshot_key,
            &manifest,
            threshold,
            &regions,
            &input.display().to_string(),
        )
    }
}

/// Run one baseline command and own its exit code.
pub fn run(args: BaselineArgs) {
    let format = args.format;
    match execute_baseline(args) {
        Ok(outcome) => {
            match format {
                OutputFormat::Json => println!("{}", outcome.json_value),
                OutputFormat::Text => println!("{}", outcome.text_summary),
            }
            std::process::exit(outcome.exit_code);
        },
        Err(error) => {
            if format == OutputFormat::Json {
                println!(
                    "{}",
                    serde_json::json!({
                        "kind": "baseline",
                        "verdict": "error",
                        "error": error,
                    })
                );
            }
            error!("{error}");
            std::process::exit(2);
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn pixel_channel_differs_respects_the_tolerance() {
        assert!(!pixel_channel_differs([100, 150, 200, 255], [102, 149, 201, 255], 5));
        assert!(pixel_channel_differs([100, 150, 200, 255], [110, 150, 200, 255], 5));
    }

    #[test]
    fn thin_to_cap_keeps_endpoints_and_the_limit() {
        let times = (0..10).map(f64::from).collect();
        let thinned = thin_to_cap(times, 4);
        assert!(thinned.len() <= 4);
        assert_eq!(thinned.first(), Some(&0.0));
        assert_eq!(thinned.last(), Some(&9.0));
    }

    #[test]
    fn manifest_validation_rejects_changed_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let manifest_path = dir.path().join("manifest.json");
        std::fs::write(
            &manifest_path,
            serde_json::json!({
                "source_sha256": "abcdef123456",
                "resolution": [1280, 720],
                "times": [0.0, 1.0],
                "frames": [
                    {"index": 0, "time_s": 0.0, "path": "frame_0000_0.000s.png"},
                    {"index": 1, "time_s": 1.0, "path": "frame_0001_1.000s.png"}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let input = Path::new("dummy.amx");
        assert_eq!(
            parse_and_validate_manifest(
                &manifest_path,
                input,
                "abcdef123456",
                (1280, 720),
                &[0.0, 1.0]
            )
            .unwrap()
            .frames
            .len(),
            2
        );
        assert!(
            parse_and_validate_manifest(&manifest_path, input, "other", (1280, 720), &[0.0, 1.0])
                .unwrap_err()
                .contains("source changed")
        );
        assert!(
            parse_and_validate_manifest(
                &manifest_path,
                input,
                "abcdef123456",
                (1920, 1080),
                &[0.0, 1.0]
            )
            .unwrap_err()
            .contains("resolution mismatch")
        );
        assert!(
            parse_and_validate_manifest(
                &manifest_path,
                input,
                "abcdef123456",
                (1280, 720),
                &[0.0, 0.5, 1.0]
            )
            .unwrap_err()
            .contains("sample times mismatch")
        );
    }
}
