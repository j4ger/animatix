use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use animatix_syntax::module::ModuleGraph;
use clap::Args as ClapArgs;
use tracing::error;

use crate::build::SetArgs;
use crate::diagnostics::{
    OutputFormat, attach_diagnostic_hint, diagnostic_hint, diagnostic_to_json, fold_hints,
    module_error_diagnostics, resolve_build_diagnostic_positions, semantic_diagnostic_to_json,
};
use animatix_syntax::diagnostics::format_diagnostic_with_source;

/// CLI argument bundle for `animatix check` (zero-GPU static check + schedule table).
#[derive(ClapArgs, Debug)]
pub struct CheckArgs {
    /// Files or directories to check (default: current directory; use "-" for stdin)
    #[arg(value_name = "PATH", default_value = ".")]
    pub paths: Vec<PathBuf>,

    #[command(flatten)]
    pub set: SetArgs,

    /// Output format (text or json)
    #[arg(long, default_value = "text")]
    pub format: OutputFormat,

    /// Path to an `animatix.toml` or `.amx.toml` lint config applied to every file
    #[arg(long)]
    pub config: Option<PathBuf>,

    /// Treat warnings as errors for the exit code and JSON `passed`
    #[arg(long)]
    pub deny_warnings: bool,

    /// Run only the analyzer lint pass; skip build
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

/// Named `#cue:` anchor on the global playback clock.
#[derive(serde::Serialize)]
struct CueFact {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    scene: Option<String>,
    time_s: f64,
}

/// Scheduled audio segment on the global playback clock.
#[derive(serde::Serialize)]
struct AudioFact {
    source: String,
    start_s: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_s: Option<f64>,
}

/// Compact compiled timeline facts for a single-file check.
struct TimelineFact {
    duration_s: f64,
    cues: Vec<CueFact>,
    audio: Vec<AudioFact>,
    caption_count: usize,
}

/// Diagnostics and schedule facts for one input file.
struct FileOutcome {
    label: String,
    source: String,
    diagnostics: Vec<Diagnostic>,
    semantic: Vec<animatix_analyzer::Diagnostic>,
    scenes: Vec<SceneFact>,
    timeline: Option<TimelineFact>,
}

impl FileOutcome {
    fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == animatix_syntax::diagnostics::DiagnosticSeverity::Warning)
            .count()
            + self.semantic.iter().filter(|d| d.is_warning()).count()
    }
}

pub fn run(args: CheckArgs) {
    let files = collect_files(&args.paths);
    let explicit_config = args.config.as_ref().map(|path| {
        animatix_analyzer::LintConfig::load_cascading(None, Some(path)).unwrap_or_else(|err| {
            eprintln!("error: {err}");
            std::process::exit(1);
        })
    });
    let mut outcomes = Vec::with_capacity(files.len());
    for file in files {
        let loaded_config = match &explicit_config {
            Some(cfg) => Some(cfg.clone()),
            None => {
                let anchor = (file != Path::new("-")).then_some(file.as_path());
                match animatix_analyzer::LintConfig::load_cascading(anchor, None) {
                    Ok(cfg) => Some(cfg),
                    Err(err) => {
                        eprintln!("error: {err}");
                        std::process::exit(1);
                    },
                }
            },
        };
        outcomes.push(check_one(&file, &args, loaded_config.as_ref()));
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
                timeline: None,
            };
        },
    };
    if args.lint_only {
        return lint_one(path, &source, label, file_config);
    }
    check_and_build(&source, label, args, file_config)
}

fn lint_one(
    path: &Path,
    source: &str,
    label: String,
    file_config: Option<&animatix_analyzer::LintConfig>,
) -> FileOutcome {
    let mut analyzer = animatix_analyzer::Analyzer::new_with_path(
        source,
        (path != Path::new("-")).then(|| path.to_path_buf()),
    );
    analyzer.merge_import_symbols();
    let mut config = file_config.cloned().unwrap_or_default();
    let inline = animatix_analyzer::LintConfig::from_source(source);
    config.merge(&inline);
    let semantic = analyzer.diagnostics_with_config(&config);
    FileOutcome {
        label,
        source: source.to_string(),
        diagnostics: Vec::new(),
        semantic,
        scenes: Vec::new(),
        timeline: None,
    }
}

