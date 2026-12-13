use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use animatix_syntax::module::ModuleGraph;
use clap::Args as ClapArgs;
use tracing::error;

use crate::build::SetArgs;
use crate::diagnostics::{
    OutputFormat, diagnostic_to_json, fold_hints, module_error_diagnostics,
    resolve_build_diagnostic_positions, semantic_diagnostic_to_json,
};
use crate::extensions::CliExtensions;
use animatix_syntax::diagnostics::format_diagnostic_with_source;

pub fn parse_sample_time(value: &str) -> Result<f64, &'static str> {
    match value.parse::<f64>() {
        Ok(time) if time.is_finite() && time >= 0.0 => Ok(time),
        _ => Err("expected a finite, non-negative time in seconds"),
    }
}

/// CLI argument bundle for `animatix check`.
#[derive(ClapArgs, Debug)]
pub struct CheckArgs {
    /// Files or directories to check (default: current directory; use "-" for stdin)
    #[arg(value_name = "PATH", default_value = ".")]
    pub paths: Vec<PathBuf>,

    #[command(flatten)]
    pub set: SetArgs,

    /// Render sample frames (default: 0 seconds) to catch renderer bugs
    #[arg(long)]
    pub render_smoke: bool,

    /// Smoke-test time in seconds on the document timeline (repeatable)
    #[arg(long = "time", value_name = "SECONDS", requires = "render_smoke",
          allow_negative_numbers = true, value_parser = parse_sample_time)]
    pub sample_times: Vec<f64>,

    /// Output format (text or json)
    #[arg(long, default_value = "text")]
    pub format: OutputFormat,

    /// Path to an `.amx.toml` lint config applied to every file
    #[arg(long)]
    pub config: Option<PathBuf>,

    /// Treat warnings as errors for the exit code and JSON `passed`
    #[arg(long)]
    pub deny_warnings: bool,

    /// Run only the analyzer lint pass; skip build and render-smoke
    #[arg(long)]
    pub lint_only: bool,
}

/// One scheduled scene in a multi-scene composition.
struct SceneFact {
    name: String,
    start_s: f64,
    duration_s: f64,
    transition: Option<SceneTransition>,
}

struct SceneTransition {
    to: String,
    id: String,
    duration_ms: u64,
}

/// Diagnostics and schedule facts for one input file.
struct FileOutcome {
    label: String,
    source: String,
    diagnostics: Vec<Diagnostic>,
    semantic: Vec<animatix_analyzer::Diagnostic>,
    scenes: Vec<SceneFact>,
}

impl FileOutcome {
    fn has_error(&self) -> bool {
        self.diagnostics.iter().any(Diagnostic::is_error)
            || self.semantic.iter().any(|d| d.is_error())
    }

    fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == animatix_syntax::diagnostics::DiagnosticSeverity::Warning)
            .count()
            + self.semantic.iter().filter(|d| d.is_warning()).count()
    }
}

pub fn run(args: CheckArgs, extensions: &CliExtensions) {
    let files = collect_files(&args.paths);
    let file_config =
        args.config.as_ref().map(|path| animatix_analyzer::LintConfig::from_file(path));
    let mut outcomes = Vec::with_capacity(files.len());
    for file in files {
        outcomes.push(check_one(&file, &args, file_config.as_ref(), extensions));
    }
    emit_report(&outcomes, &args);
}

/// Expand directories recursively into `.amx` files, keeping `-` for stdin.
fn collect_files(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for path in paths {
        if path == Path::new("-") || !path.is_dir() {
            files.push(path.clone());
            continue;
        }
        for entry in walkdir::WalkDir::new(path).into_iter().filter_map(|e| e.ok()) {
            if entry.path().extension().is_some_and(|ext| ext == "amx") {
                files.push(entry.path().to_path_buf());
            }
        }
    }
    files.sort();
    files.dedup();
    files
}

fn read_source(path: &Path) -> Result<(String, String), String> {
    if path == Path::new("-") {
        let source = std::io::read_to_string(std::io::stdin())
            .map_err(|e| format!("Cannot read from stdin: {e}"))?;
        return Ok((source, "-".to_string()));
    }
    let source = std::fs::read_to_string(path)
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    Ok((source, path.display().to_string()))
}

