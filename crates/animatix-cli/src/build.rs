#[cfg(test)]
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;

use animatix::composition::BuildTarget;
use animatix_syntax::diagnostics::{Diagnostic, format_diagnostic};
use animatix_syntax::module::ModuleGraph;
use tracing::{error, warn};

/// Typed build-time overrides collected from CLI flags (`--set`, `--vars-file`,
/// `--inputs`, `--locale`, `--theme`, `--appearance`, `--canvas`) without
/// smuggling internal sentinel keys through `defines`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BuildOverrides {
    /// Expression-valued `--set NAME=EXPR` and `--vars-file` pairs (`--set` wins).
    pub defines: Vec<(String, String)>,
    /// Structured JSON-backed values from `--inputs` or non-literal `--vars-file` entries.
    pub input_values: BTreeMap<String, animatix::timeline::Value>,
    /// Explicit logical canvas override (`--canvas WxH` or preset orientation reflow).
    pub canvas: Option<(u32, u32)>,
}

impl BuildOverrides {
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn from_defines(defines: Vec<(String, String)>) -> Self {
        Self {
            defines,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_canvas(mut self, canvas: (u32, u32)) -> Self {
        self.canvas = Some(canvas);
        self
    }

    /// Overlay structured input values that take precedence over earlier `defines`
    /// (for example per-row `animatix render --data` overrides).
    #[must_use]
    pub fn with_input_values(
        mut self,
        values: BTreeMap<String, animatix::timeline::Value>,
    ) -> Self {
        for (key, val) in values {
            self.defines.retain(|(existing, _)| existing != &key);
            self.input_values.insert(key, val);
        }
        self
    }

    /// Apply all typed overrides (`defines`, `input_values`, and `canvas`) onto [`animatix::timeline::BuildOptions`].
    #[must_use]
    pub fn apply_to_build_options<'a>(
        &'a self,
        mut options: animatix::timeline::BuildOptions<'a>,
    ) -> animatix::timeline::BuildOptions<'a> {
        options = options.with_defines(&self.defines);
        if !self.input_values.is_empty() {
            options = options.with_input_values(&self.input_values);
        }
        if let Some(canvas) = self.canvas {
            options = options.with_canvas_override(canvas);
        }
        options
    }

    /// Deterministic JSON representation for incremental chapter cache keys.
    #[must_use]
    pub fn canonical_hash_value(&self) -> serde_json::Value {
        let inputs: BTreeMap<&str, serde_json::Value> = self
            .input_values
            .iter()
            .map(|(k, v)| {
                let j = animatix::timeline::input_schema::value_to_json(v)
                    .unwrap_or_else(|| serde_json::Value::String(format!("{v:?}")));
                (k.as_str(), j)
            })
            .collect();
        serde_json::json!({
            "defines": self.defines,
            "inputs": inputs,
            "canvas": self.canvas,
        })
    }
}

#[derive(clap::Args, Debug, Clone)]
pub struct SetArgs {
    /// Override a build-time variable: `--set NAME=VALUE` (repeatable).
    ///
    /// The value is parsed as an Animatix expression, so a template's own
    /// `let` is a default and the command line wins.
    #[arg(long = "set", value_parser = parse_set_pair)]
    set: Vec<(String, String)>,

    /// Read build-time variable overrides from a JSON object file.
    ///
    /// Explicit `--set NAME=VALUE` flags take precedence over keys loaded from
    /// this file.
    #[arg(long = "vars-file", value_name = "PATH")]
    vars_file: Option<std::path::PathBuf>,

    /// Read typed work-level input overrides (`config { inputs: { ... } }`) from a JSON object file.
    ///
    /// Validated against the work's declared input schema (`num`, `int`, `bool`, `str`, `color`,
    /// `enum`, `vec2`, `vec3`, `list`, `object`). Explicit `--set NAME=VALUE` flags take precedence.
    #[arg(long = "inputs", value_name = "PATH")]
    inputs: Option<std::path::PathBuf>,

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

