//! Analyzer lifecycle: construction, source updates, symbol rebuilds, and state access.

use std::path::{Path, PathBuf};

use animatix_syntax::ast::{ByteSpan, Stmt};
use animatix_syntax::parser::ParseError;
use animatix_syntax::token::{Token, TokenKind};

use crate::Analyzer;
use crate::diagnostics;
use crate::extension_manifest::ExtensionManifest;
use crate::positions::{LineStartsRef, recompute_line_starts};
use crate::symbol_table::SymbolTable;

impl Analyzer {
    /// Create a new analyzer from source text.
    pub fn new(source: &str) -> Self {
        Self::new_with_path(source, None)
    }

    /// Create a new analyzer with an associated file path.
    pub fn new_with_path(source: &str, path: Option<PathBuf>) -> Self {
        Self::new_with_path_and_manifest(source, path, ExtensionManifest::default())
    }

    /// Create a new analyzer with a file path and extension metadata already
    /// installed, so construction performs exactly one symbol-table rebuild.
    pub fn new_with_path_and_manifest(
        source: &str,
        path: Option<PathBuf>,
        manifest: ExtensionManifest,
    ) -> Self {
        let mut analyzer = Self {
            source: String::new(),
            path,
            ast: None,
            parse_errors: Vec::new(),
            parse_warnings: Vec::new(),
            tokens: Vec::new(),
            line_starts: vec![0],
            headers: Vec::new(),
            token_issues: Vec::new(),
            occurrences: Vec::new(),
            symbols: SymbolTable::default(),
            import_symbols: None,
            import_namespaces: None,
            import_fns: None,
            type_diagnostics: std::sync::OnceLock::new(),
            lint_config: diagnostics::LintConfig::default(),
            extension_manifest: manifest,
            custom_themes: Vec::new(),
            diagnostics_cache: std::sync::Mutex::new(None),
            rebuild_count: 0,
        };
        if source.is_empty() {
            analyzer.rebuild_symbols();
        } else {
            analyzer.update(source);
        }
        analyzer
    }

    /// Set extension metadata used by completions and diagnostics.
    pub fn with_extension_manifest(mut self, manifest: ExtensionManifest) -> Self {
        self.set_extension_manifest(manifest);
        self
    }

    /// Attach discovered custom themes `(name, origin)` for `config { theme: ... }` completions.
    pub fn with_custom_themes(
        mut self,
        themes: Vec<(String, animatix_core::theme::ThemeOrigin)>,
    ) -> Self {
        self.custom_themes = themes;
        self
    }

    /// Update discovered custom themes for `config { theme: ... }` completions without reparsing.
    pub fn set_custom_themes(&mut self, themes: Vec<(String, animatix_core::theme::ThemeOrigin)>) {
        self.custom_themes = themes;
    }

    /// Discover project and global custom themes from this analyzer's file path.
    pub fn refresh_custom_themes_from_path(&mut self) {
        let (catalog, _warnings) = crate::themes::load_theme_catalog(self.path.as_deref());
        self.custom_themes =
            catalog.themes.values().map(|def| (def.name.clone(), def.origin)).collect();
    }

    /// Update metadata without reparsing. An equal manifest skips the rebuild.
    pub fn set_extension_manifest(&mut self, manifest: ExtensionManifest) {
        if self.extension_manifest == manifest {
            return;
        }
        self.extension_manifest = manifest;
        self.rebuild_symbols();
    }

    /// Keystroke path: parse only changed text and rebuild once against the
    /// new manifest. Unchanged inputs are a no-op.
    pub fn update_with_manifest(&mut self, source: &str, manifest: ExtensionManifest) {
        let source_changed = self.source != source;
        let manifest_changed = self.extension_manifest != manifest;
        if !source_changed && !manifest_changed {
            return;
        }
        if source_changed {
            if !manifest_changed && self.try_update_trailing_trivia(source) {
                return;
            }
            let (tokens, token_issues) = animatix_syntax::token::tokenize_with_issues(source);
            if !manifest_changed && self.is_comment_or_whitespace_only_edit(&tokens, &token_issues)
            {
                self.source.clear();
                self.source.push_str(source);
                self.tokens = tokens;
                recompute_line_starts(&mut self.line_starts, source);
                return;
            }
            self.source.clear();
            self.source.push_str(source);
            self.parse_tokens(source, tokens, token_issues);
        }
        self.extension_manifest = manifest;
        self.rebuild_symbols();
    }