fn check_one(
    path: &Path,
    args: &CheckArgs,
    file_config: Option<&animatix_analyzer::LintConfig>,
    extensions: &CliExtensions,
) -> FileOutcome {
    let (source, label) = match read_source(path) {
        Ok(pair) => pair,
        Err(message) => {
            error!("{message}");
            return FileOutcome {
                label: path.display().to_string(),
                source: String::new(),
                diagnostics: vec![Diagnostic::error(
                    DiagnosticCode::ParseError,
                    DiagnosticPhase::Parse,
                    message,
                )],
                semantic: Vec::new(),
                scenes: Vec::new(),
            };
        },
    };
    if args.lint_only {
        return lint_one(path, &source, label, file_config, extensions);
    }
    check_and_build(&source, label, args, file_config, extensions)
}

fn lint_one(
    path: &Path,
    source: &str,
    label: String,
    file_config: Option<&animatix_analyzer::LintConfig>,
    extensions: &CliExtensions,
) -> FileOutcome {
    let mut analyzer = animatix_analyzer::Analyzer::new_with_path(
        source,
        (path != Path::new("-")).then(|| path.to_path_buf()),
    )
    .with_extension_manifest(extensions.merged_manifest());
    analyzer.merge_import_symbols();
    let mut config = animatix_analyzer::LintConfig::from_source(source);
    if let Some(file_config) = file_config {
        config.merge(file_config);
    }
    let semantic = analyzer.diagnostics_with_config(&config);
    FileOutcome {
        label,
        source: source.to_string(),
        diagnostics: Vec::new(),
        semantic,
        scenes: Vec::new(),
    }
}

fn check_and_build(
    source: &str,
    label: String,
    args: &CheckArgs,
    file_config: Option<&animatix_analyzer::LintConfig>,
    extensions: &CliExtensions,
) -> FileOutcome {
    let mut outcome = FileOutcome {
        label: label.clone(),
        source: source.to_string(),
        diagnostics: Vec::new(),
        semantic: Vec::new(),
        scenes: Vec::new(),
    };
    let mut module_graph = ModuleGraph::new();
    let mut ctx = animatix::extension_context::ExtensionContext::new();
    let (expanded, namespaces, function_context, type_diagnostics, disposers) =
        match animatix::resource_paths::load(
            &mut module_graph,
            Path::new(&label),
            Some(source),
            None,
        ) {
            Ok((mut raw, program)) => {
                let disposers = match extensions.install_into(&mut ctx) {
                    Ok(disposers) => disposers,
                    Err(e) => {
                        error!("Plugin install failed: {e}");
                        outcome.diagnostics.push(Diagnostic::error(
                            DiagnosticCode::ParseError,
                            DiagnosticPhase::Parse,
                            format!("Plugin install failed: {e}"),
                        ));
                        return outcome;
                    },
                };
                let diagnostics = raw.typecheck_with_callables(ctx.callable_descriptors());
                let expanded = match program.expand_components() {
                    Ok(expanded) => expanded,
                    Err(error) => {
                        let mut diagnostics = diagnostics;
                        diagnostics.extend(error.diagnostics);
                        outcome.diagnostics = diagnostics;
                        return outcome;
                    },
                };
                (expanded, program.namespaces, program.function_context, diagnostics, disposers)
            },
            Err(e) => {
                outcome.diagnostics = module_error_diagnostics(&e, source);
                return outcome;
            },
        };
    if type_diagnostics.iter().any(Diagnostic::is_error) {
        outcome.diagnostics = type_diagnostics;
        return outcome;
    }
    let context = std::sync::Arc::new(ctx);
    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &namespaces,
        (label != "-").then(|| Path::new(&label)),
        animatix::timeline::BuildOptions::default()
            .with_asset_cache(animatix_render::video_assets::native_asset_cache())
            .with_context(context)
            .with_defines(&args.set.clone().overrides())
            .with_function_context(&function_context)
            .with_expanded(&expanded),
    );
    let _disposers = disposers;
    let mut diagnostics = type_diagnostics;
    diagnostics.extend(report.diagnostics);

    if args.render_smoke && !diagnostics.iter().any(Diagnostic::is_error) {
        let times = if args.sample_times.is_empty() {
            &[0.0][..]
        } else {
            &args.sample_times
        };
        diagnostics.extend(run_render_smoke(&report.output, times));
    }
    outcome.scenes = scene_facts(&report.output);

    let mut analyzer = animatix_analyzer::Analyzer::new_with_path(
        source,
        (label != "-").then(|| PathBuf::from(&label)),
    )
    .with_extension_manifest(extensions.merged_manifest());
    analyzer.merge_import_symbols();
    let mut lint_config = animatix_analyzer::LintConfig::from_source(source);
    if let Some(file_config) = file_config {
        lint_config.merge(file_config);
    }
    let semantic = analyzer
        .diagnostics_with_config(&lint_config)
        .into_iter()
        .filter(|diagnostic| {
            !diagnostics.iter().any(|build| {
                build.code == DiagnosticCode::InvalidConfigValue
                    && build.message == diagnostic.message
            })
        })
        .collect();

    // Runtime track diagnostics lack spans; anchor them at actor declarations.
    resolve_build_diagnostic_positions(&mut diagnostics, &analyzer);

    outcome.diagnostics = diagnostics;
    outcome.semantic = semantic;
    outcome
}