    pub fn try_overrides(self) -> Result<BuildOverrides, String> {
        let mut input_values = BTreeMap::new();
        let mut defines = match self.vars_file {
            Some(path) => load_vars_or_structured(&path, "--vars-file", &mut input_values)?,
            None => Vec::new(),
        };
        if let Some(path) = self.inputs {
            let map = load_inputs_json_map(&path, "--inputs")?;
            for (k, v) in map {
                let val = animatix::timeline::input_schema::json_to_untyped_value(&v)
                    .map_err(|e| format!("--inputs '{}': input '{k}': {e}", path.display()))?;
                defines.retain(|(existing, _)| existing != &k);
                input_values.insert(k, val);
            }
        }
        let mut push_define = |key: String, expr: String| {
            input_values.remove(&key);
            defines.push((key, expr));
        };
        for (k, v) in self.set {
            push_define(k, v);
        }
        if let Some(locale) = self.locale {
            push_define("locale".into(), format!("{locale:?}"));
        }
        if let Some(theme) = self.theme {
            push_define("theme".into(), format!("{theme:?}"));
        }
        if let Some(appearance) = self.appearance {
            push_define("appearance".into(), appearance);
        }
        Ok(BuildOverrides {
            defines,
            input_values,
            canvas: self.canvas,
        })
    }

    pub fn overrides(self) -> BuildOverrides {
        match self.try_overrides() {
            Ok(overrides) => overrides,
            Err(err) => {
                error!("{err}");
                std::process::exit(2);
            },
        }
    }
}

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

/// Read a JSON object file for `--inputs` and return its key/value map.
pub fn load_inputs_json_map(
    path: &Path,
    flag: &str,
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|err| format!("{flag} '{}': failed to read file: {err}", path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&content)
        .map_err(|err| format!("{flag} '{}': invalid JSON: {err}", path.display()))?;
    let serde_json::Value::Object(map) = value else {
        return Err(format!("{flag} '{}': expected a JSON object at the root", path.display()));
    };
    for (key, val) in &map {
        if val.is_null() {
            return Err(format!(
                "{flag} '{}': key '{key}': null is not supported as an Animatix input",
                path.display()
            ));
        }
    }
    Ok(map)
}

fn load_vars_or_structured(
    path: &Path,
    flag: &str,
    structured: &mut BTreeMap<String, animatix::timeline::Value>,
) -> Result<Vec<(String, String)>, String> {
    let map = load_inputs_json_map(path, flag)?;
    let mut pairs = Vec::with_capacity(map.len());
    for (key, val) in map {
        match json_value_to_amx_expr(&key, &val) {
            Ok(expr) => pairs.push((key, expr)),
            Err(_) if val.is_object() || val.is_string() || val.is_array() => {
                let parsed = animatix::timeline::input_schema::json_to_untyped_value(&val)
                    .map_err(|e| format!("{flag} '{}': key '{key}': {e}", path.display()))?;
                structured.insert(key, parsed);
            },
            Err(err) => return Err(format!("{flag} '{}': {err}", path.display())),
        }
    }
    Ok(pairs)
}

/// Split a `--set NAME=VALUE` argument on the first `=`.
pub fn parse_set_pair(raw: &str) -> Result<(String, String), String> {
    let (name, value) =
        raw.split_once('=').ok_or_else(|| format!("expected NAME=VALUE, got '{raw}'"))?;
    Ok((name.trim().to_string(), value.trim().to_string()))
}

/// Read a JSON object file and convert each key/value pair into an Animatix
/// `(NAME, EXPR)` build-time define.
pub fn load_vars_file(path: &Path) -> Result<Vec<(String, String)>, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|err| format!("--vars-file '{}': failed to read file: {err}", path.display()))?;
    parse_vars_json(&content, path)
}

/// Parse a JSON object string into Animatix `(NAME, EXPR)` build-time defines.
pub fn parse_vars_json(content: &str, path: &Path) -> Result<Vec<(String, String)>, String> {
    let value: serde_json::Value = serde_json::from_str(content)
        .map_err(|err| format!("--vars-file '{}': invalid JSON: {err}", path.display()))?;
    let serde_json::Value::Object(map) = value else {
        return Err(format!(
            "--vars-file '{}': expected a JSON object at the root",
            path.display()
        ));
    };
    let mut pairs = Vec::with_capacity(map.len());
    for (key, val) in map {
        let expr = json_value_to_amx_expr(&key, &val)
            .map_err(|err| format!("--vars-file '{}': {err}", path.display()))?;
        pairs.push((key, expr));
    }
    Ok(pairs)
}