    /// Resolve and cache imports so diagnostics know imported `pub component`
    /// types. Local symbols win. [`Analyzer::update`] and manifest changes
    /// reuse this cache to avoid keystroke-time disk reads. No path or failed
    /// resolution is a no-op; call [`Analyzer::clear_import_symbols`] when
    /// known imports change on disk.
    pub fn merge_import_symbols(&mut self) {
        self.merge_import_symbols_with_overrides(&[]);
    }

    /// Resolve and cache imports using in-memory `overrides` for open/unsaved
    /// buffers while still falling back to disk for unopened files.
    pub fn merge_import_symbols_with_overrides(&mut self, overrides: &[(PathBuf, String)]) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let mut graph = animatix_syntax::module::ModuleGraph::new();
        for (override_path, override_source) in overrides {
            let key = override_path.canonicalize().unwrap_or_else(|_| override_path.clone());
            graph.add_source(key, override_source);
        }
        let entry = path.canonicalize().unwrap_or(path);
        graph.add_source(entry.clone(), &self.source);
        self.merge_imports(&mut graph, &entry);
    }

    /// Resolve imports against the supplied source snapshot, without touching disk.
    /// Use this with a pathless analyzer so import availability is reported by
    /// the host that owns module fetching, not by native filesystem diagnostics.
    pub fn merge_source_imports(&mut self, entry: &Path, modules: &[(PathBuf, String)]) {
        use animatix_syntax::module::{ModuleGraph, SourceAccess, source_map::normalize_path};
        let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
        for (path, source) in modules {
            graph.add_source(path.clone(), source);
        }
        let entry = normalize_path(entry);
        graph.add_source(entry.clone(), &self.source);
        self.merge_imports(&mut graph, &entry);
    }

    fn merge_imports(&mut self, graph: &mut animatix_syntax::module::ModuleGraph, entry: &Path) {
        use animatix_syntax::module::ModuleError;
        let program = match graph.load_program(entry) {
            Ok(program) => program,
            Err(ModuleError::ParseErrors(_)) => {
                // A broken draft can still tell us which modules it imports.
                // Resolve those declarations without letting an unrelated
                // syntax error erase their symbols from later diagnostics.
                let imports_src = imports_source_fallback(self.ast.as_deref(), &self.tokens);
                if imports_src.is_empty() {
                    return;
                }
                graph.upsert_source(entry.to_path_buf(), imports_src);
                let Ok(program) = graph.load_program(entry) else {
                    return;
                };
                program
            },
            Err(_) => return,
        };
        let mut imported = graph.resolve_import_symbols(entry);
        let visible = program
            .components
            .into_iter()
            .filter(|(_, v)| v.source_path != entry)
            .collect::<std::collections::HashMap<_, _>>();
        if !visible.is_empty() {
            imported.spatial_imports =
                Some(std::sync::Arc::new(animatix_syntax::symbol_table::ImportedComponentScopes {
                    has_models: program.function_context.modules.values().any(|m| {
                        m.components.values().any(|entry| has_spatial_actor(&entry.definition.body))
                    }),
                    visible,
                    scopes: program
                        .function_context
                        .modules
                        .iter()
                        .filter(|(path, _)| path.as_path() != entry)
                        .map(|(path, m)| (path.clone(), std::sync::Arc::clone(&m.components)))
                        .collect(),
                }));
        }
        let import_fns = program
            .module_fns
            .into_iter()
            .filter(|(_, template)| template.is_pub && template.definition_path != entry)
            .collect::<std::collections::HashMap<_, _>>();
        self.import_symbols = Some(imported);
        self.import_namespaces = Some(program.namespaces);
        self.import_fns = Some(import_fns);
        self.rebuild_symbols();
    }

    /// Drop the cached import symbols (e.g. when an imported file changed on
    /// disk) and rebuild without them.
    pub fn clear_import_symbols(&mut self) {
        self.import_symbols = None;
        self.import_namespaces = None;
        self.import_fns = None;
        self.rebuild_symbols();
    }

    /// Update the source text. Re-parses and rebuilds only if it changed.
    pub fn update(&mut self, source: &str) {
        if self.source == source {
            return;
        }
        if self.try_update_trailing_trivia(source) {
            return;
        }
        let (tokens, token_issues) = animatix_syntax::token::tokenize_with_issues(source);
        if self.is_comment_or_whitespace_only_edit(&tokens, &token_issues) {
            self.source.clear();
            self.source.push_str(source);
            self.tokens = tokens;
            recompute_line_starts(&mut self.line_starts, source);
            return;
        }
        self.source.clear();
        self.source.push_str(source);
        self.parse_tokens(source, tokens, token_issues);
        self.rebuild_symbols();
    }

    /// Incremental fast path when only trailing whitespace or ordinary `//`
    /// comments after the last significant token changed.
    ///
    /// Preserves full rebuilds for `///` narration, `// lint-disable`, unclosed
    /// `$$` math blocks, lexical issues, and token-extending edits.
    fn try_update_trailing_trivia(&mut self, source: &str) -> bool {
        if self.rebuild_count == 0 || !self.token_issues.is_empty() {
            return false;
        }
        let (keep_len, sig_end) = match self.tokens.iter().rposition(Self::is_significant_token) {
            Some(idx) => {
                // An unclosed `$$` math block stops 1 byte before EOF in the lexer;
                // appending text after it would be absorbed into the math token.
                if self.tokens[..=idx].iter().rev().take(2).any(|token| {
                    matches!(token.kind, TokenKind::Math(_))
                        && !self
                            .source
                            .get(token.span.start..token.span.end)
                            .is_some_and(|raw| raw.len() >= 4 && raw.ends_with("$$"))
                }) {
                    return false;
                }
                let sig_end = self.tokens[idx].span.end;
                if source.len() < sig_end
                    || source.as_bytes()[..sig_end] != self.source.as_bytes()[..sig_end]
                {
                    return false;
                }
                if source.len() > sig_end {
                    let next_byte = source.as_bytes()[sig_end];
                    if matches!(self.tokens[idx].kind, TokenKind::Comment(_)) {
                        // A `///` or `// lint-disable` comment at EOF extends until `\n`.
                        if next_byte != b'\n' {
                            return false;
                        }
                    } else {
                        let already_had_comment = self.tokens.get(idx + 1).is_some_and(|token| {
                            token.span.start == sig_end
                                && matches!(token.kind, TokenKind::Comment(_))
                        });
                        if !next_byte.is_ascii_whitespace()
                            && !(already_had_comment
                                && source.as_bytes()[sig_end..].starts_with(b"//"))
                        {
                            return false;
                        }
                    }
                }
                (idx + 1, sig_end)
            },
            None => (0, 0),
        };

        let tail = &source[sig_end..];
        let tail_bytes = tail.as_bytes();
        let mut pos = 0usize;
        let mut trailing_comments: Vec<(usize, usize)> = Vec::new();
        while pos < tail_bytes.len() {
            while pos < tail_bytes.len() && tail_bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos >= tail_bytes.len() {
                break;
            }
            if tail_bytes[pos..].starts_with(b"//") {
                let start = pos;
                while pos < tail_bytes.len() && tail_bytes[pos] != b'\n' {
                    pos += 1;
                }
                let text = &tail[start + 2..pos];
                if text.starts_with('/') || text.trim_start().starts_with("lint-disable") {
                    return false;
                }
                trailing_comments.push((start, pos));
            } else {
                return false;
            }
        }

        self.tokens.truncate(keep_len);
        for (start, end) in trailing_comments {
            self.tokens.push(Token {
                kind: TokenKind::Comment(tail[start + 2..end].to_string()),
                span: ByteSpan {
                    start: sig_end + start,
                    end: sig_end + end,
                },
            });
        }

        let keep_lines = self.line_starts.partition_point(|&start| start <= sig_end);
        self.line_starts.truncate(keep_lines);
        for (idx, &b) in tail_bytes.iter().enumerate() {
            if b == b'\n' {
                self.line_starts.push(sig_end + idx + 1);
            }
        }

        self.source.truncate(sig_end);
        self.source.push_str(tail);
        true
    }

    fn is_significant_token(token: &Token) -> bool {
        match &token.kind {
            TokenKind::Comment(text) => {
                // Narration comments (`/// ...`) and lint directives (`// lint-disable...`)
                // affect downstream analysis or lint suppression and require a full rebuild.
                text.starts_with('/') || text.trim_start().starts_with("lint-disable")
            },
            _ => true,
        }
    }

    fn is_comment_or_whitespace_only_edit(
        &self,
        new_tokens: &[Token],
        new_issues: &[animatix_syntax::token::TokenIssue],
    ) -> bool {
        if self.rebuild_count == 0 || self.token_issues != new_issues {
            return false;
        }
        let mut old_sig = self.tokens.iter().filter(|t| Self::is_significant_token(t));
        let mut new_sig = new_tokens.iter().filter(|t| Self::is_significant_token(t));
        loop {
            match (old_sig.next(), new_sig.next()) {
                (Some(a), Some(b)) => {
                    if a.kind != b.kind || a.span != b.span {
                        return false;
                    }
                },
                (None, None) => return true,
                _ => return false,
            }
        }
    }

    /// Reuse the parse token stream for symbol rebuilds and editor queries;
    /// lexing is ~4% of a keystroke rebuild.
    fn parse_tokens(
        &mut self,
        source: &str,
        tokens: Vec<Token>,
        token_issues: Vec<animatix_syntax::token::TokenIssue>,
    ) {
        let parsed = animatix_syntax::parser::parse_tokens_complete(source, tokens, token_issues);
        self.ast = parsed.ast;
        self.parse_errors = parsed.errors;
        self.parse_warnings = parsed.warnings;
        self.occurrences = parsed.occurrences;
        self.tokens = parsed.tokens;
        self.line_starts = parsed.line_starts;
        self.headers = parsed.headers;
        self.token_issues = parsed.token_issues;
    }

    /// **Two eager AST walks per keystroke:** declarations and references;
    /// type checking runs lazily on first `diagnostics()` query via `OnceLock`.
    /// Reuse collected component definitions; enrich positions from
    /// occurrences/tokens alone. Measure before adding another traversal.
    fn rebuild_symbols(&mut self) {
        let source = &self.source;
        let occurrences = &self.occurrences;
        // Borrow the precomputed line starts zero-copy instead of cloning or rescanning `source`.
        let line_index = LineStartsRef::new(source, &self.line_starts);

        let mut table = if let Some(ref stmts) = self.ast {
            let mut table = SymbolTable::build(stmts);
            Self::enrich_positions(occurrences, &self.tokens, line_index, &mut table);
            table
        } else {
            SymbolTable::build_from_ast(&[])
        };
        if let Some(resolved) = &self.import_symbols {
            table.merge(resolved);
            for (alias, ns) in &resolved.namespaces {
                table.namespaces.entry(alias.clone()).or_insert_with(|| ns.clone());
            }
        }

        self.lint_config = diagnostics::LintConfig::from_tokens(&self.tokens, source);
        self.extension_manifest.apply_to(&mut table);
        self.symbols = table;
        self.type_diagnostics = std::sync::OnceLock::new();

        // Source, manifest, and import changes all rebuild here; invalidate
        // their cached diagnostics together.
        *self.diagnostics_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.rebuild_count += 1;
    }

    /// Lazily compute and cache type-checker diagnostics for the current revision.
    pub(super) fn type_diagnostics(&self) -> &[diagnostics::Diagnostic] {
        self.type_diagnostics.get_or_init(|| self.compute_type_diagnostics())
    }

    fn compute_type_diagnostics(&self) -> Vec<diagnostics::Diagnostic> {
        let Some(ref stmts) = self.ast else {
            return Vec::new();
        };
        let source = &self.source;
        let line_index = LineStartsRef::new(source, &self.line_starts);
        let components = Self::build_component_registry(&self.symbols);
        let mut module_fns = self.import_fns.clone().unwrap_or_default();
        if self.symbols.has_local_functions() {
            module_fns.extend(animatix_syntax::module::ModuleGraph::collect_module_fns(stmts));
        }
        let mut env = animatix_syntax::typecheck::TypeEnv::new_with_aliases(
            &components,
            &module_fns,
            &self.symbols.type_aliases,
        );
        env.register_actor_placement(&self.symbols);
        if let Some(namespaces) = &self.import_namespaces {
            env.register_module_aliases(namespaces);
        }
        for callable in &self.extension_manifest.callables {
            env.register_callable(callable);
        }
        let mut diagnostics = env
            .check_statements(stmts)
            .into_iter()
            .map(|d| diagnostics::convert_syntax_diagnostic_with_line_starts(source, line_index, d))
            .collect::<Vec<_>>();
        if !self.extension_manifest.callables.is_empty() {
            diagnostics.extend(diagnostics::collect_callable_diagnostics_with_line_starts(
                stmts,
                &self.symbols,
                line_index,
                &self.tokens,
                &self.extension_manifest.callables,
                true,
            ));
        }
        diagnostics
    }

    /// Number of symbol-table rebuilds performed since construction.
    ///
    /// Small test hook used to guarantee one rebuild per source/manifest
    /// change; callers outside tests should not depend on the exact count.
    #[doc(hidden)]
    pub fn rebuild_count(&self) -> u64 {
        self.rebuild_count
    }

    /// Reuse [`SymbolTable::component_defs`] instead of walking the AST again.
    fn build_component_registry(
        table: &SymbolTable,
    ) -> std::collections::HashMap<String, animatix_syntax::module::ComponentEntry> {
        use std::collections::HashMap;

        use animatix_syntax::module::ComponentEntry;

        fn insert_namespace_components(
            prefix: &str,
            ns: &SymbolTable,
            registry: &mut HashMap<String, ComponentEntry>,
        ) {
            for (name, def) in &ns.component_defs {
                let qualified = format!("{prefix}::{name}");
                let methods = animatix_syntax::module::discovery::collect_component_functions(
                    def,
                    std::path::Path::new(""),
                );
                registry.entry(qualified).or_insert_with(|| ComponentEntry {
                    definition: def.clone(),
                    source_path: std::path::PathBuf::new(),
                    methods,
                });
            }
            for (alias, nested) in &ns.namespaces {
                insert_namespace_components(&format!("{prefix}::{alias}"), nested, registry);
            }
        }

        let mut registry = HashMap::new();
        for (name, def) in &table.component_defs {
            let methods = animatix_syntax::module::discovery::collect_component_functions(
                def,
                std::path::Path::new(""),
            );
            registry.insert(
                name.clone(),
                ComponentEntry {
                    definition: def.clone(),
                    source_path: std::path::PathBuf::new(),
                    methods,
                },
            );
        }
        for (alias, ns) in &table.namespaces {
            insert_namespace_components(alias, ns, &mut registry);
        }
        registry
    }

    /// Get the file path, if any.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Get the current source text.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Get the parsed AST, if parsing succeeded.
    pub fn ast(&self) -> Option<&[Stmt]> {
        self.ast.as_deref()
    }

    /// Get the extracted symbol table.
    pub fn symbols(&self) -> &SymbolTable {
        &self.symbols
    }

    /// Get the parser-recorded identifier occurrences.
    pub fn occurrences(&self) -> &[animatix_syntax::occurrence::Occurrence] {
        &self.occurrences
    }

    /// Get structured parse errors with position information.
    pub fn parse_errors(&self) -> &[ParseError] {
        &self.parse_errors
    }
}

