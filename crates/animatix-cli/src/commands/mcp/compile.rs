//! Pure in-memory compilation and semantic analysis for MCP tools.
//!
//! Matches `animatix check` fidelity (cascading `LintConfig`, position resolution
//! for spanless build diagnostics, and build-vs-semantic deduplication) while
//! never calling `std::process::exit()` or writing to `stdout`.

#[cfg(test)]
use std::cell::Cell;
use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix_analyzer::DiagnosticSeverity as LintSeverity;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticSeverity};
use animatix_syntax::module::ModuleGraph;
use serde::Serialize;

use crate::diagnostics::{module_error_diagnostics, resolve_build_diagnostic_positions};

#[cfg(test)]
thread_local! {
    static THREAD_MCP_COMPILE_COUNT: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(super) fn reset_thread_mcp_compile_count() {
    THREAD_MCP_COMPILE_COUNT.with(|c| c.set(0));
}

#[cfg(test)]
pub(super) fn thread_mcp_compile_count() -> usize {
    THREAD_MCP_COMPILE_COUNT.with(Cell::get)
}

/// Unified diagnostic item returned in MCP JSON payloads.
#[derive(Debug, Clone, Serialize)]
pub struct McpDiagnostic {
    pub severity: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// Outgoing transition edge summary for a scene in a multi-scene composition.
#[derive(Debug, Clone, Serialize)]
pub struct TransitionSummary {
    pub to: String,
    pub id: String,
    pub duration_ms: u64,
}

/// Named timeline cue anchor (`#cue`) extracted from a compiled scene.
#[derive(Debug, Clone, Serialize)]
pub struct CueSummary {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    pub time_sec: f64,
}

/// Summary of one scene inside a compiled target.
#[derive(Debug, Clone, Serialize)]
pub struct SceneSummary {
    pub name: String,
    pub start_sec: f64,
    pub duration_sec: f64,
    pub actors: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition: Option<TransitionSummary>,
}

/// Outcome of compiling and analyzing an `.amx` source string in memory.
pub struct CompileReport {
    pub ok: bool,
    pub errors: Vec<McpDiagnostic>,
    pub warnings: Vec<McpDiagnostic>,
    pub duration_sec: f64,
    pub dimensions: (u32, u32),
    pub scenes: Vec<SceneSummary>,
    pub cues: Vec<CueSummary>,
    pub target: Option<BuildTarget>,
    pub build_diagnostics: Vec<Diagnostic>,
    pub loaded_paths: Vec<PathBuf>,
    pub analyzer: Option<animatix_analyzer::Analyzer>,
}

/// Compile, typecheck, build, and semantically analyze `source` anchored at `path`.
pub fn compile_source(path: &Path, source: &str) -> CompileReport {
    #[cfg(test)]
    THREAD_MCP_COMPILE_COUNT.with(|c| c.set(c.get() + 1));

    let mut graph = ModuleGraph::new();
    let (expanded, namespaces, function_context, type_diagnostics, loaded_paths) =
        match animatix::resource_paths::load(&mut graph, path, Some(source), None) {
            Ok((mut raw, mapped)) => {
                let loaded_paths: Vec<PathBuf> =
                    graph.loaded_paths().map(Path::to_path_buf).collect();
                let diagnostics = raw.typecheck();
                let program = mapped.unwrap_or(raw);
                match program.expand_components() {
                    Ok(expanded) => (
                        expanded,
                        program.namespaces,
                        program.function_context,
                        diagnostics,
                        loaded_paths,
                    ),
                    Err(error) => {
                        let mut all = diagnostics;
                        all.extend(error.diagnostics);
                        return failed_report(source, &all);
                    },
                }
            },
            Err(err) => {
                let diags = module_error_diagnostics(&err, source);
                return failed_report(source, &diags);
            },
        };

    if type_diagnostics.iter().any(Diagnostic::is_error) {
        return failed_report(source, &type_diagnostics);
    }

    let (raw_themes, theme_load_warnings) =
        animatix_analyzer::themes::load_theme_catalog(Some(path));
    for warning in &theme_load_warnings {
        tracing::warn!("Theme config warning: {}", warning.message);
    }
    let (theme_catalog, theme_resolve_warnings) =
        animatix::timeline::ThemeCatalog::from_raw(&raw_themes);
    for warning in &theme_resolve_warnings {
        tracing::warn!("Theme resolution warning: {}", warning.message);
    }

    let mut build_options = animatix::timeline::BuildOptions::default()
        .with_asset_cache(animatix_render::video_assets::native_asset_cache())
        .with_function_context(&function_context)
        .with_expanded(&expanded);
    if !theme_catalog.is_empty() {
        build_options = build_options.with_theme_catalog(std::sync::Arc::new(theme_catalog));
    }

    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &namespaces,
        Some(path),
        build_options,
    );

    let mut build_diagnostics = type_diagnostics;
    build_diagnostics.extend(report.diagnostics);

    let mut analyzer = animatix_analyzer::Analyzer::new_with_path(source, Some(path.to_path_buf()));
    analyzer.merge_import_symbols();
    resolve_build_diagnostic_positions(&mut build_diagnostics, &analyzer);

    let (mut lint_config, lint_config_warning) =
        match animatix_analyzer::LintConfig::load_cascading(Some(path), None) {
            Ok(cfg) => (cfg, None),
            Err(err) => (animatix_analyzer::LintConfig::default(), Some(err.to_string())),
        };
    lint_config.merge(&animatix_analyzer::LintConfig::from_source(source));

    let semantic = analyzer
        .diagnostics_with_config(&lint_config)
        .into_iter()
        .filter(|diagnostic| !is_duplicate_of_build(diagnostic, &build_diagnostics, source));

    let (mut errors, mut warnings) = split_build_diagnostics(source, &build_diagnostics);
    if let Some(msg) = lint_config_warning {
        warnings.push(McpDiagnostic {
            severity: "warning",
            code: Some("lint-config".into()),
            line: None,
            column: None,
            message: msg,
            hint: None,
        });
    }
    let mut unused_label_hints: Vec<McpDiagnostic> = Vec::new();
    for diag in semantic {
        let code_str = diag.code.map(|c| c.to_string());
        let item = McpDiagnostic {
            severity: match diag.severity {
                LintSeverity::Error => "error",
                LintSeverity::Warning => "warning",
                LintSeverity::Info => "info",
                LintSeverity::Hint => "hint",
            },
            code: code_str.clone(),
            line: Some(diag.line + 1),
            column: Some(diag.col + 1),
            message: diag.message,
            hint: None,
        };
        if diag.severity == LintSeverity::Error {
            errors.push(item);
        } else if diag.severity == LintSeverity::Hint && code_str.as_deref() == Some("unused-label")
        {
            unused_label_hints.push(item);
        } else {
            warnings.push(item);
        }
    }
    if unused_label_hints.len() <= 2 {
        warnings.extend(unused_label_hints);
    } else {
        let count = unused_label_hints.len();
        let first_line = unused_label_hints[0].line;
        let sample_names: Vec<&str> = unused_label_hints
            .iter()
            .take(3)
            .filter_map(|d| d.message.split('\'').nth(1))
            .collect();
        let preview = if sample_names.is_empty() {
            String::new()
        } else {
            format!(" (e.g. {}, ...)", sample_names.join(", "))
        };
        warnings.push(McpDiagnostic {
            severity: "hint",
            code: Some("unused-label".into()),
            line: first_line,
            column: None,
            message: format!(
                "{count} unreferenced actor labels{preview}; omit labels or prefix with `_` on static decor"
            ),
            hint: None,
        });
    }

    let ok = errors.is_empty();
    let duration_sec = report.output.duration_s();
    let dims = report.output.canvas_dimensions();
    let scenes = extract_scene_summaries(&report.output);
    let cues = extract_cue_summaries(&report.output);

    CompileReport {
        ok,
        errors,
        warnings,
        duration_sec,
        dimensions: (dims.width, dims.height),
        scenes,
        cues,
        target: Some(report.output),
        build_diagnostics,
        loaded_paths,
        analyzer: Some(analyzer),
    }
}

fn is_duplicate_of_build(
    diagnostic: &animatix_analyzer::Diagnostic,
    build_diagnostics: &[Diagnostic],
    source: &str,
) -> bool {
    build_diagnostics.iter().any(|build| {
        (build.code == DiagnosticCode::InvalidConfigValue && build.message == diagnostic.message)
            || (build.code == DiagnosticCode::InapplicableProperty
                && diagnostic.code.as_deref() == Some("unknown-property")
                && build.location.line.or_else(|| {
                    build.location.span.as_ref().map(|span| byte_offset_to_line(source, span.start))
                }) == Some(diagnostic.line + 1)
                && build
                    .location
                    .subject
                    .as_deref()
                    .and_then(|s| s.rsplit('.').next())
                    .is_some_and(|prop| diagnostic.message.contains(&format!("'{prop}'"))))
    })
}

fn failed_report(source: &str, diagnostics: &[Diagnostic]) -> CompileReport {
    let (errors, warnings) = split_build_diagnostics(source, diagnostics);
    CompileReport {
        ok: false,
        errors,
        warnings,
        duration_sec: 0.0,
        dimensions: (1280, 720),
        scenes: Vec::new(),
        cues: Vec::new(),
        target: None,
        build_diagnostics: diagnostics.to_vec(),
        loaded_paths: Vec::new(),
        analyzer: None,
    }
}

fn split_build_diagnostics(
    source: &str,
    diagnostics: &[Diagnostic],
) -> (Vec<McpDiagnostic>, Vec<McpDiagnostic>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for diag in diagnostics {
        let line = diag.location.line.or_else(|| {
            diag.location.span.as_ref().map(|span| byte_offset_to_line(source, span.start))
        });
        let item = McpDiagnostic {
            severity: match diag.severity {
                DiagnosticSeverity::Error => "error",
                DiagnosticSeverity::Warning => "warning",
                DiagnosticSeverity::Info => "info",
                DiagnosticSeverity::Hint => "hint",
            },
            code: Some(format!("{:?}", diag.code)),
            line,
            column: diag.location.column,
            message: diag.message.clone(),
            hint: None,
        };
        if diag.is_error() {
            errors.push(item);
        } else {
            warnings.push(item);
        }
    }
    (errors, warnings)
}

fn byte_offset_to_line(source: &str, offset: usize) -> usize {
    let end = offset.min(source.len());
    source.as_bytes()[..end].iter().filter(|&&b| b == b'\n').count() + 1
}

fn extract_scene_summaries(target: &BuildTarget) -> Vec<SceneSummary> {
    match target {
        BuildTarget::SingleScene(timeline) => {
            let mut actors: Vec<String> = timeline
                .actor_labels()
                .filter(|label| !label.starts_with("__"))
                .map(str::to_string)
                .collect();
            actors.sort();
            actors.dedup();
            vec![SceneSummary {
                name: "default".into(),
                start_sec: 0.0,
                duration_sec: timeline.duration_seconds(),
                actors,
                transition: None,
            }]
        },
        BuildTarget::MultiScene(composition) => {
            let summary = composition.summary();
            summary
                .scenes
                .iter()
                .map(|(name, start, duration, _)| {
                    let mut actors = composition
                        .scenes
                        .get(name)
                        .map(|scene| {
                            scene
                                .timeline
                                .actor_labels()
                                .filter(|label| !label.starts_with("__"))
                                .map(str::to_string)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    actors.sort();
                    actors.dedup();
                    let transition = summary.edges.iter().find(|(from, _, _, _)| from == name).map(
                        |(_, to, id, duration_ms)| TransitionSummary {
                            to: to.clone(),
                            id: id.clone(),
                            duration_ms: *duration_ms,
                        },
                    );
                    SceneSummary {
                        name: name.clone(),
                        start_sec: *start,
                        duration_sec: *duration,
                        actors,
                        transition,
                    }
                })
                .collect()
        },
    }
}

fn extract_cue_summaries(target: &BuildTarget) -> Vec<CueSummary> {
    let mut cues = match target {
        BuildTarget::SingleScene(timeline) => timeline
            .named_cues()
            .map(|(name, time_sec)| CueSummary {
                name: name.to_string(),
                scene: None,
                time_sec,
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
                    out.push(CueSummary {
                        name: name.to_string(),
                        scene: Some(scene_name.clone()),
                        time_sec: animatix::time::add_seconds(start_s, local_s),
                    });
                }
            }
            out
        },
    };
    cues.sort_by(|a, b| {
        a.time_sec
            .total_cmp(&b.time_sec)
            .then_with(|| a.scene.cmp(&b.scene))
            .then_with(|| a.name.cmp(&b.name))
    });
    cues
}