fn check_and_build(
    source: &str,
    label: String,
    args: &CheckArgs,
    file_config: Option<&animatix_analyzer::LintConfig>,
) -> FileOutcome {
    let mut outcome = FileOutcome {
        label: label.clone(),
        source: source.to_string(),
        diagnostics: Vec::new(),
        semantic: Vec::new(),
        scenes: Vec::new(),
        timeline: None,
    };
    let mut module_graph = ModuleGraph::new();
    let (expanded, namespaces, function_context, type_diagnostics) =
        match animatix::resource_paths::load(
            &mut module_graph,
            Path::new(&label),
            Some(source),
            None,
        ) {
            Ok((mut raw, program)) => {
                let diagnostics = raw.typecheck();
                let expanded = match program.expand_components() {
                    Ok(expanded) => expanded,
                    Err(error) => {
                        let mut diagnostics = diagnostics;
                        diagnostics.extend(error.diagnostics);
                        outcome.diagnostics = diagnostics;
                        return outcome;
                    },
                };
                (expanded, program.namespaces, program.function_context, diagnostics)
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
    let anchor_path = (label != "-").then(|| Path::new(&label));
    let (raw_themes, theme_parse_warnings) =
        animatix_analyzer::themes::load_theme_catalog(anchor_path);
    for warning in &theme_parse_warnings {
        tracing::warn!(
            "Theme config warning ({}): {}",
            warning
                .path
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "<theme>".into()),
            warning.message
        );
    }
    let (theme_catalog, theme_resolve_warnings) =
        animatix::timeline::ThemeCatalog::from_raw(&raw_themes);
    for warning in &theme_resolve_warnings {
        tracing::warn!(
            "Theme resolution warning ({}): {}",
            warning
                .path
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "<theme>".into()),
            warning.message
        );
    }
    let overrides = args.set.clone().overrides();
    let mut build_options = overrides.apply_to_build_options(
        animatix::timeline::BuildOptions::default()
            .with_asset_cache(animatix_render::video_assets::native_asset_cache())
            .with_function_context(&function_context)
            .with_expanded(&expanded),
    );
    if !theme_catalog.is_empty() {
        build_options = build_options.with_theme_catalog(std::sync::Arc::new(theme_catalog));
    }
    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &namespaces,
        anchor_path,
        build_options,
    );
    let mut diagnostics = type_diagnostics;
    diagnostics.extend(report.diagnostics);
    outcome.scenes = scene_facts(&report.output);
    if !diagnostics.iter().any(Diagnostic::is_error) {
        outcome.timeline = Some(timeline_facts(&report.output));
    }

    let mut analyzer = animatix_analyzer::Analyzer::new_with_path(
        source,
        (label != "-").then(|| PathBuf::from(&label)),
    );
    analyzer.merge_import_symbols();
    let mut lint_config = file_config.cloned().unwrap_or_default();
    let inline = animatix_analyzer::LintConfig::from_source(source);
    lint_config.merge(&inline);
    // Runtime track diagnostics lack spans; anchor them at actor declarations
    // before deduplicating against analyzer semantic diagnostics.
    resolve_build_diagnostic_positions(&mut diagnostics, &analyzer);

    let semantic = analyzer
        .diagnostics_with_config(&lint_config)
        .into_iter()
        .filter(|diagnostic| {
            !diagnostics.iter().any(|build| {
                (build.code == DiagnosticCode::InvalidConfigValue
                    && build.message == diagnostic.message)
                    || (build.code == DiagnosticCode::InapplicableProperty
                        && diagnostic.code.as_deref() == Some("unknown-property")
                        && build.location.line.or_else(|| {
                            build.location.span.as_ref().map(|span| {
                                source.as_bytes()[..span.start.min(source.len())]
                                    .iter()
                                    .filter(|&&b| b == b'\n')
                                    .count()
                                    + 1
                            })
                        }) == Some(diagnostic.line + 1)
                        && build
                            .location
                            .subject
                            .as_deref()
                            .and_then(|s| s.rsplit('.').next())
                            .is_some_and(|prop| diagnostic.message.contains(&format!("'{prop}'"))))
            })
        })
        .collect();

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

fn timeline_facts(target: &BuildTarget) -> TimelineFact {
    let duration_s = target.duration_s();
    let mut cues = match target {
        BuildTarget::SingleScene(timeline) => timeline
            .named_cues()
            .map(|(name, time_s)| CueFact {
                name: name.to_string(),
                scene: None,
                time_s,
            })
            .collect::<Vec<_>>(),
        BuildTarget::MultiScene(composition) => {
            let mut out = Vec::new();
            for scene_name in composition.playback_order() {
                let Some(&start_s) = composition.scene_start_times.get(scene_name) else {
                    continue;
                };
                let Some(scene) = composition.scenes.get(scene_name) else {
                    continue;
                };
                for (name, local_s) in scene.timeline.named_cues() {
                    out.push(CueFact {
                        name: name.to_string(),
                        scene: Some(scene_name.clone()),
                        time_s: animatix::time::add_seconds(start_s, local_s),
                    });
                }
            }
            out
        },
    };
    cues.sort_by(|a, b| {
        a.time_s
            .total_cmp(&b.time_s)
            .then_with(|| a.scene.cmp(&b.scene))
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut audio = target
        .audio_segments()
        .into_iter()
        .map(|seg| AudioFact {
            source: seg.source,
            start_s: seg.start_time_s,
            end_s: seg.duration_s.map(|dur| animatix::time::add_seconds(seg.start_time_s, dur)),
        })
        .collect::<Vec<_>>();
    audio.sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then_with(|| a.source.cmp(&b.source)));

    let caption_count = target.subtitle_cues(None).len();
    TimelineFact {
        duration_s,
        cues,
        audio,
        caption_count,
    }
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
        OutputFormat::Json => emit_json(outcomes, passed, args.lint_only),
        OutputFormat::Text => {
            emit_text(outcomes, error_count, warning_count, passed, args.lint_only)
        },
    }
    if !passed {
        std::process::exit(1);
    }
}

