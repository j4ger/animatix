//! Deterministic CPU build/eval budget verifier and baseline updater.
//!
//! Guards both deterministic structural invariants (`modifier_mode`,
//! `entity_count`, `draw_count`) and optional wall-clock ceilings (`--check-timing`)
//! over curated `.amx` scenes plus a synthetic 1,000-rect scaling benchmark.

use std::path::{Path, PathBuf};
use std::process;
use std::sync::Arc;
use std::time::Instant;

use animatix::composition::BuildTarget;
use animatix::extension_context::ExtensionContext;
use animatix::timeline::effects::FilterBackend;
use animatix::timeline::{BuildOptions, DebugRenderOptions, SceneDimensions, Timeline};
use animatix_render::frame_gpu::SceneRecorder;
use animatix_syntax::diagnostics::format_diagnostic;
use animatix_syntax::module::ModuleGraph;
use clap::Args;
use serde_json::{Map, Value, json};

const DEFAULT_POLICY_PATH: &str = "tools/quality/cpu-budget.json";
const SYNTHETIC_PLAIN_RECTS_1000: &str = "synthetic:plain_rects_1000";

#[derive(Args, Debug)]
pub struct CpuBudgetArgs {
    /// Path to the CPU budget JSON manifest.
    #[arg(long, default_value = DEFAULT_POLICY_PATH)]
    policy: PathBuf,
    /// Overwrite each scene's deterministic invariants and reference timings in place.
    #[arg(long)]
    update: bool,
    /// Also fail if measured wall-clock timings exceed the generous budget ceilings
    /// (intended for `--release` runs on stable runners).
    #[arg(long)]
    check_timing: bool,
    /// Only run scenes whose id or path contains this substring.
    #[arg(long)]
    filter: Option<String>,
}

#[derive(Debug)]
struct CpuBudgetSpec {
    expected_modifier_mode: String,
    max_entities: usize,
    max_draws: usize,
    max_build_ms: f64,
    max_eval_us: f64,
    max_clone_us: f64,
}

#[derive(Debug)]
struct SceneEntry {
    id: String,
    category: String,
    path: String,
    warmup_times_s: Vec<f64>,
    measure_times_s: Vec<f64>,
    budget: CpuBudgetSpec,
}

#[derive(Debug)]
struct MeasuredCpu {
    modifier_mode: &'static str,
    entity_count: usize,
    draw_count: usize,
    build_ms: f64,
    eval_us_median: f64,
    eval_us_p95: f64,
    clone_us_median: f64,
}

pub fn run(args: CpuBudgetArgs) {
    if let Err(err) = execute(args) {
        eprintln!("error: {err}");
        process::exit(1);
    }
}

fn execute(args: CpuBudgetArgs) -> Result<(), String> {
    if cfg!(debug_assertions) {
        if args.check_timing {
            return Err(
                "`--check-timing` requires a `--release` build (run `cargo run --release -p xtask -- cpu-budget --check-timing`)"
                    .to_string(),
            );
        }
        if args.update {
            return Err(
                "`--update` requires a `--release` build so reference timing ceilings are not overwritten with debug timings"
                    .to_string(),
            );
        }
    }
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

    // Warm the process-wide system font database and content digest once before
    // timing scenes so the first scene's `BUILDms` reflects scene compilation
    // rather than host-dependent one-time system-font discovery.
    let font_init_start = Instant::now();
    let _ = animatix::renderer::text::FontContext::new();
    let font_init_ms = font_init_start.elapsed().as_secs_f64() * 1000.0;
    println!("font_context_init_ms: {font_init_ms:.2}");

    println!(
        "{:<24} {:<10} {:<12} {:>6} {:>6} {:>9} {:>9} {:>9} {:>8}",
        "SCENE",
        "CATEGORY",
        "MODIFIER",
        "ENTS",
        "DRAWS",
        "BUILDms",
        "EVALp50",
        "EVALp95",
        "CLONEus"
    );

    let mut failures = Vec::new();
    let mut measured_by_id = Vec::new();
    let mut matched = 0usize;

    for entry in &entries {
        if let Some(ref filter) = args.filter
            && !entry.id.contains(filter)
            && !entry.path.contains(filter)
        {
            continue;
        }
        matched += 1;
        let m = measure_scene(&root, entry)?;
        println!(
            "{:<24} {:<10} {:<12} {:>6} {:>6} {:>9.2} {:>9.1} {:>9.1} {:>8.2}",
            entry.id,
            entry.category,
            m.modifier_mode,
            m.entity_count,
            m.draw_count,
            m.build_ms,
            m.eval_us_median,
            m.eval_us_p95,
            m.clone_us_median,
        );
        if args.update {
            measured_by_id.push((entry.id.clone(), m));
        } else {
            let diffs = compare_budget(&entry.budget, &m, args.check_timing);
            if !diffs.is_empty() {
                failures.push((entry.id.clone(), diffs));
            }
        }
    }

    if let Some(ref filter) = args.filter
        && matched == 0
    {
        return Err(format!("no scenes matched filter `{filter}`"));
    }

    if args.update {
        update_manifest(&mut doc, &measured_by_id)?;
        let formatted = serde_json::to_string_pretty(&doc)
            .map_err(|err| format!("failed to serialize policy: {err}"))?;
        std::fs::write(&policy_path, format!("{formatted}\n"))
            .map_err(|err| format!("failed to write {}: {err}", policy_path.display()))?;
        println!("updated {}", policy_path.display());
        return Ok(());
    }

    if !failures.is_empty() {
        eprintln!();
        for (id, diffs) in &failures {
            eprintln!("CPU budget exceeded for `{id}`:");
            for diff in diffs {
                eprintln!("  - {diff}");
            }
        }
        return Err(format!("{} scene(s) exceeded their CPU budget", failures.len()));
    }

    Ok(())
}

