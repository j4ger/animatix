//! Diagnostic collection from parse errors and semantic checks.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use animatix_core::callable::{CallableDescriptor, CallableType};
use animatix_syntax::ast::*;
use animatix_syntax::parser::ParseError;
use animatix_syntax::token::{Token, TokenKind};
use animatix_syntax::visit::AstVisitor;

use crate::positions::LineStartsRef;
use crate::symbol_table::SymbolTable;

/// Closed registry of diagnostic codes emitted directly by `animatix-analyzer`.
///
/// Syntax and type-checker diagnostics carry their own canonical
/// `animatix_syntax::diagnostics::DiagnosticCode` strings. Keeping analyzer-side
/// codes in one exhaustive enum prevents typos in `// lint-disable` keys and
/// forces parse-error noise suppression to classify every new variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnalyzerDiagnosticCode {
    /// Generic parser error.
    ParseError,
    /// Bracket list literal where a parenthesized/canonical form is expected.
    BracketListLiteral,
    /// Unsupported array slice syntax.
    ArraySliceSyntax,
    /// Unterminated string literal detected during lexing.
    UnterminatedString,
    /// Call to an unregistered or out-of-scope callable.
    UnknownCallable,
    /// Reference to an undefined actor label in a callable target argument.
    UndefinedLabel,
    /// Duplicate label declared in the same lexical scope.
    DuplicateLabel,
    /// Import path that cannot be resolved on disk or in the workspace.
    UnresolvedImport,
    /// Identifier that does not resolve in lexical or imported scope.
    UnresolvedVariable,
}

impl AnalyzerDiagnosticCode {
    /// All analyzer-emitted diagnostic codes, used by sync/uniqueness tests.
    pub const ALL: &'static [Self] = &[
        Self::ParseError,
        Self::BracketListLiteral,
        Self::ArraySliceSyntax,
        Self::UnterminatedString,
        Self::UnknownCallable,
        Self::UndefinedLabel,
        Self::DuplicateLabel,
        Self::UnresolvedImport,
        Self::UnresolvedVariable,
    ];

    /// Stable kebab-case code string exposed to LSP clients and `// lint-disable`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParseError => "parse-error",
            Self::BracketListLiteral => "bracket-list-literal",
            Self::ArraySliceSyntax => "array-slice-syntax",
            Self::UnterminatedString => "unterminated-string",
            Self::UnknownCallable => "unknown-callable",
            Self::UndefinedLabel => "undefined-label",
            Self::DuplicateLabel => "duplicate-label",
            Self::UnresolvedImport => "unresolved-import",
            Self::UnresolvedVariable => "unresolved-variable",
        }
    }

    /// Parse a diagnostic code string into a known analyzer code.
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "parse-error" => Some(Self::ParseError),
            "bracket-list-literal" => Some(Self::BracketListLiteral),
            "array-slice-syntax" => Some(Self::ArraySliceSyntax),
            "unterminated-string" => Some(Self::UnterminatedString),
            "unknown-callable" => Some(Self::UnknownCallable),
            "undefined-label" => Some(Self::UndefinedLabel),
            "duplicate-label" => Some(Self::DuplicateLabel),
            "unresolved-import" => Some(Self::UnresolvedImport),
            "unresolved-variable" => Some(Self::UnresolvedVariable),
            _ => None,
        }
    }

    /// Whether this error originates from parser recovery and should suppress
    /// follow-on warnings on the same line.
    pub const fn suppresses_same_line_warnings(self) -> bool {
        match self {
            Self::ParseError | Self::BracketListLiteral | Self::ArraySliceSyntax => true,
            Self::UnterminatedString
            | Self::UnknownCallable
            | Self::UndefinedLabel
            | Self::DuplicateLabel
            | Self::UnresolvedImport
            | Self::UnresolvedVariable => false,
        }
    }
}

