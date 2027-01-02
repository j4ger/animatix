use std::path::{Path, PathBuf};
use std::sync::Arc;

use animatix::composition::BuildTarget;
use animatix::extension_context::ExtensionContext;
use animatix::timeline::{BuildOptions, DebugRenderOptions, SceneDimensions};
use animatix_render::frame_gpu::FrameGpuCounters;
use animatix_render::noop_bench::NoopHarness;
use animatix_syntax::diagnostics::format_diagnostic;
use animatix_syntax::module::ModuleGraph;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct GpuBudgetPolicy {
    version: u32,
    scenes: Vec<SceneBudgetEntry>,
}

#[derive(Debug, Deserialize)]
struct SceneBudgetEntry {
    id: String,
    path: String,
    warmup_times_s: Vec<f64>,
    measure_times_s: Vec<f64>,
    budget: CounterBudget,
}

#[derive(Clone, Copy, Debug, Deserialize)]
struct CounterBudget {
    queue_submits: u32,
    vello_passes: u32,
    vello_mpx: f64,
    effect_passes: u32,
    effect_mpx: f64,
    spatial_passes: u32,
    spatial_mpx: f64,
    face_cache_misses: u32,
    upload_bytes: u64,
    transient_gpu_objects: u32,
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root two levels above animatix-cli")
        .to_path_buf()
}

