//! Diagnostic collection from parse errors and semantic checks.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use animatix_core::callable::{CallableDescriptor, CallableType};
use animatix_syntax::ast::*;
use animatix_syntax::parser::ParseError;
use animatix_syntax::token::{Token, TokenKind};
use animatix_syntax::visit::AstVisitor;

use crate::symbol_table::SymbolTable;

/// A diagnostic message (error, warning, etc.).
#[derive(Debug, Clone)]
pub struct Diagnostic {
    /// The severity level of this diagnostic.
    pub severity: DiagnosticSeverity,
    /// The 0-based line number where the issue starts.
    pub line: usize,
    /// The 0-based column number where the issue starts.
    pub col: usize,
    /// The 0-based line number where the issue ends.
    pub end_line: usize,
    /// The 0-based column number where the issue ends.
    pub end_col: usize,
    /// A human-readable description of the issue.
    pub message: String,
    /// An optional error code for categorisation.
    pub code: Option<std::sync::Arc<str>>,
    /// Subject identifier (e.g. missing label, unknown callable, unused
    /// declaration). Consumers must not parse the display message.
    pub subject: Option<std::sync::Arc<str>>,
}

/// The severity of a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    /// An error that will prevent correct rendering.
    Error,
    /// A warning about a potential issue.
    Warning,
    /// An informative message.
    Info,
    /// A helpful suggestion or hint.
    Hint,
}

impl Diagnostic {
    /// Returns true if this diagnostic is an error.
    pub fn is_error(&self) -> bool {
        self.severity == DiagnosticSeverity::Error
    }

    /// Returns true if this diagnostic is a warning.
    pub fn is_warning(&self) -> bool {
        self.severity == DiagnosticSeverity::Warning
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let severity = match self.severity {
            DiagnosticSeverity::Error => "error",
            DiagnosticSeverity::Warning => "warning",
            DiagnosticSeverity::Info => "info",
            DiagnosticSeverity::Hint => "hint",
        };
        let code = self.code.as_deref().unwrap_or("");
        write!(f, "{}:{}:{}: {}: {}", self.line + 1, self.col + 1, severity, code, self.message)
    }
}

/// Lint configuration for suppressing specific diagnostics.
#[derive(Debug, Default, Clone)]
pub struct LintConfig {
    /// Diagnostic codes to suppress (e.g., "unused-label", "unknown-property").
    pub disabled: HashSet<String>,
    /// Whether to disable all warnings.
    pub disable_all_warnings: bool,
}