fn measure_scene(root: &Path, entry: &SceneEntry) -> Result<MeasuredCpu, String> {
    let build_start = Instant::now();
    let timeline = if entry.path == SYNTHETIC_PLAIN_RECTS_1000 {
        build_synthetic_plain_rects(1000)?
    } else {
        build_scene_file(&root.join(&entry.path))?
    };
    let build_ms = build_start.elapsed().as_secs_f64() * 1000.0;

    let dims = SceneDimensions::default();
    let opts = DebugRenderOptions::default();

    for &t in &entry.warmup_times_s {
        let mut recorder = SceneRecorder;
        let mut backend: Option<&mut dyn FilterBackend> = Some(&mut recorder);
        let _ = timeline.evaluate_frame_bundle(t, dims, opts, &mut backend);
    }

    let mut eval_samples_us = Vec::with_capacity(entry.measure_times_s.len() * 3);
    let mut max_draws = 0usize;
    for _pass in 0..3 {
        for &t in &entry.measure_times_s {
            let mut recorder = SceneRecorder;
            let mut backend: Option<&mut dyn FilterBackend> = Some(&mut recorder);
            let start = Instant::now();
            let frame = timeline.evaluate_frame_bundle(t, dims, opts, &mut backend);
            eval_samples_us.push(start.elapsed().as_secs_f64() * 1e6);
            max_draws = max_draws.max(frame.scene.draws().len());
        }
    }

    let mut clone_samples_us = Vec::with_capacity(9);
    for _ in 0..9 {
        let start = Instant::now();
        let cloned = timeline.clone_for_eval();
        clone_samples_us.push(start.elapsed().as_secs_f64() * 1e6);
        std::hint::black_box(cloned);
    }

    Ok(MeasuredCpu {
        modifier_mode: timeline.compiled_modifier_mode(),
        entity_count: timeline.tracks().len(),
        draw_count: max_draws,
        build_ms,
        eval_us_median: percentile(&mut eval_samples_us, 0.50),
        eval_us_p95: percentile(&mut eval_samples_us, 0.95),
        clone_us_median: percentile(&mut clone_samples_us, 0.50),
    })
}