fn json_value_to_amx_expr(key: &str, value: &serde_json::Value) -> Result<String, String> {
    match value {
        serde_json::Value::String(s) => json_string_to_amx_expr(key, s),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i.to_string())
            } else if let Some(u) = n.as_u64() {
                Ok(u.to_string())
            } else if let Some(f) = n.as_f64().filter(|f| f.is_finite()) {
                Ok(format!("{f}"))
            } else {
                Err(format!("key '{key}': number must be finite"))
            }
        },
        serde_json::Value::Bool(b) => Ok(b.to_string()),
        serde_json::Value::Array(items) => {
            let mut rendered = Vec::with_capacity(items.len());
            for item in items {
                rendered.push(json_value_to_amx_expr(key, item)?);
            }
            Ok(format!("{{{}}}", rendered.join(", ")))
        },
        serde_json::Value::Null => {
            Err(format!("key '{key}': null is not supported as an Animatix define expression"))
        },
        serde_json::Value::Object(_) => Err(format!(
            "key '{key}': nested JSON objects are not supported as Animatix define expressions; use separate top-level keys or arrays"
        )),
    }
}

/// Convert a JSON string to an Animatix string literal using the same safe
/// quoting rules as `animatix-web` (the lexer does not unescape backslashes).
fn json_string_to_amx_expr(key: &str, value: &str) -> Result<String, String> {
    let double = value.contains('"');
    let single = value.contains('\'');
    if value.contains('\\') {
        return Err(format!(
            "key '{key}': strings containing backslashes are not supported as Animatix define literals"
        ));
    }
    if double && single {
        return Err(format!(
            "key '{key}': strings containing both single and double quotes are not supported as Animatix define literals"
        ));
    }
    if value.chars().any(char::is_control) {
        return Err(format!(
            "key '{key}': strings containing control characters or newlines are not supported as Animatix define literals"
        ));
    }
    let quote = if double { '\'' } else { '"' };
    Ok(format!("{quote}{value}{quote}"))
}

/// Loads an Animatix program from disk, expands components, and builds the
/// appropriate target (single-scene `Timeline` or multi-scene `Composition`).
/// Prints build diagnostics and exits on load failure.
pub fn load_and_build(input: &Path, overrides: &BuildOverrides) -> (BuildTarget, Vec<Diagnostic>) {
    load_and_build_with_policy(input, overrides, false)
}

/// Deliverables must come from a clean build, never a recovered partial timeline.
pub fn load_and_build_for_export(input: &Path, overrides: &BuildOverrides) -> BuildTarget {
    load_and_build_with_policy(input, overrides, true).0
}

