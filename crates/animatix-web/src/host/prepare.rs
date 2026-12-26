//! Parse and close imports without building a timeline or acquiring a GPU.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use animatix_syntax::diagnostics::DiagnosticCode;
use animatix_syntax::module::{ModuleError, ModuleGraph, Namespace, SourceAccess};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::identity::{display_module_path, resolve_entry_identity, resolve_supplied_modules};
use crate::dto::DiagnosticDto;

/// An asset's canonical fetch URL is also its key in the prepared asset cache.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct AssetRequirement {
    pub id: String,
    pub url: String,
    pub kind: String,
}

/// Conservative text inputs used by the font catalog resolver.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct FontRequirements {
    /// The scene uses the same explicitly declared font set on every host.
    pub project_only: bool,
    pub text: String,
    pub families: Vec<String>,
    pub weights: Vec<f32>,
    pub styles: Vec<String>,
    pub dynamic: bool,
    /// Prepared transcript resources whose cues can be displayed by Captions.
    pub transcript_ids: Vec<String>,
}

/// Preparation diagnostics and dependencies; no GPU or font bytes are needed.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct AnalysisDto {
    pub ok: bool,
    pub diagnostics: Vec<DiagnosticDto>,
    pub missing_imports: Vec<String>,
    pub required_features: u32,
    pub fonts: FontRequirements,
    pub assets: Vec<AssetRequirement>,
}

pub(super) struct PreparedSyntax {
    pub entry_path: PathBuf,
    pub entry_headers: super::markers::EntryHeaders,
    pub expanded: animatix_syntax::module::ExpandedProgram,
    pub namespaces: HashMap<String, Namespace>,
    pub function_context: animatix_syntax::module::FunctionContext,
    diagnostics: Vec<DiagnosticDto>,
}

type PreparedSyntaxResult = Result<PreparedSyntax, Box<AnalysisDto>>;

thread_local! {
    // Syntax identity excludes vars/quality/fonts. A bounded source cache lets
    // slider updates reuse parsed/expanded ASTs while rechecking dependencies.
    static SYNTAX: RefCell<HashMap<[u8;32], Arc<PreparedSyntaxResult>>> = RefCell::new(HashMap::new());
}

/// Immutable source snapshot reused by every quality/font-aware build.
#[derive(Clone)]
pub struct PreparedProgram {
    pub(super) syntax: Arc<PreparedSyntaxResult>,
    pub(super) vars: Vec<(String, String)>,
    pub(super) input_values: std::collections::BTreeMap<String, animatix::timeline::Value>,
    pub analysis: AnalysisDto,
}

impl PreparedProgram {
    /// Attach direct typed work-level input overrides (structured arrays, objects, or strings).
    #[must_use]
    pub fn with_input_values(
        mut self,
        input_values: std::collections::BTreeMap<String, animatix::timeline::Value>,
    ) -> Self {
        self.input_values = input_values;
        self
    }
}

/// Prepare source, registered modules and overrides as one immutable operation.
pub fn prepare_document(
    source: &str,
    modules: &[(PathBuf, String)],
    vars: &[(String, String)],
    source_url: Option<&str>,
) -> PreparedProgram {
    prepare_document_with_inputs(
        source,
        modules,
        vars,
        &std::collections::BTreeMap::new(),
        source_url,
    )
}

/// Prepare source, registered modules, expression-text `vars`, and structured `input_values`.
pub fn prepare_document_with_inputs(
    source: &str,
    modules: &[(PathBuf, String)],
    vars: &[(String, String)],
    input_values: &std::collections::BTreeMap<String, animatix::timeline::Value>,
    source_url: Option<&str>,
) -> PreparedProgram {
    let key = syntax_key(source, modules, source_url);
    let cached = SYNTAX.with(|cache| cache.borrow().get(&key).cloned());
    let syntax = match cached {
        Some(syntax) => syntax,
        None => {
            // Cache failures too: no empty success sentinel or dropped errors.
            let syntax = Arc::new(prepare_syntax(source, modules, source_url));
            SYNTAX.with(|cache| {
                let mut cache = cache.borrow_mut();
                if cache.len() >= 32 {
                    cache.retain(|_, syntax| Arc::strong_count(syntax) > 1);
                }
                if cache.len() < 32 {
                    cache.insert(key, syntax.clone());
                }
            });
            syntax
        },
    };
    let success = match syntax.as_ref() {
        Ok(success) => success,
        Err(analysis) => {
            return PreparedProgram {
                syntax: syntax.clone(),
                vars: vars.to_vec(),
                input_values: input_values.clone(),
                analysis: analysis.as_ref().clone(),
            };
        },
    };
    let mut analysis = AnalysisDto {
        diagnostics: success.diagnostics.clone(),
        ..Default::default()
    };
    super::requirements::collect(
        &success.expanded,
        &success.namespaces,
        &success.function_context,
        vars,
        input_values,
        &mut analysis,
    );
    analysis.ok = !analysis.diagnostics.iter().any(|diagnostic| diagnostic.severity == "error");
    PreparedProgram {
        syntax,
        vars: vars.to_vec(),
        input_values: input_values.clone(),
        analysis,
    }
}

fn syntax_key(source: &str, modules: &[(PathBuf, String)], source_url: Option<&str>) -> [u8; 32] {
    let mut hash = Sha256::new();
    let mut feed = |text: &str| {
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text);
    };
    feed(source_url.unwrap_or(""));
    feed(source);
    let mut modules: Vec<_> = modules.iter().collect();
    modules.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, source) in modules {
        feed(&path.to_string_lossy());
        feed(source);
    }
    hash.finalize().into()
}

