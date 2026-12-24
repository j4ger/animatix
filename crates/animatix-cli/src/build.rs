use std::path::Path;

use animatix::composition::BuildTarget;
use animatix_syntax::diagnostics::{Diagnostic, format_diagnostic};
use animatix_syntax::module::ModuleGraph;
use tracing::{error, warn};

#[derive(clap::Args, Debug, Clone)]
pub struct SetArgs {
    /// Override a build-time variable: `--set NAME=VALUE` (repeatable).
    ///
    /// The value is parsed as an Animatix expression, so a template's own
    /// `let` is a default and the command line wins.
    #[arg(long = "set", value_parser = parse_set_pair)]
    set: Vec<(String, String)>,

    /// Select the document language for FluentResources.
    #[arg(long, value_name = "LANGUAGE")]
    locale: Option<String>,

    /// Override the active theme (built-in: `studio`, `paper`, `chalk`, `blueprint`; or a custom theme).
    #[arg(long, value_name = "NAME")]
    theme: Option<String>,

    /// Override the active appearance (`dark`, `light`, `auto`).
    #[arg(long, value_name = "MODE")]
    appearance: Option<String>,

    /// Override logical canvas dimensions (`WxH` or `W,H`, e.g. `1080x1920`).
    #[arg(long, value_name = "WxH", value_parser = parse_canvas_arg)]
    canvas: Option<(u32, u32)>,
}

impl SetArgs {
    pub fn theme(&self) -> Option<&str> {
        self.theme.as_deref()
    }

    pub fn appearance(&self) -> Option<&str> {
        self.appearance.as_deref()
    }

    pub fn canvas(&self) -> Option<(u32, u32)> {
        self.canvas
    }

    pub fn overrides(self) -> Vec<(String, String)> {
        let mut overrides = self.set;
        if let Some(locale) = self.locale {
            overrides.push(("locale".into(), format!("{locale:?}")));
        }
        if let Some(theme) = self.theme {
            overrides.push(("theme".into(), format!("{theme:?}")));
        }
        if let Some(appearance) = self.appearance {
            overrides.push(("appearance".into(), appearance));
        }
        if let Some((w, h)) = self.canvas {
            overrides.push((CANVAS_DEFINE_KEY.into(), format!("{w}x{h}")));
        }
        overrides
    }
}

/// Internal define key carrying `--canvas WxH` through existing `defines` slices.
const CANVAS_DEFINE_KEY: &str = "__canvas";

/// Parse `--canvas` values formatted as `WxH`, `WXH`, or `W,H` with positive integer dimensions.
pub fn parse_canvas_arg(raw: &str) -> Result<(u32, u32), String> {
    let trimmed = raw.trim();
    let (w_str, h_str) = trimmed
        .split_once(['x', 'X', ','])
        .ok_or_else(|| format!("expected WxH or W,H, got '{raw}'"))?;
    let w = w_str
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|&v| v > 0)
        .ok_or_else(|| format!("canvas width must be a positive integer, got '{w_str}'"))?;
    let h = h_str
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|&v| v > 0)
        .ok_or_else(|| format!("canvas height must be a positive integer, got '{h_str}'"))?;
    Ok((w, h))
}

type SplitDefines = (Vec<(String, String)>, Option<(u32, u32)>);

/// Extract the internal `__canvas` override from `defines` without leaking it into user scope.
fn split_canvas_override(defines: &[(String, String)]) -> Result<SplitDefines, String> {
    let mut filtered = Vec::with_capacity(defines.len());
    let mut canvas = None;
    for (name, value) in defines {
        if name == CANVAS_DEFINE_KEY {
            canvas = Some(parse_canvas_arg(value)?);
        } else {
            filtered.push((name.clone(), value.clone()));
        }
    }
    Ok((filtered, canvas))
}

/// Split a `--set NAME=VALUE` argument on the first `=`.
pub fn parse_set_pair(raw: &str) -> Result<(String, String), String> {
    let (name, value) =
        raw.split_once('=').ok_or_else(|| format!("expected NAME=VALUE, got '{raw}'"))?;
    Ok((name.trim().to_string(), value.trim().to_string()))
}

/// Loads an Animatix program from disk, expands components, and builds the
/// appropriate target (single-scene `Timeline` or multi-scene `Composition`).
/// Prints build diagnostics and exits on load failure.
pub fn load_and_build(
    input: &Path,
    defines: &[(String, String)],
) -> (BuildTarget, Vec<Diagnostic>) {
    load_and_build_with_policy(input, defines, false)
}

/// Deliverables must come from a clean build, never a recovered partial timeline.
pub fn load_and_build_for_export(input: &Path, defines: &[(String, String)]) -> BuildTarget {
    load_and_build_with_policy(input, defines, true).0
}