fn scene_facts(target: &BuildTarget) -> Vec<SceneFact> {
    let BuildTarget::MultiScene(composition) = target else {
        return Vec::new();
    };
    let summary = composition.summary();
    summary
        .scenes
        .iter()
        .map(|(name, start, duration, _)| SceneFact {
            name: name.clone(),
            start_s: *start,
            duration_s: *duration,
            transition: summary.edges.iter().find(|(from, _, _, _)| from == name).map(
                |(_, to, id, ms)| SceneTransition {
                    to: to.clone(),
                    id: id.clone(),
                    duration_ms: *ms,
                },
            ),
        })
        .collect()
}

fn emit_report(outcomes: &[FileOutcome], args: &CheckArgs) {
    let error_count: usize = outcomes
        .iter()
        .map(|outcome| {
            outcome.diagnostics.iter().filter(|d| d.is_error()).count()
                + outcome.semantic.iter().filter(|d| d.is_error()).count()
        })
        .sum();
    let warning_count: usize = outcomes.iter().map(FileOutcome::warning_count).sum();
    let mut passed = error_count == 0;
    if args.deny_warnings && warning_count > 0 {
        passed = false;
    }

    match args.format {
        OutputFormat::Json => emit_json(outcomes, passed),
        OutputFormat::Text => emit_text(outcomes, error_count, warning_count, passed),
    }
    if !passed {
        std::process::exit(1);
    }
}

fn emit_json(outcomes: &[FileOutcome], passed: bool) {
    let mut errors = Vec::new();
    for outcome in outcomes {
        for diag in &outcome.diagnostics {
            let mut value = diagnostic_to_json(diag);
            if let Some(object) = value.as_object_mut() {
                object
                    .entry("file")
                    .or_insert_with(|| serde_json::Value::String(outcome.label.clone()));
            }
            errors.push(value);
        }
        for diag in &outcome.semantic {
            let mut value = semantic_diagnostic_to_json(diag);
            if let Some(object) = value.as_object_mut() {
                object
                    .entry("file")
                    .or_insert_with(|| serde_json::Value::String(outcome.label.clone()));
            }
            errors.push(value);
        }
    }
    let scenes: Vec<serde_json::Value> = outcomes
        .iter()
        .flat_map(|outcome| {
            outcome.scenes.iter().map(move |scene| scene_json(&outcome.label, scene))
        })
        .collect();
    #[derive(serde::Serialize)]
    struct CheckJsonReport {
        schema_version: u32,
        kind: &'static str,
        passed: bool,
        errors: Vec<serde_json::Value>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        scenes: Vec<serde_json::Value>,
    }

    let report = CheckJsonReport {
        schema_version: 1,
        kind: "check",
        passed,
        errors,
        scenes,
    };
    match serde_json::to_string(&report) {
        Ok(json) => println!("{json}"),
        Err(err) => {
            error!("Failed to serialize check JSON: {err}");
            std::process::exit(1);
        },
    }
}

fn scene_json(file: &str, scene: &SceneFact) -> serde_json::Value {
    serde_json::json!({
        "file": file,
        "name": scene.name,
        "start_s": scene.start_s,
        "duration_s": scene.duration_s,
        "transition": scene.transition.as_ref().map(|transition| serde_json::json!({
            "to": transition.to,
            "id": transition.id,
            "duration_ms": transition.duration_ms,
        })),
    })
}