impl LintConfig {
    /// Stable cache key. Sort disabled codes so HashSet order cannot change it.
    pub fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};

        let mut codes: Vec<&str> = self.disabled.iter().map(String::as_str).collect();
        codes.sort_unstable();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        codes.hash(&mut hasher);
        self.disable_all_warnings.hash(&mut hasher);
        hasher.finish()
    }

    /// Parse lint config from inline comments in the source.
    /// Looks for `// lint-disable: code1, code2` and `// lint-disable-all-warnings`.
    pub fn from_source(source: &str) -> Self {
        let mut config = Self::default();
        for line in source.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("// lint-disable:") {
                for code in rest.split(',') {
                    let code = code.trim().to_lowercase();
                    if !code.is_empty() {
                        config.disabled.insert(code);
                    }
                }
            } else if trimmed == "// lint-disable-all-warnings" {
                config.disable_all_warnings = true;
            }
        }
        config
    }

    /// Derive lint config directly from comment tokens without rescanning all
    /// lines of `source`. Matches [`Self::from_source`] semantics: only
    /// standalone comment lines (`// lint-disable: ...` or
    /// `// lint-disable-all-warnings`) are honored.
    pub fn from_tokens(tokens: &[Token], source: &str) -> Self {
        let mut config = Self::default();
        for token in tokens {
            let TokenKind::Comment(text) = &token.kind else {
                continue;
            };
            // Match `from_source`'s line-trimmed check: nothing non-whitespace
            // may precede the `//` on its line.
            let line_start = source[..token.span.start].rfind('\n').map_or(0, |pos| pos + 1);
            if !source[line_start..token.span.start].bytes().all(|b| b.is_ascii_whitespace()) {
                continue;
            }
            let trimmed_end = text.trim_end();
            if let Some(rest) = trimmed_end.strip_prefix(" lint-disable:") {
                for code in rest.split(',') {
                    let code = code.trim().to_lowercase();
                    if !code.is_empty() {
                        config.disabled.insert(code);
                    }
                }
            } else if trimmed_end == " lint-disable-all-warnings" {
                config.disable_all_warnings = true;
            }
        }
        config
    }

    /// Load lint config from an `.amx.toml` file.
    pub fn from_file(path: &std::path::Path) -> Self {
        let Ok(content) = std::fs::read_to_string(path) else {
            return Self::default();
        };

        #[derive(serde::Deserialize)]
        struct LintFile {
            lint: Option<LintSection>,
        }

        #[derive(serde::Deserialize)]
        struct LintSection {
            disabled: Option<Vec<String>>,
            disable_all_warnings: Option<bool>,
        }

        match toml::from_str::<LintFile>(&content) {
            Ok(file) => {
                let mut config = Self::default();
                if let Some(lint) = file.lint {
                    if let Some(codes) = lint.disabled {
                        config.disabled = codes.into_iter().map(|c| c.to_lowercase()).collect();
                    }
                    config.disable_all_warnings = lint.disable_all_warnings.unwrap_or(false);
                }
                config
            },
            Err(_) => Self::default(),
        }
    }

    /// Merge another config into this one (combines disabled codes).
    pub fn merge(&mut self, other: &LintConfig) {
        self.disabled.extend(other.disabled.iter().cloned());
        if other.disable_all_warnings {
            self.disable_all_warnings = true;
        }
    }

    /// Check if a diagnostic code is disabled.
    pub fn is_disabled(&self, code: &str) -> bool {
        self.disabled.contains(code)
    }
}

/// Collect all diagnostics from the source.
pub fn collect_diagnostics(
    source: &str,
    parse_errors: &[ParseError],
    symbols: &SymbolTable,
    ast: Option<&[Stmt]>,
    tokens: &[animatix_syntax::token::Token],
) -> Vec<Diagnostic> {
    collect_diagnostics_with_config(
        source,
        parse_errors,
        symbols,
        ast,
        tokens,
        &LintConfig::default(),
    )
}