fn load_scene_target(path: &Path) -> Result<BuildTarget, String> {
    let mut graph = ModuleGraph::new();
    let (mut raw, mapped) = animatix::resource_paths::load(&mut graph, path, None, None)
        .map_err(|err| format!("load error: {err}"))?;
    let context = ExtensionContext::new();
    let type_diagnostics = raw.typecheck_with_callables(context.callable_descriptors());
    let program = mapped.unwrap_or(raw);
    let expanded = program.expand_components().map_err(|error| {
        type_diagnostics
            .iter()
            .chain(error.diagnostics.iter())
            .map(format_diagnostic)
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    if type_diagnostics.iter().any(|d| d.is_error()) {
        return Err(format!("typecheck errors in {}", path.display()));
    }
    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &program.namespaces,
        Some(path),
        BuildOptions::default()
            .with_asset_cache(animatix_render::video_assets::native_asset_cache())
            .with_context(Arc::new(context))
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    if report.diagnostics.iter().any(|d| d.is_error()) {
        let errs: Vec<String> = report
            .diagnostics
            .iter()
            .filter(|d| d.is_error())
            .map(format_diagnostic)
            .collect();
        return Err(format!("build errors:\n{}", errs.join("\n")));
    }
    Ok(report.output)
}

fn dry_run_target(
    harness: &mut NoopHarness,
    target: &BuildTarget,
    dims: SceneDimensions,
    time_s: f64,
) -> Result<FrameGpuCounters, String> {
    match target {
        BuildTarget::SingleScene(timeline) => harness.dry_run_timeline(timeline, time_s),
        BuildTarget::MultiScene(composition) => {
            if !composition.has_scenes() {
                return Err("composition has no scenes".into());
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
                let _ = harness.renderer_mut().render_canvas_transition(
                    &from.timeline,
                    blend.from_local,
                    &to.timeline,
                    blend.to_local,
                    blend.progress as f32,
                    blend.id.clone(),
                    blend.easing,
                    dims,
                    DebugRenderOptions::default(),
                )?;
                Ok(harness.last_counters())
            } else {
                let scene = composition
                    .scenes
                    .get(&scene_name)
                    .ok_or_else(|| format!("scene '{scene_name}' not found"))?;
                harness.dry_run_timeline(&scene.timeline, local_time_s)
            }
        },
    }
}

fn measure_worst_counters(
    root: &Path,
    entry: &SceneBudgetEntry,
) -> Result<FrameGpuCounters, String> {
    let target = load_scene_target(&root.join(&entry.path))?;
    let dims = target.canvas_dimensions();
    let mut harness = NoopHarness::new(dims.width, dims.height)?;

    for &t in &entry.warmup_times_s {
        let _ = dry_run_target(&mut harness, &target, dims, t)?;
    }

    let mut worst = FrameGpuCounters::default();
    for &t in &entry.measure_times_s {
        let c = dry_run_target(&mut harness, &target, dims, t)?;
        worst.queue_submits = worst.queue_submits.max(c.queue_submits);
        worst.vello_passes = worst.vello_passes.max(c.vello_passes);
        worst.vello_pixels = worst.vello_pixels.max(c.vello_pixels);
        worst.effect_passes = worst.effect_passes.max(c.effect_passes);
        worst.effect_pixels = worst.effect_pixels.max(c.effect_pixels);
        worst.spatial_passes = worst.spatial_passes.max(c.spatial_passes);
        worst.spatial_pixels = worst.spatial_pixels.max(c.spatial_pixels);
        worst.face_cache_misses = worst.face_cache_misses.max(c.face_cache_misses);
        worst.upload_bytes = worst.upload_bytes.max(c.upload_bytes);
        worst.transient_gpu_objects = worst.transient_gpu_objects.max(c.transient_gpu_objects);
    }
    Ok(worst)
}

fn check_u64(diffs: &mut Vec<String>, name: &str, limit: u64, actual: u64) {
    if actual > limit {
        diffs.push(format!("{name}: actual {actual} > budget {limit} (+{})", actual - limit));
    }
}

fn check_f64(diffs: &mut Vec<String>, name: &str, limit: f64, actual: f64) {
    if actual > limit + 1e-6 {
        diffs.push(format!(
            "{name}: actual {actual:.4} > budget {limit:.4} (+{:.4})",
            actual - limit
        ));
    }
}

fn diff_budget(limit: &CounterBudget, actual: &FrameGpuCounters) -> Vec<String> {
    let mut diffs = Vec::new();
    check_u64(
        &mut diffs,
        "queue_submits",
        u64::from(limit.queue_submits),
        u64::from(actual.queue_submits),
    );
    check_u64(
        &mut diffs,
        "vello_passes",
        u64::from(limit.vello_passes),
        u64::from(actual.vello_passes),
    );
    check_f64(&mut diffs, "vello_mpx", limit.vello_mpx, actual.vello_mpx());
    check_u64(
        &mut diffs,
        "effect_passes",
        u64::from(limit.effect_passes),
        u64::from(actual.effect_passes),
    );
    check_f64(&mut diffs, "effect_mpx", limit.effect_mpx, actual.effect_mpx());
    check_u64(
        &mut diffs,
        "spatial_passes",
        u64::from(limit.spatial_passes),
        u64::from(actual.spatial_passes),
    );
    check_f64(&mut diffs, "spatial_mpx", limit.spatial_mpx, actual.spatial_mpx());
    check_u64(
        &mut diffs,
        "face_cache_misses",
        u64::from(limit.face_cache_misses),
        u64::from(actual.face_cache_misses),
    );
    check_u64(&mut diffs, "upload_bytes", limit.upload_bytes, actual.upload_bytes);
    check_u64(
        &mut diffs,
        "transient_gpu_objects",
        u64::from(limit.transient_gpu_objects),
        u64::from(actual.transient_gpu_objects),
    );
    diffs
}

#[test]
fn deterministic_gpu_budget_gate() {
    let root = workspace_root();
    let policy_path = root.join("tools/quality/gpu-budget.json");
    let raw = std::fs::read_to_string(&policy_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", policy_path.display()));
    let policy: GpuBudgetPolicy = serde_json::from_str(&raw)
        .unwrap_or_else(|err| panic!("failed to parse {}: {err}", policy_path.display()));
    assert_eq!(policy.version, 1, "unexpected gpu-budget.json schema version");
    assert!(!policy.scenes.is_empty(), "gpu-budget.json must list at least one scene");

    let mut failures = Vec::new();
    for entry in &policy.scenes {
        assert!(
            !entry.measure_times_s.is_empty(),
            "scene '{}' must specify at least one measure_times_s timestamp",
            entry.id
        );
        match measure_worst_counters(&root, entry) {
            Ok(actual) => {
                let diffs = diff_budget(&entry.budget, &actual);
                if !diffs.is_empty() {
                    failures.push(format!(
                        "  {} ({}):\n    {}",
                        entry.id,
                        entry.path,
                        diffs.join("\n    ")
                    ));
                }
            },
            Err(err) => {
                failures.push(format!("  {} ({}): {err}", entry.id, entry.path));
            },
        }
    }

    assert!(
        failures.is_empty(),
        "GPU budget gate failed for {} scene(s):\n{}\n\nRefresh intentional baseline changes with: cargo xtask gpu-budget --update",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn gpu_budget_noop_harness_is_bit_identical_across_runs() {
    let root = workspace_root();
    let policy_path = root.join("tools/quality/gpu-budget.json");
    let raw = std::fs::read_to_string(&policy_path).expect("read gpu-budget.json");
    let policy: GpuBudgetPolicy = serde_json::from_str(&raw).expect("parse gpu-budget.json");
    let sample = policy
        .scenes
        .iter()
        .find(|s| s.id == "effect_backdrop_blur")
        .unwrap_or(&policy.scenes[0]);

    let run_a = measure_worst_counters(&root, sample).expect("run A");
    let run_b = measure_worst_counters(&root, sample).expect("run B");
    assert_eq!(run_a, run_b, "NoopHarness counters must be bit-identical across runs");
}