/// Deliverables build that also returns the populated [`ModuleGraph`] so incremental
/// chapter assembly can reuse it without loading and building the scene twice.
pub fn load_and_build_for_export_with_graph(
    input: &Path,
    overrides: &BuildOverrides,
) -> (BuildTarget, ModuleGraph) {
    let mut graph = ModuleGraph::new();
    match try_load_and_build_in(&mut graph, input, overrides) {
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
    overrides: &BuildOverrides,
    strict: bool,
) -> (BuildTarget, Vec<Diagnostic>) {
    match try_load_and_build(input, overrides) {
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
    overrides: &BuildOverrides,
) -> Result<(BuildTarget, Vec<Diagnostic>), String> {
    try_load_and_build_in(&mut ModuleGraph::new(), input, overrides)
}

pub fn try_load_and_build_in(
    graph: &mut ModuleGraph,
    input: &Path,
    overrides: &BuildOverrides,
) -> Result<(BuildTarget, Vec<Diagnostic>), String> {
    try_load_and_build_in_with_source(graph, input, None, overrides)
}

#[cfg(test)]
thread_local! {
    static THREAD_CLI_BUILD_COUNT: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_thread_cli_build_count() {
    THREAD_CLI_BUILD_COUNT.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn thread_cli_build_count() -> usize {
    THREAD_CLI_BUILD_COUNT.with(Cell::get)
}

pub fn try_load_and_build_in_with_source(
    graph: &mut ModuleGraph,
    input: &Path,
    source_override: Option<&str>,
    overrides: &BuildOverrides,
) -> Result<(BuildTarget, Vec<Diagnostic>), String> {
    #[cfg(test)]
    THREAD_CLI_BUILD_COUNT.with(|c| c.set(c.get() + 1));

    let (mut raw, mapped) = animatix::resource_paths::load(graph, input, source_override, None)
        .map_err(|e| format!("Error: {e}"))?;
    let (expanded, namespaces, function_context, type_diagnostics) = {
        let diagnostics = raw.typecheck();
        let program = mapped.unwrap_or(raw);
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
        Some(input),
        build_options,
    );
    let mut all_diagnostics = type_diagnostics;
    all_diagnostics.extend(report.diagnostics);
    Ok((report.output, all_diagnostics))
}

/// Pre-loaded, typechecked, component-expanded scene with theme catalog ready for
/// repeated in-memory builds (e.g. `animatix render --data`) without re-reading disk.
pub struct PreparedScene {
    pub input: std::path::PathBuf,
    pub graph: ModuleGraph,
    pub expanded: animatix_syntax::module::ExpandedProgram,
    pub namespaces: std::collections::HashMap<String, animatix_syntax::module::Namespace>,
    pub function_context: animatix_syntax::module::FunctionContext,
    pub type_diagnostics: Vec<Diagnostic>,
    pub theme_catalog: Option<std::sync::Arc<animatix::timeline::ThemeCatalog>>,
}

impl PreparedScene {
    /// Load from disk, typecheck, expand components, and load theme catalog once.
    pub fn load(input: &Path) -> Result<Self, String> {
        let mut graph = ModuleGraph::new();
        let (mut raw, mapped) = animatix::resource_paths::load(&mut graph, input, None, None)
            .map_err(|e| format!("Error: {e}"))?;
        let type_diagnostics = raw.typecheck();
        if type_diagnostics.iter().any(Diagnostic::is_error) {
            let rendered: Vec<String> = type_diagnostics.iter().map(format_diagnostic).collect();
            return Err(rendered.join("\n"));
        }
        let program = mapped.unwrap_or(raw);
        let expanded = program.expand_components().map_err(|error| {
            type_diagnostics
                .iter()
                .chain(error.diagnostics.iter())
                .map(format_diagnostic)
                .collect::<Vec<_>>()
                .join("\n")
        })?;
        let (raw_themes, load_warnings) =
            animatix_analyzer::themes::load_theme_catalog(Some(input));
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
        let (theme_catalog, resolve_warnings) =
            animatix::timeline::ThemeCatalog::from_raw(&raw_themes);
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
        let theme_catalog = (!theme_catalog.is_empty()).then(|| std::sync::Arc::new(theme_catalog));
        Ok(Self {
            input: input.to_path_buf(),
            graph,
            expanded,
            namespaces: program.namespaces,
            function_context: program.function_context,
            type_diagnostics,
            theme_catalog,
        })
    }

    /// Evaluate the prepared scene in memory with the given build overrides.
    pub fn build(&self, overrides: &BuildOverrides) -> (BuildTarget, Vec<Diagnostic>) {
        #[cfg(test)]
        THREAD_CLI_BUILD_COUNT.with(|c| c.set(c.get() + 1));

        let mut build_options = overrides.apply_to_build_options(
            animatix::timeline::BuildOptions::default()
                .with_asset_cache(animatix_render::video_assets::native_asset_cache())
                .with_function_context(&self.function_context)
                .with_expanded(&self.expanded),
        );
        if let Some(catalog) = &self.theme_catalog {
            build_options = build_options.with_theme_catalog(std::sync::Arc::clone(catalog));
        }
        let report = BuildTarget::build_with_options(
            &self.expanded.statements,
            &self.namespaces,
            Some(&self.input),
            build_options,
        );
        let mut all_diagnostics = self.type_diagnostics.clone();
        all_diagnostics.extend(report.diagnostics);
        (report.output, all_diagnostics)
    }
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