/// Collect all diagnostics from the source with lint configuration.
pub fn collect_diagnostics_with_config(
    source: &str,
    parse_errors: &[ParseError],
    symbols: &SymbolTable,
    ast: Option<&[Stmt]>,
    tokens: &[animatix_syntax::token::Token],
    config: &LintConfig,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();

    for error in parse_errors {
        let end_span = Span::from_range(source, error.span.clone());
        let code = match &error.presentation {
            Some(animatix_syntax::diagnostics::ParsePresentation::Rule { id, .. })
                if id == "diagnostic-parse-bracket-list" =>
            {
                "bracket-list-literal"
            },
            Some(animatix_syntax::diagnostics::ParsePresentation::Rule { id, .. })
                if id == "diagnostic-parse-array-slice" =>
            {
                "array-slice-syntax"
            },
            _ => "parse-error",
        };
        diagnostics.push(Diagnostic {
            severity: DiagnosticSeverity::Error,
            line: error.line.saturating_sub(1),
            col: error.column.saturating_sub(1),
            end_line: end_span.end_line.saturating_sub(1),
            end_col: end_span.end_col.saturating_sub(1),
            message: error.message.clone(),
            // One stable code so `lint-disable: parse-error` works regardless
            // of how many errors a file has.
            code: Some(code.into()),
            subject: None,
        });
    }

    if let Some(stmts) = ast {
        let mut syntax_diagnostics =
            animatix_syntax::semantic_diagnostics::collect_semantic_diagnostics(
                stmts, symbols, tokens, source,
            );
        animatix_syntax::config_keys::configured_canvas_size(stmts, &mut syntax_diagnostics);
        for stmt in stmts {
            if let Stmt::Scene { name, config, .. } = stmt {
                syntax_diagnostics.extend(config.iter().filter_map(|property| {
                    animatix_syntax::config_keys::scene_canvas_diagnostic(property, name)
                }));
            }
        }
        let line_index = animatix_syntax::token::LineIndex::new(source);
        diagnostics.extend(
            syntax_diagnostics
                .into_iter()
                .map(|d| convert_syntax_diagnostic_with_index(source, &line_index, d)),
        );
        diagnostics.extend(collect_callable_diagnostics(
            stmts,
            symbols,
            source,
            tokens,
            &[],
            false,
        ));
    }

    // Recovery can re-read skipped tokens as statements (e.g. @@@ nope @@@
    // as a call to nope). Drop warnings on parse-error lines, never errors.
    let parse_error_lines: HashSet<usize> =
        diagnostics.iter().filter(|d| d.is_error()).map(|d| d.line).collect();
    if !parse_error_lines.is_empty() {
        diagnostics.retain(|d| {
            d.is_error()
                || d.severity == DiagnosticSeverity::Error
                || !parse_error_lines.contains(&d.line)
        });
    }

    diagnostics.retain(|d| {
        if d.severity == DiagnosticSeverity::Error {
            return true;
        }
        if config.disable_all_warnings && d.severity == DiagnosticSeverity::Warning {
            return false;
        }
        if let Some(code) = &d.code
            && config.is_disabled(code)
        {
            return false;
        }
        true
    });

    diagnostics
}

/// Validate callable names and explicit actor targets in expression calls.
/// The standard catalogue supplies built-in signatures; the caller may add
/// plugin descriptors when it has a manifest.
pub(crate) fn collect_callable_diagnostics(
    stmts: &[Stmt],
    symbols: &SymbolTable,
    source: &str,
    tokens: &[Token],
    extensions: &[CallableDescriptor],
    extensions_only: bool,
) -> Vec<Diagnostic> {
    let mut actor_params = HashSet::new();
    animatix_syntax::walk::walk_stmts(stmts, &mut |stmt| {
        if let Stmt::FnDecl { params, .. } = stmt {
            for param in params {
                if matches!(param.param_type.as_ref(), Some(TypeAnnotation::Actor)) {
                    actor_params.insert(param.name.clone());
                }
            }
        }
    });
    let mut visitor = CallableDiagnosticVisitor {
        symbols,
        source,
        tokens,
        extensions,
        extensions_only,
        actor_params,
        closure_params: Vec::new(),
        diagnostics: Vec::new(),
        reported: HashSet::new(),
    };
    for stmt in stmts {
        visitor.visit_stmt(stmt);
    }
    visitor.diagnostics
}

static STANDARD_CALLABLES_BY_NAME: LazyLock<HashMap<&'static str, &'static CallableDescriptor>> =
    LazyLock::new(|| {
        animatix_core::builtins::callable::callables()
            .iter()
            .map(|callable| (callable.name.as_str(), callable))
            .collect()
    });

struct CallableDiagnosticVisitor<'a> {
    symbols: &'a SymbolTable,
    source: &'a str,
    tokens: &'a [Token],
    extensions: &'a [CallableDescriptor],
    extensions_only: bool,
    actor_params: HashSet<String>,
    closure_params: Vec<String>,
    diagnostics: Vec<Diagnostic>,
    reported: HashSet<(String, usize)>,
}

