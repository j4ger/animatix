//! Deterministic `FrameGpuCounters` budget verifier and baseline updater.
//!
//! Runs `animatix_render::noop_bench::NoopHarness` (backed by `wgpu::Backends::NOOP`)
//! over the curated scenes in `tools/quality/gpu-budget.json` and either verifies
//! that no counter exceeds its budget or updates the recorded baselines in place.

use std::path::{Path, PathBuf};
use std::process;
use std::sync::Arc;

use animatix::composition::BuildTarget;
use animatix::extension_context::ExtensionContext;
use animatix::timeline::{BuildOptions, DebugRenderOptions, SceneDimensions};
use animatix_render::frame_gpu::{FrameGpuCounters, HardwareProfile};
use animatix_render::noop_bench::NoopHarness;
use animatix_syntax::diagnostics::format_diagnostic;
use animatix_syntax::module::ModuleGraph;
use clap::Args;
use serde_json::{Map, Value, json};

const DEFAULT_POLICY_PATH: &str = "tools/quality/gpu-budget.json";

#[derive(Args, Debug)]
pub struct GpuBudgetArgs {
    /// Path to the GPU budget JSON manifest.
    #[arg(long, default_value = DEFAULT_POLICY_PATH)]
    policy: PathBuf,
    /// Overwrite each scene's budget with the measured steady-state maximums.
    #[arg(long)]
    update: bool,
    /// Only run scenes whose id or path contains this substring.
    #[arg(long)]
    filter: Option<String>,
}

#[derive(Clone, Copy, Debug, Default)]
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

#[derive(Debug)]
struct SceneEntry {
    id: String,
    category: String,
    path: String,
    warmup_times_s: Vec<f64>,
    measure_times_s: Vec<f64>,
    budget: CounterBudget,
}

pub fn run(args: GpuBudgetArgs) {
    if let Err(err) = execute(args) {
        eprintln!("error: {err}");
        process::exit(1);
    }
}

fn execute(args: GpuBudgetArgs) -> Result<(), String> {
    let root = workspace_root();
    let policy_path = if args.policy.is_absolute() {
        args.policy
    } else {
        root.join(args.policy)
    };
    let raw = std::fs::read_to_string(&policy_path)
        .map_err(|err| format!("failed to read {}: {err}", policy_path.display()))?;
    let mut doc: Value = serde_json::from_str(&raw)
        .map_err(|err| format!("failed to parse {}: {err}", policy_path.display()))?;
    let entries = parse_entries(&doc)?;

    println!(
        "{:<26} {:<11} {:>4} {:>5} {:>7} {:>5} {:>7} {:>4} {:>5} {:>8} {:>5} {:>7}",
        "SCENE",
        "CATEGORY",
        "SUB",
        "VPAS",
        "VMPX",
        "EPAS",
        "EMPX",
        "SPAS",
        "FCM",
        "UPLOAD",
        "TRAN",
        "iGPUms"
    );

    let mut failures = Vec::new();
    let mut measured_by_id = Vec::new();

    for entry in &entries {
        if let Some(ref filter) = args.filter
            && !entry.id.contains(filter)
            && !entry.path.contains(filter)
        {
            continue;
        }
        let (measured, worst_counters) = measure_scene(&root, entry)?;
        let igpu_ms = HardwareProfile::LaptopIgpu.estimated_gpu_ms(&worst_counters);
        println!(
            "{:<26} {:<11} {:>4} {:>5} {:>7.4} {:>5} {:>7.4} {:>4} {:>5} {:>8} {:>5} {:>7.2}",
            entry.id,
            entry.category,
            measured.queue_submits,
            measured.vello_passes,
            measured.vello_mpx,
            measured.effect_passes,
            measured.effect_mpx,
            measured.spatial_passes,
            measured.face_cache_misses,
            measured.upload_bytes,
            measured.transient_gpu_objects,
            igpu_ms,
        );
        if args.update {
            measured_by_id.push((entry.id.clone(), measured));
        } else {
            let diffs = diff_budget(&entry.budget, &measured);
            if !diffs.is_empty() {
                failures.push(format!(
                    "  {} ({}):\n    {}",
                    entry.id,
                    entry.path,
                    diffs.join("\n    ")
                ));
            }
        }
    }

    if args.update {
        apply_updates(&mut doc, &measured_by_id)?;
        let mut serialized = serde_json::to_string_pretty(&doc)
            .map_err(|err| format!("failed to serialize updated policy: {err}"))?;
        serialized.push('\n');
        std::fs::write(&policy_path, serialized)
            .map_err(|err| format!("failed to write {}: {err}", policy_path.display()))?;
        println!(
            "\nUpdated {} scene budget(s) in {}.",
            measured_by_id.len(),
            policy_path.display()
        );
        return Ok(());
    }

    if !failures.is_empty() {
        return Err(format!(
            "GPU budget gate failed for {} scene(s):\n{}\n\nIf the increase is intentional, refresh baselines with:\n  cargo xtask gpu-budget --update",
            failures.len(),
            failures.join("\n")
        ));
    }

    println!("\nGPU budget gate passed.");
    Ok(())
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("xtask lives under tools/xtask")
        .to_path_buf()
}