fn prepare_syntax(
    source: &str,
    modules: &[(PathBuf, String)],
    source_url: Option<&str>,
) -> PreparedSyntaxResult {
    let entry = resolve_entry_identity(source_url);
    let resolved_modules = resolve_supplied_modules(&entry, source, modules);
    let mut graph = graph(&entry, source, &resolved_modules);
    let mut analysis = AnalysisDto::default();
    let (mut raw, mapped) = if let Some(raw_url) = source_url {
        match url::Url::parse(raw_url) {
            Ok(url) => {
                let (raw, mapped) =
                    animatix::resource_paths::load(&mut graph, &entry, None, Some(&url)).map_err(
                        |error| load_module_error(&mut graph, &entry, error, &mut analysis),
                    )?;
                (raw, Some(mapped))
            },
            Err(url::ParseError::RelativeUrlWithoutBase) => {
                let raw = graph
                    .load_program(&entry)
                    .map_err(|error| load_module_error(&mut graph, &entry, error, &mut analysis))?;
                (raw, None)
            },
            Err(error) => {
                analysis.diagnostics.push(error_diagnostic(
                    "resource-url",
                    &error.to_string(),
                    None,
                ));
                return Err(Box::new(analysis));
            },
        }
    } else {
        let raw = graph
            .load_program(&entry)
            .map_err(|error| load_module_error(&mut graph, &entry, error, &mut analysis))?;
        (raw, None)
    };
    analysis.diagnostics.extend(
        raw.typecheck()
            .iter()
            .map(|diagnostic| DiagnosticDto::from_diagnostic_for_entry(diagnostic, &entry)),
    );
    let program = mapped.unwrap_or(raw);
    let expanded = program.expand_components().map_err(|error| {
        analysis.diagnostics.extend(
            error
                .diagnostics
                .iter()
                .map(|diagnostic| DiagnosticDto::from_diagnostic_for_entry(diagnostic, &entry)),
        );
        Box::new(analysis.clone())
    })?;
    let function_context =
        expanded.expanded_function_context.clone().unwrap_or(program.function_context);
    let entry_headers =
        super::markers::EntryHeaders::collect(graph.file_ast(&entry).unwrap_or_default());
    Ok(PreparedSyntax {
        entry_path: entry,
        entry_headers,
        expanded,
        namespaces: program.namespaces,
        function_context,
        diagnostics: analysis.diagnostics,
    })
}

fn graph(entry: &Path, source: &str, modules: &[(PathBuf, String)]) -> ModuleGraph {
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.add_source(entry.to_path_buf(), source);
    for (path, text) in modules {
        graph.add_source(path.clone(), text.clone());
    }
    graph
}

fn load_module_error(
    graph: &mut ModuleGraph,
    entry: &Path,
    error: ModuleError,
    analysis: &mut AnalysisDto,
) -> Box<AnalysisDto> {
    if let ModuleError::FileNotFound(first_missing) = error {
        match graph.missing_imports(entry) {
            Ok(paths) if !paths.is_empty() => {
                for path in paths {
                    let display = display_module_path(entry, &path)
                        .unwrap_or_else(|| path.display().to_string());
                    analysis.diagnostics.push(error_diagnostic(
                        "module-error",
                        &format!("module not found: {display}"),
                        None,
                    ));
                    if !analysis.missing_imports.contains(&display) {
                        analysis.missing_imports.push(display);
                    }
                }
                return Box::new(analysis.clone());
            },
            Ok(_) => {
                return module_error(entry, ModuleError::FileNotFound(first_missing), analysis);
            },
            Err(other) => return module_error(entry, other, analysis),
        }
    }
    module_error(entry, error, analysis)
}

fn module_error(entry: &Path, error: ModuleError, analysis: &mut AnalysisDto) -> Box<AnalysisDto> {
    match error {
        ModuleError::FileNotFound(path) => {
            let display =
                display_module_path(entry, &path).unwrap_or_else(|| path.display().to_string());
            analysis.diagnostics.push(error_diagnostic(
                "module-error",
                &format!("module not found: {display}"),
                None,
            ));
            if !analysis.missing_imports.contains(&display) {
                analysis.missing_imports.push(display);
            }
        },
        ModuleError::ParseErrors(_) => {
            let diagnostics = error.to_diagnostics(None, None, DiagnosticCode::SourceLoadFailure);
            analysis.diagnostics.extend(
                diagnostics
                    .iter()
                    .map(|diagnostic| DiagnosticDto::from_diagnostic_for_entry(diagnostic, entry)),
            );
        },
        other => {
            analysis
                .diagnostics
                .push(error_diagnostic("module-error", &other.to_string(), None));
        },
    }
    Box::new(analysis.clone())
}

pub(super) fn error_diagnostic(code: &str, message: &str, subject: Option<&str>) -> DiagnosticDto {
    DiagnosticDto {
        end_line: None,
        end_column: None,
        scene: None,
        previous_declaration: None,
        localized: Vec::new(),
        severity: "error".to_string(),
        phase: "build",
        file: None,
        code: code.to_string(),
        message: message.to_string(),
        subject: subject.map(str::to_owned),
        line: None,
        column: None,
        span: None,
    }
}
