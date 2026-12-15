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

    /// Override the active colorscheme (e.g. `paper`, `editorial-dark`).
    #[arg(long, value_name = "NAME")]
    colorscheme: Option<String>,

    /// Override the active theme (e.g. `studio`, `paper`, `chalk`, `blueprint`).
    #[arg(long, value_name = "NAME")]
    theme: Option<String>,

    /// Override the active appearance (`dark`, `light`, `auto`).
    #[arg(long, value_name = "MODE")]
    appearance: Option<String>,
}

impl SetArgs {
    pub fn theme(&self) -> Option<&str> {
        self.theme.as_deref()
    }

    pub fn overrides(self) -> Vec<(String, String)> {
        let mut overrides = self.set;
        if let Some(locale) = self.locale {
            overrides.push(("locale".into(), format!("{locale:?}")));
        }
        if let Some(colorscheme) = self.colorscheme {
            overrides.push(("colorscheme".into(), format!("{colorscheme:?}")));
        }
        if let Some(theme) = self.theme {
            overrides.push(("theme".into(), format!("{theme:?}")));
        }
        if let Some(appearance) = self.appearance {
            overrides.push(("appearance".into(), format!("{appearance:?}")));
        }
        overrides
    }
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
    let (mut raw, program) = animatix::resource_paths::load(graph, input, None, None)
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
    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &namespaces,
        Some(input),
        animatix::timeline::BuildOptions::default()
            .with_asset_cache(animatix_render::video_assets::native_asset_cache())
            .with_defines(defines)
            .with_function_context(&function_context)
            .with_expanded(&expanded),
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