impl From<AnalyzerDiagnosticCode> for std::sync::Arc<str> {
    fn from(code: AnalyzerDiagnosticCode) -> Self {
        std::sync::Arc::from(code.as_str())
    }
}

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

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        if self.disabled.is_empty() {
            let empty: &[&str] = &[];
            empty.hash(&mut hasher);
        } else {
            let mut codes: Vec<&str> = self.disabled.iter().map(String::as_str).collect();
            codes.sort_unstable();
            codes.hash(&mut hasher);
        }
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
    let line_starts = animatix_syntax::token::LineIndex::compute_line_starts(source);
    collect_diagnostics_with_line_starts(
        source,
        LineStartsRef::new(source, &line_starts),
        parse_errors,
        symbols,
        ast,
        tokens,
        config,
    )
}

pub(crate) fn collect_diagnostics_with_line_starts(
    source: &str,
    line_index: LineStartsRef<'_>,
    parse_errors: &[ParseError],
    symbols: &SymbolTable,
    ast: Option<&[Stmt]>,
    tokens: &[animatix_syntax::token::Token],
    config: &LintConfig,
) -> Vec<Diagnostic> {
    let mut diagnostics =
        collect_core_diagnostics_raw(source, line_index, parse_errors, symbols, ast, tokens);
    filter_diagnostics(&mut diagnostics, config);
    diagnostics
}