fn emit_json(outcomes: &[FileOutcome], passed: bool, lint_only: bool) {
    let mut errors = Vec::new();
    for outcome in outcomes {
        for diag in &outcome.diagnostics {
            let mut value = diagnostic_to_json(diag);
            if let Some(object) = value.as_object_mut() {
                object
                    .entry("file")
                    .or_insert_with(|| serde_json::Value::String(outcome.label.clone()));
            }
            let same_file = !diag
                .location
                .path
                .as_deref()
                .is_some_and(|path| path != Path::new(&outcome.label));
            attach_diagnostic_hint(&mut value, same_file.then_some(outcome.source.as_str()));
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
    struct CheckJsonReport<'a> {
        schema_version: u32,
        kind: &'static str,
        passed: bool,
        errors: Vec<serde_json::Value>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        scenes: Vec<serde_json::Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        duration_s: Option<f64>,
        #[serde(skip_serializing_if = "slice_is_empty")]
        cues: &'a [CueFact],
        #[serde(skip_serializing_if = "slice_is_empty")]
        audio: &'a [AudioFact],
        #[serde(skip_serializing_if = "Option::is_none")]
        caption_count: Option<usize>,
    }

    fn slice_is_empty<T>(slice: &&[T]) -> bool {
        slice.is_empty()
    }

    let single_timeline = if !lint_only && outcomes.len() == 1 {
        outcomes[0].timeline.as_ref()
    } else {
        None
    };

    let report = CheckJsonReport {
        schema_version: 1,
        kind: "check",
        passed,
        errors,
        scenes,
        duration_s: single_timeline.map(|tl| tl.duration_s),
        cues: single_timeline.map_or(&[], |tl| tl.cues.as_slice()),
        audio: single_timeline.map_or(&[], |tl| tl.audio.as_slice()),
        caption_count: single_timeline
            .and_then(|tl| (tl.caption_count > 0).then_some(tl.caption_count)),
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

fn emit_text(
    outcomes: &[FileOutcome],
    error_count: usize,
    warning_count: usize,
    passed: bool,
    lint_only: bool,
) {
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
            let same_file = !diag
                .location
                .path
                .as_deref()
                .is_some_and(|path| path != Path::new(&outcome.label));
            if let Some(hint) = diagnostic_hint(
                &diag.code.to_string(),
                &diag.message,
                diag.location.line,
                same_file.then_some(outcome.source.as_str()),
            ) {
                println!("  hint: {hint}");
            }
        }
        let (shown, folded) = fold_hints(&outcome.semantic);
        for diag in shown {
            println!("{}:{}", outcome.label, diag);
        }
        if folded > 0 {
            println!("{}: {folded} hint(s) folded — --format json lists them", outcome.label);
        }
        emit_scene_table(&outcome.label, &outcome.scenes, multiple);
        if !multiple
            && !lint_only
            && let Some(timeline) = &outcome.timeline
        {
            emit_timeline_summary(timeline, outcome.scenes.len());
        }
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
            "{:<4} {} {:>8.2} {:>9.2}  {}",
            index + 1,
            pad_display_width(&scene.name, 14),
            scene.start_s,
            scene.duration_s,
            next
        );
    }
}

fn char_display_width(c: char) -> usize {
    let cp = c as u32;
    let is_wide = matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    );
    if is_wide { 2 } else { 1 }
}

fn pad_display_width(s: &str, target: usize) -> String {
    let width: usize = s.chars().map(char_display_width).sum();
    if width >= target {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(target - width))
    }
}

fn emit_timeline_summary(timeline: &TimelineFact, scene_count: usize) {
    let mut parts = Vec::new();
    if scene_count > 0 {
        parts.push(format!("{scene_count} scene(s)"));
    }
    if !timeline.cues.is_empty() {
        parts.push(format!("{} cue(s)", timeline.cues.len()));
    }
    if !timeline.audio.is_empty() {
        parts.push(format!("{} audio", timeline.audio.len()));
    }
    if timeline.caption_count > 0 {
        parts.push(format!("{} caption(s)", timeline.caption_count));
    }
    if parts.is_empty() {
        println!("timeline: {:.2}s", timeline.duration_s);
    } else {
        println!("timeline: {:.2}s | {}", timeline.duration_s, parts.join(", "));
    }
    if !timeline.cues.is_empty() {
        let cues = timeline
            .cues
            .iter()
            .map(|cue| match &cue.scene {
                Some(scene) => format!("{:.2}s {scene}#{}", cue.time_s, cue.name),
                None => format!("{:.2}s #{}", cue.time_s, cue.name),
            })
            .collect::<Vec<_>>()
            .join(", ");
        println!("cues: {cues}");
    }
}