fn imports_source_fallback(ast: Option<&[Stmt]>, tokens: &[Token]) -> String {
    if let Some(stmts) = ast {
        return stmts
            .iter()
            .filter_map(|stmt| match stmt {
                Stmt::Import { path, alias, .. } => Some(match alias {
                    Some(alias) => format!(r#"import "{path}" as {alias}"#),
                    None => format!(r#"import "{path}""#),
                }),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    let sig: Vec<&Token> =
        tokens.iter().filter(|tok| !matches!(tok.kind, TokenKind::Comment(_))).collect();
    let mut lines = Vec::new();
    let mut i = 0usize;
    while i < sig.len() {
        let is_import = matches!(&sig[i].kind, TokenKind::Keyword(s) | TokenKind::Ident(s) if s == "import")
            && (i == 0
                || !matches!(
                    sig[i - 1].kind,
                    TokenKind::Dot | TokenKind::Colon | TokenKind::ColonColon
                ));
        if is_import
            && let Some(path_tok) = sig.get(i + 1)
            && let TokenKind::Str(path) | TokenKind::RawStr(path) = &path_tok.kind
        {
            if let (Some(as_tok), Some(alias_tok)) = (sig.get(i + 2), sig.get(i + 3))
                && matches!(&as_tok.kind, TokenKind::Keyword(s) | TokenKind::Ident(s) if s == "as")
                && let TokenKind::Ident(alias) = &alias_tok.kind
            {
                lines.push(format!(r#"import "{path}" as {alias}"#));
                i += 4;
                continue;
            }
            lines.push(format!(r#"import "{path}""#));
            i += 2;
            continue;
        }
        i += 1;
    }
    lines.join("\n")
}

// Per-import metadata, evaluated once when refreshing the module graph.
fn has_spatial_actor(stmts: &[Stmt]) -> bool {
    let mut found = false;
    let spatial = |ty: &str, props: &[animatix_syntax::ast::Property]| {
        use animatix_core::spatial::{SpatialRole, role_for_type};
        let role = role_for_type(ty);
        role == SpatialRole::Space
            || role.model_only()
            || props.iter().any(|p| {
                matches!(p.name.as_str(), "rotate" | "offset" | "orient")
                    || (p.name == "at"
                        && matches!(&p.value, animatix_syntax::ast::Expr::Tuple(items) if items.len() == 3))
            })
    };
    animatix_syntax::walk::walk_stmts(stmts, &mut |stmt| {
        if let Stmt::ActorDecl {
            ty,
            children,
            props,
            ..
        } = stmt
        {
            found |= spatial(ty, props);
            animatix_syntax::walk::walk_inline_items(children, &mut |item| {
                use animatix_syntax::ast::InlineItem;
                if let InlineItem::Anonymous { ty, props, .. }
                | InlineItem::Labeled { ty, props, .. } = item
                {
                    found |= spatial(ty, props);
                }
            });
        }
    });
    found
}