impl CallableDiagnosticVisitor<'_> {
    fn visit_call(&mut self, callee: &Expr, args: &[CallArgument]) {
        let Some(name) = callee.callable_name() else {
            return;
        };
        if self.extensions_only {
            if let Some(descriptor) = self.extensions.iter().find(|c| c.qualified_name() == name) {
                let (persistence, actor_params) = actor_call_info(descriptor);
                self.check_actor_arguments(&name, persistence, &actor_params, args);
            }
            return;
        }
        let callable = self.callable(&name).map(actor_call_info);
        if !matches!(callee, Expr::Field(..))
            && callable.is_none()
            && !self.symbols.has_function(&name)
            && !self.symbols.labels.contains_key(&name)
            && self.symbols.resolve_namespaced_function(&name).is_none()
        {
            self.report_unknown_callable(&name);
        }
        let Some(descriptor) = callable else {
            return;
        };
        self.check_actor_arguments(&name, descriptor.0, &descriptor.1, args);
    }

    fn callable(&self, name: &str) -> Option<&CallableDescriptor> {
        STANDARD_CALLABLES_BY_NAME
            .get(name.strip_prefix("std::").unwrap_or(name))
            .copied()
            .or_else(|| self.extensions.iter().find(|callable| callable.qualified_name() == name))
    }

    fn report_unknown_callable(&mut self, name: &str) {
        let short_name = name.rsplit("::").next().unwrap_or(name);
        let Some((index, token)) = self.tokens.iter().enumerate().find(|(index, token)| {
            matches!(&token.kind, TokenKind::Ident(token_name) if token_name == short_name)
                && self.tokens.get(index + 1).is_some_and(|next| next.kind == TokenKind::LParen)
        }) else {
            return;
        };
        if !self.reported.insert((name.to_string(), token.span.start)) {
            return;
        }
        let (line, col) = animatix_syntax::token::byte_to_line_col(self.source, token.span.start);
        let (end_line, end_col) =
            animatix_syntax::token::byte_to_line_col(self.source, token.span.end);
        self.diagnostics.push(Diagnostic {
            severity: DiagnosticSeverity::Warning,
            line,
            col,
            end_line,
            end_col,
            message: format!("Unknown callable '{name}'"),
            code: Some("unknown-callable".into()),
            subject: Some(name.to_string().into()),
        });
        let _ = index;
    }

    fn check_actor_arguments(
        &mut self,
        name: &str,
        persistence: bool,
        actor_params: &[(usize, String)],
        args: &[CallArgument],
    ) {
        for (param_index, param_name) in actor_params {
            let argument = args
                .iter()
                .find(|arg| arg.name.as_deref() == Some(param_name.as_str()))
                .or_else(|| args.iter().filter(|arg| arg.name.is_none()).nth(*param_index));
            let Some(argument) = argument else { continue };
            let mut roots = Vec::new();
            actor_roots(&argument.value, &mut roots);
            for root in roots {
                let is_camera = root == "camera" && persistence;
                if is_camera
                    || root == "self"
                    || self.actor_params.contains(root)
                    || self.closure_params.iter().any(|param| param == root)
                    || self.symbols.labels.contains_key(root)
                    || self.symbols.array_labels.contains(root)
                {
                    continue;
                }
                let span = argument.byte_span.unwrap_or_default();
                let location = Span::from_byte_span(self.source, span);
                let code = "undefined-label";
                if !self.reported.insert((format!("{name}:{root}"), span.start)) {
                    continue;
                }
                self.diagnostics.push(Diagnostic {
                    severity: DiagnosticSeverity::Warning,
                    line: location.start_line.saturating_sub(1),
                    col: location.start_col.saturating_sub(1),
                    end_line: location.end_line.saturating_sub(1),
                    end_col: location.end_col.saturating_sub(1),
                    message: format!("Undefined label: {root}"),
                    code: Some(code.into()),
                    subject: Some(root.into()),
                });
            }
        }
    }
}