fn emit_text(outcomes: &[FileOutcome], error_count: usize, warning_count: usize, passed: bool) {
    let multiple = outcomes.len() > 1;
    for outcome in outcomes {
        let quiet = outcome.diagnostics.is_empty() && outcome.semantic.is_empty();
        if multiple && !quiet {
            println!("{}:", outcome.label);
        } else if quiet {
            println!("{}: OK (no diagnostics)", outcome.label);
        }
        for diag in &outcome.diagnostics {
            let formatted = if diag
                .location
                .path
                .as_deref()
                .is_some_and(|path| path != Path::new(&outcome.label))
            {
                animatix_syntax::diagnostics::format_diagnostic(diag)
            } else {
                format_diagnostic_with_source(diag, &outcome.source)
            };
            println!("{formatted}");
        }
        let (shown, folded) = fold_hints(&outcome.semantic);
        for diag in shown {
            println!("{}:{}", outcome.label, diag);
        }
        if folded > 0 {
            println!("{}: {folded} hint(s) folded — --format json lists them", outcome.label);
        }
        emit_scene_table(&outcome.label, &outcome.scenes, multiple);
    }
    if multiple || error_count > 0 || warning_count > 0 {
        println!(
            "\n{} file(s): {} error(s), {} warning(s) — {}",
            outcomes.len(),
            error_count,
            warning_count,
            if passed { "passed" } else { "failed" }
        );
    }
}

fn emit_scene_table(label: &str, scenes: &[SceneFact], multiple: bool) {
    if scenes.is_empty() {
        return;
    }
    if multiple {
        println!("Scenes in {label}:");
    }
    println!(
        "{:<4} {:<14} {:>8} {:>9}  transition -> next",
        "#", "scene", "start(s)", "dur(s)"
    );
    for (index, scene) in scenes.iter().enumerate() {
        let next = scene
            .transition
            .as_ref()
            .map(|transition| {
                format!("{} [{}, {}ms]", transition.to, transition.id, transition.duration_ms)
            })
            .unwrap_or_else(|| "-".to_string());
        println!(
            "{:<4} {:<14} {:>8.2} {:>9.2}  {}",
            index + 1,
            scene.name,
            scene.start_s,
            scene.duration_s,
            next
        );
    }
}

fn run_render_smoke(target: &BuildTarget, times: &[f64]) -> Vec<Diagnostic> {
    let diagnostic = |message| {
        Diagnostic::error(DiagnosticCode::RenderFailure, DiagnosticPhase::Render, message)
    };
    let mut renderer = match animatix_render::offscreen::OffscreenRenderer::new_strict() {
        Ok(renderer) => renderer,
        Err(e) => return vec![diagnostic(format!("Render smoke test failed: {e}"))],
    };
    times
        .iter()
        .filter_map(|&time_s| {
            render_smoke_frame(&mut renderer, target, time_s)
                .err()
                .map(|e| diagnostic(format!("Render smoke test failed at {time_s}s: {e}")))
        })
        .collect()
}

fn render_smoke_frame(
    renderer: &mut animatix_render::offscreen::OffscreenRenderer,
    target: &BuildTarget,
    time_s: f64,
) -> Result<(), String> {
    use animatix::timeline::{DebugRenderOptions, SceneDimensions};

    let dims = SceneDimensions {
        width: 320,
        height: 180,
    };
    match target {
        BuildTarget::SingleScene(timeline) => {
            renderer
                .render_canvas(timeline, time_s, dims, DebugRenderOptions::default())
                .map_err(|e| e.to_string())?;
        },
        BuildTarget::MultiScene(composition) => {
            if !composition.has_scenes() {
                return Err("Composition has no scenes to render".into());
            }
            let (scene_name, local_time_s, transition_blend) = composition.evaluate(time_s);
            if let Some(blend) = transition_blend {
                let from_scene = composition
                    .scenes
                    .get(&blend.from_scene)
                    .ok_or_else(|| format!("From scene '{}' not found", blend.from_scene))?;
                let to_scene = composition
                    .scenes
                    .get(&blend.to_scene)
                    .ok_or_else(|| format!("To scene '{}' not found", blend.to_scene))?;
                renderer
                    .render_canvas_transition(
                        &from_scene.timeline,
                        blend.from_local,
                        &to_scene.timeline,
                        blend.to_local,
                        blend.progress as f32,
                        blend.id.clone(),
                        blend.easing,
                        dims,
                        DebugRenderOptions::default(),
                    )
                    .map_err(|e| e.to_string())?;
            } else {
                let scene = composition
                    .scenes
                    .get(&scene_name)
                    .ok_or_else(|| format!("Scene '{}' not found", scene_name))?;
                renderer
                    .render_canvas(
                        &scene.timeline,
                        local_time_s,
                        dims,
                        DebugRenderOptions::default(),
                    )
                    .map_err(|e| e.to_string())?;
            }
        },
    }

    Ok(())
}