/// Deliverables build that also returns the populated [`ModuleGraph`] so incremental
/// chapter assembly can reuse it without loading and building the scene twice.
pub fn load_and_build_for_export_with_graph(
    input: &Path,
    defines: &[(String, String)],
) -> (BuildTarget, ModuleGraph) {
    let mut graph = ModuleGraph::new();
    match try_load_and_build_in(&mut graph, input, defines) {
        Ok((target, diagnostics)) => {
            print_build_diagnostics(&diagnostics);
            if diagnostics.iter().any(|diagnostic| diagnostic.is_error()) {
                std::process::exit(1);
            }
            (target, graph)
        },
        Err(e) => {
            error!("{e}");
            std::process::exit(1);
        },
    }
}

fn load_and_build_with_policy(
    input: &Path,
    defines: &[(String, String)],
    strict: bool,
) -> (BuildTarget, Vec<Diagnostic>) {
    match try_load_and_build(input, defines) {
        Ok((target, diagnostics)) => {
            print_build_diagnostics(&diagnostics);
            if diagnostics.iter().any(|diagnostic| {
                diagnostic.is_error()
                    && (strict
                        || matches!(
                            diagnostic.code,
                            animatix_syntax::diagnostics::DiagnosticCode::InvalidConfigValue
                                | animatix_syntax::diagnostics::DiagnosticCode::VideoClipFailure
                        ))
            }) {
                std::process::exit(1);
            }
            (target, diagnostics)
        },
        Err(e) => {
            error!("{e}");
            std::process::exit(1);
        },
    }
}

/// Fallible variant of [`load_and_build`] for commands that own their exit
/// codes (`review` maps load failures to exit 2). Does not print diagnostics;
/// callers decide whether to surface them.
pub fn try_load_and_build(
    input: &Path,
    defines: &[(String, String)],
) -> Result<(BuildTarget, Vec<Diagnostic>), String> {
    try_load_and_build_in(&mut ModuleGraph::new(), input, defines)
}

pub fn try_load_and_build_in(
    graph: &mut ModuleGraph,
    input: &Path,
    defines: &[(String, String)],
) -> Result<(BuildTarget, Vec<Diagnostic>), String> {
    try_load_and_build_in_with_source(graph, input, None, defines)
}

pub fn try_load_and_build_in_with_source(
    graph: &mut ModuleGraph,
    input: &Path,
    source_override: Option<&str>,
    defines: &[(String, String)],
) -> Result<(BuildTarget, Vec<Diagnostic>), String> {
    let (mut raw, program) = animatix::resource_paths::load(graph, input, source_override, None)
        .map_err(|e| format!("Error: {e}"))?;
    let (expanded, namespaces, function_context, type_diagnostics) = {
        let diagnostics = raw.typecheck();
        let expanded = program.expand_components().map_err(|error| {
            diagnostics
                .iter()
                .chain(error.diagnostics.iter())
                .map(format_diagnostic)
                .collect::<Vec<_>>()
                .join("\n")
        })?;
        (expanded, program.namespaces, program.function_context, diagnostics)
    };

    if type_diagnostics.iter().any(Diagnostic::is_error) {
        return Ok((
            BuildTarget::SingleScene(animatix::timeline::Timeline::new()),
            type_diagnostics,
        ));
    }
    let (raw_themes, load_warnings) = animatix_analyzer::themes::load_theme_catalog(Some(input));
    for warning in &load_warnings {
        warn!(
            "Theme config warning ({}): {}",
            warning
                .path
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "<theme>".into()),
            warning.message
        );
    }
    let (theme_catalog, resolve_warnings) = animatix::timeline::ThemeCatalog::from_raw(&raw_themes);
    for warning in &resolve_warnings {
        warn!(
            "Theme resolution warning ({}): {}",
            warning
                .path
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "<theme>".into()),
            warning.message
        );
    }
    let (filtered_defines, canvas_override) = split_canvas_override(defines)?;
    let mut build_options = animatix::timeline::BuildOptions::default()
        .with_asset_cache(animatix_render::video_assets::native_asset_cache())
        .with_defines(&filtered_defines)
        .with_function_context(&function_context)
        .with_expanded(&expanded);
    if !theme_catalog.is_empty() {
        build_options = build_options.with_theme_catalog(std::sync::Arc::new(theme_catalog));
    }
    if let Some(canvas) = canvas_override {
        build_options = build_options.with_canvas_override(canvas);
    }
    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &namespaces,
        Some(input),
        build_options,
    );
    let mut all_diagnostics = type_diagnostics;
    all_diagnostics.extend(report.diagnostics);
    Ok((report.output, all_diagnostics))
}

pub fn print_build_diagnostics(diagnostics: &[Diagnostic]) {
    for diagnostic in diagnostics {
        let formatted = format_diagnostic(diagnostic);
        if diagnostic.is_error() {
            error!("{}", formatted);
        } else {
            warn!("{}", formatted);
        }
    }
}