fn parse_entries(doc: &Value) -> Result<Vec<SceneEntry>, String> {
    let scenes = doc
        .get("scenes")
        .and_then(Value::as_array)
        .ok_or_else(|| "gpu-budget.json missing `scenes` array".to_string())?;
    let mut out = Vec::with_capacity(scenes.len());
    for (idx, item) in scenes.iter().enumerate() {
        let obj = item.as_object().ok_or_else(|| format!("scenes[{idx}] must be an object"))?;
        let id = req_str(obj, "id", idx)?;
        let category = req_str(obj, "category", idx)?;
        let path = req_str(obj, "path", idx)?;
        let warmup_times_s = req_f64_vec(obj, "warmup_times_s", idx)?;
        let measure_times_s = req_f64_vec(obj, "measure_times_s", idx)?;
        if measure_times_s.is_empty() {
            return Err(format!("scene '{id}' must specify at least one measure_times_s entry"));
        }
        let budget_obj = obj
            .get("budget")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("scene '{id}' missing `budget` object"))?;
        let budget = parse_budget(budget_obj, &id)?;
        out.push(SceneEntry {
            id,
            category,
            path,
            warmup_times_s,
            measure_times_s,
            budget,
        });
    }
    Ok(out)
}

fn parse_budget(obj: &Map<String, Value>, id: &str) -> Result<CounterBudget, String> {
    Ok(CounterBudget {
        queue_submits: req_u64(obj, "queue_submits", id)? as u32,
        vello_passes: req_u64(obj, "vello_passes", id)? as u32,
        vello_mpx: req_f64(obj, "vello_mpx", id)?,
        effect_passes: req_u64(obj, "effect_passes", id)? as u32,
        effect_mpx: req_f64(obj, "effect_mpx", id)?,
        spatial_passes: req_u64(obj, "spatial_passes", id)? as u32,
        spatial_mpx: req_f64(obj, "spatial_mpx", id)?,
        face_cache_misses: req_u64(obj, "face_cache_misses", id)? as u32,
        upload_bytes: req_u64(obj, "upload_bytes", id)?,
        transient_gpu_objects: req_u64(obj, "transient_gpu_objects", id)? as u32,
    })
}

fn req_str(obj: &Map<String, Value>, key: &str, idx: usize) -> Result<String, String> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("scenes[{idx}] missing string `{key}`"))
}

fn req_f64_vec(obj: &Map<String, Value>, key: &str, idx: usize) -> Result<Vec<f64>, String> {
    let arr = obj
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("scenes[{idx}] missing array `{key}`"))?;
    arr.iter()
        .map(|v| v.as_f64().ok_or_else(|| format!("scenes[{idx}].{key} contains non-number")))
        .collect()
}