fn percentile(samples: &mut [f64], p: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    let idx = ((samples.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

fn build_synthetic_plain_rects(count: usize) -> Result<Timeline, String> {
    let mut src = String::with_capacity(count * 112 + 128);
    src.push_str("config { duration: 4 }\n#0s\n");
    for i in 0..count {
        let x = 40 + (i % 40) * 30;
        let y = 40 + (i / 40) * 26;
        src.push_str(&format!(
            "  r{i}: Rect((20, 16)), at: ({x}, {y}), color: #38bdf8, opacity: 0.85\n"
        ));
    }
    src.push_str("#2s\n");
    for i in 0..count {
        let x = 60 + (i % 40) * 30;
        let y = 40 + (i / 40) * 26;
        src.push_str(&format!("  r{i}.at = ({x}, {y}) [1s]\n"));
    }
    let (ast, errors) = animatix_syntax::parser::parse_source(&src);
    if !errors.is_empty() {
        return Err(format!("synthetic parse errors: {errors:?}"));
    }
    let stmts = ast.ok_or_else(|| "synthetic AST missing".to_string())?;
    let report = Timeline::build_with_diagnostics(&stmts, &std::collections::HashMap::new());
    if report.diagnostics.iter().any(|d| d.is_error()) {
        let errs: Vec<String> = report
            .diagnostics
            .iter()
            .filter(|d| d.is_error())
            .map(format_diagnostic)
            .collect();
        return Err(format!(
            "synthetic plain_rects build errors:
{}",
            errs.join(
                "
"
            )
        ));
    }
    Ok(report.output)
}

fn build_scene_file(path: &Path) -> Result<Timeline, String> {
    let mut graph = ModuleGraph::new();
    let (mut raw, mapped) = animatix::resource_paths::load(&mut graph, path, None, None)
        .map_err(|err| format!("cannot load {}: {err}", path.display()))?;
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
        let errs: Vec<String> = type_diagnostics
            .iter()
            .filter(|d| d.is_error())
            .map(format_diagnostic)
            .collect();
        return Err(format!(
            "typecheck errors in {}:
{}",
            path.display(),
            errs.join(
                "
"
            )
        ));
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
        return Err(format!("build errors in {}:\n{}", path.display(), errs.join("\n")));
    }
    match report.output {
        BuildTarget::SingleScene(timeline) => Ok(timeline),
        BuildTarget::MultiScene(_) => Err(format!(
            "{} is a multi-scene composition; cpu-budget expects single scenes",
            path.display()
        )),
    }
}

fn compare_budget(
    budget: &CpuBudgetSpec,
    measured: &MeasuredCpu,
    check_timing: bool,
) -> Vec<String> {
    let mut diffs = Vec::new();
    if measured.modifier_mode != budget.expected_modifier_mode {
        diffs.push(format!(
            "modifier_mode: expected `{}` but got `{}`",
            budget.expected_modifier_mode, measured.modifier_mode
        ));
    }
    if measured.entity_count > budget.max_entities {
        diffs.push(format!(
            "entity_count: {} > budget {}",
            measured.entity_count, budget.max_entities
        ));
    }
    if measured.draw_count > budget.max_draws {
        diffs.push(format!("draw_count: {} > budget {}", measured.draw_count, budget.max_draws));
    }
    if check_timing {
        if measured.build_ms > budget.max_build_ms {
            diffs.push(format!(
                "build_ms: {:.2} > budget {:.2}",
                measured.build_ms, budget.max_build_ms
            ));
        }
        if measured.eval_us_median > budget.max_eval_us {
            diffs.push(format!(
                "eval_us_median: {:.1} > budget {:.1}",
                measured.eval_us_median, budget.max_eval_us
            ));
        }
        if measured.clone_us_median > budget.max_clone_us {
            diffs.push(format!(
                "clone_us_median: {:.2} > budget {:.2}",
                measured.clone_us_median, budget.max_clone_us
            ));
        }
    }
    diffs
}

fn parse_entries(doc: &Value) -> Result<Vec<SceneEntry>, String> {
    let scenes = doc
        .get("scenes")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing top-level `scenes` array".to_string())?;
    let mut entries = Vec::with_capacity(scenes.len());
    for scene in scenes {
        let obj = scene.as_object().ok_or_else(|| "scene entry must be an object".to_string())?;
        let id = get_str(obj, "id")?;
        let category = get_str(obj, "category")?;
        let path = get_str(obj, "path")?;
        let warmup_times_s = get_f64_vec(obj, "warmup_times_s")?;
        let measure_times_s = get_f64_vec(obj, "measure_times_s")?;
        if measure_times_s.is_empty() {
            return Err(format!("scene `{id}` must specify at least one `measure_times_s` entry"));
        }
        let b = obj
            .get("budget")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("scene `{id}` missing `budget` object"))?;
        let budget = CpuBudgetSpec {
            expected_modifier_mode: get_str(b, "expected_modifier_mode")?,
            max_entities: get_usize(b, "max_entities")?,
            max_draws: get_usize(b, "max_draws")?,
            max_build_ms: get_f64(b, "max_build_ms")?,
            max_eval_us: get_f64(b, "max_eval_us")?,
            max_clone_us: get_f64(b, "max_clone_us")?,
        };
        entries.push(SceneEntry {
            id,
            category,
            path,
            warmup_times_s,
            measure_times_s,
            budget,
        });
    }
    Ok(entries)
}

fn update_manifest(doc: &mut Value, measured: &[(String, MeasuredCpu)]) -> Result<(), String> {
    let scenes = doc
        .get_mut("scenes")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "missing top-level `scenes` array".to_string())?;
    for (id, m) in measured {
        let Some(entry) =
            scenes.iter_mut().find(|s| s.get("id").and_then(Value::as_str) == Some(id))
        else {
            continue;
        };
        // Record exact deterministic invariants and generous headroom timing ceilings.
        let budget = json!({
            "expected_modifier_mode": m.modifier_mode,
            "max_entities": m.entity_count,
            "max_draws": m.draw_count,
            "max_build_ms": ((m.build_ms * 2.5).max(5.0) * 10.0).ceil() / 10.0,
            "max_eval_us": ((m.eval_us_median * 2.5).max(50.0) * 10.0).ceil() / 10.0,
            "max_clone_us": ((m.clone_us_median * 4.0).max(10.0) * 10.0).ceil() / 10.0,
        });
        entry
            .as_object_mut()
            .ok_or_else(|| format!("scene `{id}` must be an object"))?
            .insert("budget".to_string(), budget);
    }
    Ok(())
}

fn get_str(obj: &Map<String, Value>, key: &str) -> Result<String, String> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("missing string field `{key}`"))
}

fn get_usize(obj: &Map<String, Value>, key: &str) -> Result<usize, String> {
    obj.get(key)
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .ok_or_else(|| format!("missing integer field `{key}`"))
}

fn get_f64(obj: &Map<String, Value>, key: &str) -> Result<f64, String> {
    obj.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("missing float field `{key}`"))
}

fn get_f64_vec(obj: &Map<String, Value>, key: &str) -> Result<Vec<f64>, String> {
    let arr = obj
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing array field `{key}`"))?;
    arr.iter()
        .map(|v| v.as_f64().ok_or_else(|| format!("non-number in `{key}`")))
        .collect()
}

fn workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .unwrap_or(&manifest_dir)
        .to_path_buf()
}