pub(crate) fn collect_core_diagnostics_raw(
    source: &str,
    line_index: LineStartsRef<'_>,
    parse_errors: &[ParseError],
    symbols: &SymbolTable,
    ast: Option<&[Stmt]>,
    tokens: &[animatix_syntax::token::Token],
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();

    for error in parse_errors {
        let (end_line, end_col) = line_index.byte_to_line_col(error.span.end);
        let code = match &error.presentation {
            Some(animatix_syntax::diagnostics::ParsePresentation::Rule { id, .. })
                if id == "diagnostic-parse-bracket-list" =>
            {
                AnalyzerDiagnosticCode::BracketListLiteral
            },
            Some(animatix_syntax::diagnostics::ParsePresentation::Rule { id, .. })
                if id == "diagnostic-parse-array-slice" =>
            {
                AnalyzerDiagnosticCode::ArraySliceSyntax
            },
            _ => AnalyzerDiagnosticCode::ParseError,
        };
        diagnostics.push(Diagnostic {
            severity: DiagnosticSeverity::Error,
            line: error.line.saturating_sub(1),
            col: error.column.saturating_sub(1),
            end_line,
            end_col,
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
        validate_configured_canvas_size(stmts, &mut syntax_diagnostics);
        validate_nested_play_statements(stmts, &mut syntax_diagnostics);
        for stmt in stmts {
            if let Stmt::Scene { name, config, .. } = stmt {
                syntax_diagnostics.extend(config.iter().filter_map(|property| {
                    animatix_syntax::config_keys::scene_canvas_diagnostic(property, name)
                }));
            }
        }
        diagnostics.extend(
            syntax_diagnostics
                .into_iter()
                .map(|d| convert_syntax_diagnostic_with_line_starts(source, line_index, d)),
        );
        diagnostics.extend(collect_callable_diagnostics_with_line_starts(
            stmts,
            symbols,
            source,
            line_index,
            tokens,
            &[],
            false,
        ));
    }

    diagnostics
}

/// Apply parse-error line noise suppression and `LintConfig` warning filters
/// uniformly across all diagnostic passes (parse, semantic, unresolved,
/// duplicate, and type diagnostics).
pub(crate) fn filter_diagnostics(diagnostics: &mut Vec<Diagnostic>, config: &LintConfig) {
    // Recovery can re-read skipped tokens as statements (e.g. @@@ nope @@@
    // as a call to nope). Drop warnings on lines that already have a syntax or
    // lexical error, never errors.
    let parse_error_lines: HashSet<usize> = diagnostics
        .iter()
        .filter(|d| {
            d.is_error()
                && d.code
                    .as_deref()
                    .and_then(AnalyzerDiagnosticCode::from_code)
                    .is_some_and(AnalyzerDiagnosticCode::suppresses_same_line_warnings)
        })
        .map(|d| d.line)
        .collect();
    if !parse_error_lines.is_empty() {
        diagnostics.retain(|d| {
            d.severity != DiagnosticSeverity::Warning || !parse_error_lines.contains(&d.line)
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
}

/// Validate callable names and explicit actor targets in expression calls.
/// The standard catalogue supplies built-in signatures; the caller may add
/// plugin descriptors when it has a manifest.
pub(crate) fn collect_callable_diagnostics_with_line_starts(
    stmts: &[Stmt],
    symbols: &SymbolTable,
    source: &str,
    line_index: LineStartsRef<'_>,
    tokens: &[Token],
    extensions: &[CallableDescriptor],
    extensions_only: bool,
) -> Vec<Diagnostic> {
    let mut actor_params = HashSet::new();
    collect_actor_fn_params(stmts, &mut actor_params);
    let mut visitor = CallableDiagnosticVisitor {
        symbols,
        line_index,
        tokens,
        extensions,
        extensions_only,
        actor_params,
        closure_params: Vec::new(),
        diagnostics: Vec::new(),
        reported: HashSet::new(),
        unknown_callable_cursors: HashMap::new(),
    };
    let _ = source;
    for stmt in stmts {
        visitor.visit_stmt(stmt);
    }
    visitor.diagnostics
}

fn collect_actor_fn_params<'ast>(stmts: &'ast [Stmt], actor_params: &mut HashSet<&'ast str>) {
    struct ParamCollector<'a, 'ast> {
        actor_params: &'a mut HashSet<&'ast str>,
    }
    impl<'ast> AstVisitor<'ast> for ParamCollector<'_, 'ast> {
        fn visit_stmt(&mut self, stmt: &'ast Stmt) {
            if let Stmt::FnDecl { params, .. } = stmt {
                for param in params {
                    if matches!(param.param_type.as_ref(), Some(TypeAnnotation::Actor)) {
                        self.actor_params.insert(param.name.as_str());
                    }
                }
            }
            animatix_syntax::visit::walk_stmt(self, stmt);
        }
    }
    let mut collector = ParamCollector { actor_params };
    for stmt in stmts {
        collector.visit_stmt(stmt);
    }
}

struct CachedActorCallInfo {
    persistence: bool,
    actor_params: Box<[(usize, &'static str)]>,
}

static STANDARD_ACTOR_CALL_INFO: LazyLock<HashMap<String, CachedActorCallInfo>> =
    LazyLock::new(|| {
        let mut map = HashMap::new();
        for callable in animatix_core::builtins::callable::callables() {
            let persistence =
                callable.namespace == "std" && matches!(callable.name.as_str(), "persist" | "remove");
            let actor_params = callable
                .params
                .iter()
                .enumerate()
                .filter(|(_, param)| callable_accepts_actor_or_list(&param.ty))
                .map(|(index, param)| (index, param.name.as_str()))
                .collect::<Vec<_>>()
                .into_boxed_slice();
            if callable.namespace == "std" {
                map.insert(
                    callable.name.clone(),
                    CachedActorCallInfo {
                        persistence,
                        actor_params: actor_params.clone(),
                    },
                );
            }
            map.insert(
                callable.qualified_name(),
                CachedActorCallInfo {
                    persistence,
                    actor_params,
                },
            );
        }
        map
    });

struct CallableDiagnosticVisitor<'a, 'ast> {
    symbols: &'a SymbolTable,
    line_index: LineStartsRef<'a>,
    tokens: &'a [Token],
    extensions: &'a [CallableDescriptor],
    extensions_only: bool,
    actor_params: HashSet<&'ast str>,
    closure_params: Vec<&'ast str>,
    diagnostics: Vec<Diagnostic>,
    reported: HashSet<(String, usize)>,
    unknown_callable_cursors: HashMap<String, usize>,
}

impl<'ast> CallableDiagnosticVisitor<'_, 'ast> {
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
        let standard_key = name.strip_prefix("std::").unwrap_or(&name);
        if let Some(info) = STANDARD_ACTOR_CALL_INFO.get(standard_key) {
            self.check_actor_arguments(&name, info.persistence, &info.actor_params, args);
            return;
        }
        if let Some(descriptor) = self.extensions.iter().find(|c| c.qualified_name() == name) {
            let (persistence, actor_params) = actor_call_info(descriptor);
            self.check_actor_arguments(&name, persistence, &actor_params, args);
            return;
        }
        if !matches!(callee, Expr::Field(..))
            && !self.symbols.has_function(&name)
            && !self.symbols.labels.contains_key(&name)
            && !self.closure_params.contains(&name.as_str())
            && self.symbols.resolve_namespaced_function(&name).is_none()
        {
            self.report_unknown_callable(&name);
        }
    }

    fn report_unknown_callable(&mut self, name: &str) {
        let start_from = self.unknown_callable_cursors.get(name).copied().unwrap_or(0);
        let Some((next_cursor, span)) = find_callable_call_span(self.tokens, name, start_from)
        else {
            return;
        };
        self.unknown_callable_cursors.insert(name.to_string(), next_cursor);
        if !self.reported.insert((name.to_string(), span.start)) {
            return;
        }
        let (line, col, end_line, end_col) = self.line_index.byte_range_to_line_col(span);
        self.diagnostics.push(Diagnostic {
            severity: DiagnosticSeverity::Warning,
            line,
            col,
            end_line,
            end_col,
            message: {
                let suggestions = crate::fixes::suggest_callable_names(self.symbols, name, 2);
                match suggestions.as_slice() {
                    [] => format!("Unknown callable '{name}'"),
                    [only] => format!("Unknown callable '{name}'. Did you mean '{}'?", only.name),
                    [first, second, ..] => format!(
                        "Unknown callable '{name}'. Did you mean '{}' or '{}'?",
                        first.name, second.name
                    ),
                }
            },
            code: Some(AnalyzerDiagnosticCode::UnknownCallable.into()),
            subject: Some(name.to_string().into()),
        });
    }

    fn check_actor_arguments(
        &mut self,
        name: &str,
        persistence: bool,
        actor_params: &[(usize, &str)],
        args: &[CallArgument],
    ) {
        for (param_index, param_name) in actor_params {
            let argument = args
                .iter()
                .find(|arg| arg.name.as_deref() == Some(*param_name))
                .or_else(|| args.iter().filter(|arg| arg.name.is_none()).nth(*param_index));
            let Some(argument) = argument else { continue };
            let mut roots = Vec::new();
            actor_roots(&argument.value, &mut roots);
            for root in roots {
                let is_camera = root == "camera" && persistence;
                if is_camera
                    || root == "self"
                    || self.actor_params.contains(root)
                    || self.closure_params.contains(&root)
                    || self.symbols.labels.contains_key(root)
                    || self.symbols.array_labels.contains(root)
                {
                    continue;
                }
                let span = argument.byte_span.unwrap_or_default();
                let (line, col, end_line, end_col) = self.line_index.byte_range_to_line_col(span);
                let code = AnalyzerDiagnosticCode::UndefinedLabel;
                if !self.reported.insert((format!("{name}:{root}"), span.start)) {
                    continue;
                }
                self.diagnostics.push(Diagnostic {
                    severity: DiagnosticSeverity::Warning,
                    line,
                    col,
                    end_line,
                    end_col,
                    message: format!("Undefined label: {root}"),
                    code: Some(code.into()),
                    subject: Some(root.into()),
                });
            }
        }
    }
}

impl<'ast> AstVisitor<'ast> for CallableDiagnosticVisitor<'_, 'ast> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        match stmt {
            Stmt::ComponentDef(def, _) => {
                let outer = self.closure_params.len();
                self.closure_params.extend(def.params.iter().map(|param| param.name.as_str()));
                animatix_syntax::visit::walk_stmt(self, stmt);
                self.closure_params.truncate(outer);
            },
            Stmt::FnDecl { params, .. } => {
                let outer = self.closure_params.len();
                self.closure_params.extend(params.iter().map(|param| param.name.as_str()));
                animatix_syntax::visit::walk_stmt(self, stmt);
                self.closure_params.truncate(outer);
            },
            _ => animatix_syntax::visit::walk_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if let Expr::Closure(params, body) = expr {
            let outer = self.closure_params.len();
            self.closure_params.extend(params.iter().map(String::as_str));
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

fn actor_call_info(descriptor: &CallableDescriptor) -> (bool, Vec<(usize, &str)>) {
    let persistence = matches!(descriptor.name.as_str(), "persist" | "remove");
    let actor_params = descriptor
        .params
        .iter()
        .enumerate()
        .filter(|(_, param)| callable_accepts_actor_or_list(&param.ty))
        .map(|(index, param)| (index, param.name.as_str()))
        .collect();
    (persistence, actor_params)
}

/// Locate the next call-site token span for `name` (either `foo` or `ns::foo`)
/// at or after `start_from`, skipping method calls (`.foo(...)`) and
/// differently-qualified paths (`other::foo(...)`).
fn find_callable_call_span(
    tokens: &[Token],
    name: &str,
    start_from: usize,
) -> Option<(usize, ByteSpan)> {
    let segments: Vec<&str> = name.split("::").collect();
    let first_seg = *segments.first()?;

    let next_sig = |mut idx: usize| -> Option<usize> {
        while idx < tokens.len() {
            if !matches!(tokens[idx].kind, TokenKind::Comment(_)) {
                return Some(idx);
            }
            idx += 1;
        }
        None
    };

    let prev_sig = |idx: usize| -> Option<&TokenKind> {
        tokens[..idx]
            .iter()
            .rev()
            .find(|t| !matches!(t.kind, TokenKind::Comment(_)))
            .map(|t| &t.kind)
    };

    let mut i = start_from;
    while i < tokens.len() {
        if !matches!(&tokens[i].kind, TokenKind::Ident(s) if s == first_seg) {
            i += 1;
            continue;
        }
        // Reject method calls (`recv.foo(...)`) and mismatched qualifiers (`ns::foo(...)`
        // when searching for unqualified `foo`).
        if matches!(prev_sig(i), Some(TokenKind::Dot | TokenKind::ColonColon)) {
            i += 1;
            continue;
        }

        let start_span = tokens[i].span;
        let mut end_span = start_span;
        let mut cur = i;
        let mut matched = true;
        for &seg in &segments[1..] {
            let Some(cc_idx) = next_sig(cur + 1) else {
                matched = false;
                break;
            };
            if tokens[cc_idx].kind != TokenKind::ColonColon {
                matched = false;
                break;
            }
            let Some(seg_idx) = next_sig(cc_idx + 1) else {
                matched = false;
                break;
            };
            if !matches!(&tokens[seg_idx].kind, TokenKind::Ident(s) if s == seg) {
                matched = false;
                break;
            }
            end_span = tokens[seg_idx].span;
            cur = seg_idx;
        }

        if matched
            && let Some(lparen_idx) = next_sig(cur + 1)
            && tokens[lparen_idx].kind == TokenKind::LParen
        {
            return Some((
                lparen_idx + 1,
                ByteSpan {
                    start: start_span.start,
                    end: end_span.end,
                },
            ));
        }

        i += 1;
    }
    None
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
#[cfg(test)]
pub(crate) fn convert_syntax_diagnostic(
    source: &str,
    d: animatix_syntax::diagnostics::Diagnostic,
) -> Diagnostic {
    let line_starts = animatix_syntax::token::LineIndex::compute_line_starts(source);
    convert_syntax_diagnostic_with_line_starts(source, LineStartsRef::new(source, &line_starts), d)
}

pub(crate) fn convert_syntax_diagnostic_with_line_starts(
    source: &str,
    index: LineStartsRef<'_>,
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
        Some(span) if span.end <= source.len() => index.byte_range_to_line_col(ByteSpan {
            start: span.start,
            end: span.end,
        }),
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

#[derive(Clone)]
enum ConstConfigVal {
    Num(f64),
    Pair(f64, f64),
}

fn eval_const_config_expr(
    expr: &Expr,
    bindings: &HashMap<String, ConstConfigVal>,
) -> Option<ConstConfigVal> {
    use animatix_syntax::ast::{BinaryOp, UnaryOp};
    match expr {
        Expr::Num(n) => n.is_finite().then_some(ConstConfigVal::Num(*n)),
        Expr::Ident(name) => bindings.get(name).cloned(),
        Expr::Unary(UnaryOp::Neg, inner) => match eval_const_config_expr(inner, bindings)? {
            ConstConfigVal::Num(n) => Some(ConstConfigVal::Num(-n)),
            ConstConfigVal::Pair(x, y) => Some(ConstConfigVal::Pair(-x, -y)),
        },
        Expr::Binary(lhs, op, rhs) => {
            let (ConstConfigVal::Num(a), ConstConfigVal::Num(b)) =
                (eval_const_config_expr(lhs, bindings)?, eval_const_config_expr(rhs, bindings)?)
            else {
                return None;
            };
            let result = match op {
                BinaryOp::Add => a + b,
                BinaryOp::Sub => a - b,
                BinaryOp::Mul => a * b,
                BinaryOp::Div => {
                    if b == 0.0 {
                        return None;
                    }
                    a / b
                },
                BinaryOp::Mod => {
                    if b == 0.0 {
                        return None;
                    }
                    a % b
                },
                BinaryOp::Pow => a.powf(b),
                _ => return None,
            };
            result.is_finite().then_some(ConstConfigVal::Num(result))
        },
        Expr::Tuple(items) if items.len() == 2 => {
            let (ConstConfigVal::Num(w), ConstConfigVal::Num(h)) = (
                eval_const_config_expr(&items[0], bindings)?,
                eval_const_config_expr(&items[1], bindings)?,
            ) else {
                return None;
            };
            Some(ConstConfigVal::Pair(w, h))
        },
        Expr::Call(callee, args) => {
            let name = callee.callable_name()?;
            let mut nums = Vec::with_capacity(args.len());
            for arg in args {
                if arg.name.is_some() {
                    return None;
                }
                let ConstConfigVal::Num(n) = eval_const_config_expr(&arg.value, bindings)? else {
                    return None;
                };
                nums.push(n);
            }
            let result = match (name.as_str(), nums.as_slice()) {
                ("floor", [x]) => x.floor(),
                ("ceil", [x]) => x.ceil(),
                ("round", [x]) => x.round(),
                ("abs", [x]) => x.abs(),
                ("min", [a, b]) => a.min(*b),
                ("max", [a, b]) => a.max(*b),
                _ => return None,
            };
            result.is_finite().then_some(ConstConfigVal::Num(result))
        },
        _ => None,
    }
}

fn expr_references_qualified_path(expr: &Expr) -> bool {
    struct QualifiedFinder {
        found: bool,
    }
    impl<'ast> AstVisitor<'ast> for QualifiedFinder {
        fn visit_expr(&mut self, expr: &'ast Expr) {
            if matches!(expr, Expr::QualifiedPath(_)) {
                self.found = true;
                return;
            }
            animatix_syntax::visit::walk_expr(self, expr);
        }
    }
    let mut finder = QualifiedFinder { found: false };
    finder.visit_expr(expr);
    finder.found
}

fn validate_configured_canvas_size(
    statements: &[Stmt],
    diagnostics: &mut Vec<animatix_syntax::diagnostics::Diagnostic>,
) {
    use animatix_syntax::diagnostics::{
        Diagnostic as SyntaxDiagnostic, DiagnosticCode, DiagnosticPhase, DiagnosticPresentation,
    };

    let mut bindings: HashMap<String, ConstConfigVal> = HashMap::new();
    let mut seen = false;

    for stmt in statements {
        match stmt {
            Stmt::LetDecl { name, value, .. } => {
                if let Some(val) = eval_const_config_expr(value, &bindings) {
                    bindings.insert(name.clone(), val);
                }
            },
            Stmt::Config { settings, span } => {
                for property in settings {
                    let (message, presentation) = match property.name.as_str() {
                        "resolution" => (
                            "Config key 'resolution' has been removed. Use 'canvas_size' for the logical canvas.",
                            DiagnosticPresentation::RemovedResolution,
                        ),
                        "canvas_size" | "canvas" if seen => (
                            "Declare 'canvas_size' only once per document.",
                            DiagnosticPresentation::DuplicateCanvasSize,
                        ),
                        "canvas_size" | "canvas" => {
                            seen = true;
                            let valid = match eval_const_config_expr(&property.value, &bindings) {
                                Some(ConstConfigVal::Pair(w, h)) => {
                                    (1.0..=f64::from(u32::MAX)).contains(&w)
                                        && w.fract() == 0.0
                                        && (1.0..=f64::from(u32::MAX)).contains(&h)
                                        && h.fract() == 0.0
                                },
                                Some(ConstConfigVal::Num(_)) => false,
                                None => expr_references_qualified_path(&property.value),
                            };
                            if valid {
                                continue;
                            }
                            (
                                "'canvas_size' expects two positive integers (width, height).",
                                DiagnosticPresentation::InvalidCanvasSize,
                            )
                        },
                        _ => continue,
                    };
                    diagnostics.push(
                        SyntaxDiagnostic::error(
                            DiagnosticCode::InvalidConfigValue,
                            DiagnosticPhase::Build,
                            message,
                        )
                        .with_presentation(presentation)
                        .with_subject(&property.name)
                        .with_ast_span(*span)
                        .with_byte_span(property.value_span),
                    );
                }
            },
            _ => {},
        }
    }
}

fn validate_nested_play_statements(
    statements: &[Stmt],
    diagnostics: &mut Vec<animatix_syntax::diagnostics::Diagnostic>,
) {
    use animatix_syntax::diagnostics::{
        Diagnostic as SyntaxDiagnostic, DiagnosticCode, DiagnosticPhase,
    };

    struct NestedPlayAnalyzerVisitor<'a, 'ast> {
        scene_name: Option<&'ast str>,
        in_keyframe: bool,
        diagnostics: &'a mut Vec<SyntaxDiagnostic>,
    }

    impl<'ast> AstVisitor<'ast> for NestedPlayAnalyzerVisitor<'_, 'ast> {
        fn visit_stmt(&mut self, stmt: &'ast Stmt) {
            if self.in_keyframe {
                if let Stmt::Play { span, .. } = stmt {
                    let message = match self.scene_name {
                        Some(name) => format!(
                            "Scene '{name}' has a `play` inside a keyframe body.                              Write a standalone `#<time>` marker followed by a top-level `play` statement instead."
                        ),
                        None => "`play` cannot appear inside a keyframe body.                                  Write a standalone `#<time>` marker followed by a top-level `play` statement instead."
                            .to_string(),
                    };
                    let mut diag = SyntaxDiagnostic::error(
                        DiagnosticCode::PlayInsideKeyframe,
                        DiagnosticPhase::Build,
                        message,
                    )
                    .with_ast_span(*span);
                    if let Some(name) = self.scene_name {
                        diag = diag.with_subject(name);
                    }
                    self.diagnostics.push(diag);
                    return;
                }
                animatix_syntax::visit::walk_stmt(self, stmt);
                return;
            }
            match stmt {
                Stmt::Scene { name, body, .. } => {
                    let prev = self.scene_name;
                    self.scene_name = Some(name.as_str());
                    for inner in body {
                        self.visit_stmt(inner);
                    }
                    self.scene_name = prev;
                },
                Stmt::Keyframe { body, .. }
                | Stmt::RelativeKeyframe { body, .. }
                | Stmt::RelativeEndKeyframe { body, .. } => {
                    self.in_keyframe = true;
                    for inner in body {
                        self.visit_stmt(inner);
                    }
                    self.in_keyframe = false;
                },
                _ => animatix_syntax::visit::walk_stmt(self, stmt),
            }
        }
    }

    let mut visitor = NestedPlayAnalyzerVisitor {
        scene_name: None,
        in_keyframe: false,
        diagnostics,
    };
    for stmt in statements {
        visitor.visit_stmt(stmt);
    }
}