impl<'ast> AstVisitor<'ast> for CallableDiagnosticVisitor<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        if let Expr::Closure(params, body) = expr {
            let outer = self.closure_params.len();
            self.closure_params.extend(params.iter().cloned());
            self.visit_expr(body);
            self.closure_params.truncate(outer);
            return;
        }
        if let Expr::Call(callee, args) = expr {
            self.visit_call(callee, args);
        }
        animatix_syntax::visit::walk_expr(self, expr);
    }
}

fn callable_accepts_actor_or_list(ty: &CallableType) -> bool {
    match ty {
        CallableType::Actor => true,
        CallableType::List(inner) => **inner == CallableType::Actor,
        CallableType::Union(variants) => variants.iter().any(callable_accepts_actor_or_list),
        _ => false, // Non-actor types are not validated as actor arguments.
    }
}

fn actor_call_info(descriptor: &CallableDescriptor) -> (bool, Vec<(usize, String)>) {
    let persistence = matches!(descriptor.name.as_str(), "persist" | "remove");
    let actor_params = descriptor
        .params
        .iter()
        .enumerate()
        .filter(|(_, param)| callable_accepts_actor_or_list(&param.ty))
        .map(|(index, param)| (index, param.name.clone()))
        .collect();
    (persistence, actor_params)
}

fn actor_roots<'a>(expr: &'a Expr, roots: &mut Vec<&'a str>) {
    match expr {
        Expr::Ident(name) => roots.push(name),
        Expr::Path(parts) | Expr::QualifiedPath(parts) => {
            if let Some(root) = parts.first() {
                roots.push(root);
            }
        },
        Expr::Index(base, _) | Expr::Field(base, _) => actor_roots(base, roots),
        Expr::List(items) => {
            for item in items {
                actor_roots(item, roots);
            }
        },
        _ => {},
    }
}

/// The sole syntax-to-analyzer boundary (1-based to 0-based). Prefer
/// resolving byte spans against `source`, since type diagnostics may have
/// only a `value_span` and no line information.
pub(crate) fn convert_syntax_diagnostic(
    source: &str,
    d: animatix_syntax::diagnostics::Diagnostic,
) -> Diagnostic {
    let index = animatix_syntax::token::LineIndex::new(source);
    convert_syntax_diagnostic_with_index(source, &index, d)
}

pub(crate) fn convert_syntax_diagnostic_with_index(
    source: &str,
    index: &animatix_syntax::token::LineIndex<'_>,
    d: animatix_syntax::diagnostics::Diagnostic,
) -> Diagnostic {
    let severity = match d.severity {
        animatix_syntax::diagnostics::DiagnosticSeverity::Error => DiagnosticSeverity::Error,
        animatix_syntax::diagnostics::DiagnosticSeverity::Warning => DiagnosticSeverity::Warning,
        animatix_syntax::diagnostics::DiagnosticSeverity::Info => DiagnosticSeverity::Info,
        animatix_syntax::diagnostics::DiagnosticSeverity::Hint => DiagnosticSeverity::Hint,
    };
    let (line, col, end_line, end_col) = match &d.location.span {
        // A span that runs past the end of `source` is stale (the file was
        // edited); fall back to the recorded line/column rather than panicking.
        Some(span) if span.end <= source.len() => {
            let (line, col) = index.byte_to_line_col(span.start);
            let (end_line, end_col) = index.byte_to_line_col(span.end);
            (line, col, end_line, end_col)
        },
        _ => {
            let line = d.location.line.unwrap_or(1).saturating_sub(1);
            let col = d.location.column.unwrap_or(1).saturating_sub(1);
            let end_line = d.location.end_line.map(|v| v.saturating_sub(1)).unwrap_or(line);
            let end_col = d.location.end_col.map(|v| v.saturating_sub(1)).unwrap_or(col + 1);
            (line, col, end_line, end_col)
        },
    };
    Diagnostic {
        severity,
        line,
        col,
        end_line,
        end_col,
        message: d.message,
        code: Some(d.code.to_string().into()),
        subject: d.location.subject.map(std::sync::Arc::from),
    }
}

#[cfg(test)]
mod tests;