fn req_u64(obj: &Map<String, Value>, key: &str, id: &str) -> Result<u64, String> {
    obj.get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("scene '{id}' budget missing integer `{key}`"))
}

fn req_f64(obj: &Map<String, Value>, key: &str, id: &str) -> Result<f64, String> {
    obj.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("scene '{id}' budget missing number `{key}`"))
}

fn load_target(input: &Path) -> Result<BuildTarget, String> {
    let mut graph = ModuleGraph::new();
    let (mut raw, mapped) = animatix::resource_paths::load(&mut graph, input, None, None)
        .map_err(|err| format!("cannot load {}: {err}", input.display()))?;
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
        return Err(format!("typecheck errors in {}", input.display()));
    }
    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &program.namespaces,
        Some(input),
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
        return Err(format!("build errors in {}:\n{}", input.display(), errs.join("\n")));
    }
    Ok(report.output)
}

fn dry_run_target(
    harness: &mut NoopHarness,
    target: &BuildTarget,
    dimensions: SceneDimensions,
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
                    dimensions,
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

fn measure_scene(
    root: &Path,
    entry: &SceneEntry,
) -> Result<(CounterBudget, FrameGpuCounters), String> {
    let full_path = root.join(&entry.path);
    let target = load_target(&full_path)?;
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

    let budget = CounterBudget {
        queue_submits: worst.queue_submits,
        vello_passes: worst.vello_passes,
        vello_mpx: ceil_4dp(worst.vello_mpx()),
        effect_passes: worst.effect_passes,
        effect_mpx: ceil_4dp(worst.effect_mpx()),
        spatial_passes: worst.spatial_passes,
        spatial_mpx: ceil_4dp(worst.spatial_mpx()),
        face_cache_misses: worst.face_cache_misses,
        upload_bytes: worst.upload_bytes,
        transient_gpu_objects: worst.transient_gpu_objects,
    };
    Ok((budget, worst))
}

fn ceil_4dp(value: f64) -> f64 {
    (value * 10_000.0).ceil() / 10_000.0
}

fn diff_budget(limit: &CounterBudget, actual: &CounterBudget) -> Vec<String> {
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
    check_f64(&mut diffs, "vello_mpx", limit.vello_mpx, actual.vello_mpx);
    check_u64(
        &mut diffs,
        "effect_passes",
        u64::from(limit.effect_passes),
        u64::from(actual.effect_passes),
    );
    check_f64(&mut diffs, "effect_mpx", limit.effect_mpx, actual.effect_mpx);
    check_u64(
        &mut diffs,
        "spatial_passes",
        u64::from(limit.spatial_passes),
        u64::from(actual.spatial_passes),
    );
    check_f64(&mut diffs, "spatial_mpx", limit.spatial_mpx, actual.spatial_mpx);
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

fn apply_updates(doc: &mut Value, updates: &[(String, CounterBudget)]) -> Result<(), String> {
    let scenes = doc
        .get_mut("scenes")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "gpu-budget.json missing `scenes` array".to_string())?;
    for (id, budget) in updates {
        let scene = scenes
            .iter_mut()
            .find(|item| item.get("id").and_then(Value::as_str) == Some(id.as_str()))
            .ok_or_else(|| format!("scene '{id}' vanished during update"))?;
        scene["budget"] = json!({
            "queue_submits": budget.queue_submits,
            "vello_passes": budget.vello_passes,
            "vello_mpx": budget.vello_mpx,
            "effect_passes": budget.effect_passes,
            "effect_mpx": budget.effect_mpx,
            "spatial_passes": budget.spatial_passes,
            "spatial_mpx": budget.spatial_mpx,
            "face_cache_misses": budget.face_cache_misses,
            "upload_bytes": budget.upload_bytes,
            "transient_gpu_objects": budget.transient_gpu_objects,
        });
    }
    Ok(())
}
