//! Analyzer lifecycle: construction, source updates, symbol rebuilds, and state access.

use std::path::{Path, PathBuf};

use animatix_syntax::ast::Stmt;
use animatix_syntax::parser::ParseError;

use crate::Analyzer;
use crate::diagnostics;
use crate::extension_manifest::ExtensionManifest;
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
            headers: Vec::new(),
            token_issues: Vec::new(),
            occurrences: Vec::new(),
            symbols: SymbolTable::default(),
            import_symbols: None,
            import_namespaces: None,
            type_diagnostics: Vec::new(),
            lint_config: diagnostics::LintConfig::default(),
            extension_manifest: manifest,
            diagnostics_cache: std::sync::Mutex::new(None),
            rebuild_count: 0,
        };
        analyzer.update(source);
        analyzer
    }

    /// Set extension metadata used by completions and diagnostics.
    pub fn with_extension_manifest(mut self, manifest: ExtensionManifest) -> Self {
        self.set_extension_manifest(manifest);
        self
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
            self.source = source.to_string();
            self.parse_source(source);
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
        let Some(path) = self.path.clone() else {
            return;
        };
        let mut graph = animatix_syntax::module::ModuleGraph::new();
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
                let imports = self
                    .ast
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .filter(|stmt| matches!(stmt, Stmt::Import { .. }))
                    .cloned()
                    .collect::<Vec<_>>();
                if imports.is_empty() {
                    return;
                }
                graph.upsert_source(entry.to_path_buf(), imports_to_source(&imports));
                let Ok(program) = graph.load_program(entry) else {
                    return;
                };
                program
            },
            Err(_) => return,
        };
        let mut imported = graph.resolve_symbols(entry);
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
                        .map(|(path, m)| (path.clone(), m.components.clone()))
                        .collect(),
                }));
        }
        self.import_symbols = Some(imported);
        self.import_namespaces = Some(program.namespaces);
        self.rebuild_symbols();
    }

    /// Drop the cached import symbols (e.g. when an imported file changed on
    /// disk) and rebuild without them.
    pub fn clear_import_symbols(&mut self) {
        self.import_symbols = None;
        self.import_namespaces = None;
        self.rebuild_symbols();
    }

    /// Update the source text. Re-parses and rebuilds only if it changed.
    pub fn update(&mut self, source: &str) {
        if self.source == source {
            return;
        }
        self.source = source.to_string();
        self.parse_source(source);
        self.rebuild_symbols();
    }

    /// Reuse the parse token stream for symbol rebuilds and editor queries;
    /// lexing is ~4% of a keystroke rebuild.
    fn parse_source(&mut self, source: &str) {
        let parsed = animatix_syntax::parser::parse_source_complete(source);
        self.ast = parsed.ast;
        self.parse_errors = parsed.errors;
        self.parse_warnings = parsed.warnings;
        self.occurrences = parsed.occurrences;
        self.tokens = parsed.tokens;
        self.headers = parsed.headers;
        self.token_issues = parsed.token_issues;
    }

    /// **Three AST walks per keystroke:** declarations, references, and type
    /// checking (alias registration is top-level only). Reuse collected
    /// component definitions; enrich positions from occurrences/tokens alone.
    /// Measure before adding another traversal.
    fn rebuild_symbols(&mut self) {
        let source = &self.source;
        let occurrences = &self.occurrences;
        // Reuse one line index for all positions; indexing per declaration is O(n²).
        let line_index = animatix_syntax::token::LineIndex::new(source);

        let mut table = if let Some(ref stmts) = self.ast {
            let mut table = SymbolTable::build(stmts);
            Self::enrich_positions(occurrences, &self.tokens, &line_index, &mut table);
            table
        } else {
            SymbolTable::build_from_ast(&[])
        };
        if let Some(resolved) = &self.import_symbols {
            table.merge(resolved);
        }

        self.lint_config = diagnostics::LintConfig::from_source(source);

        self.type_diagnostics = if let Some(ref stmts) = self.ast {
            let components = Self::build_component_registry(&table);
            let module_fns = if table.functions.is_empty() {
                std::collections::HashMap::new()
            } else {
                animatix_syntax::module::ModuleGraph::collect_module_fns(stmts)
            };
            let mut env = animatix_syntax::typecheck::TypeEnv::new(&components, &module_fns);
            env.register_actor_placement(&table);
            if let Some(namespaces) = &self.import_namespaces {
                env.register_module_aliases(namespaces);
            }
            for callable in &self.extension_manifest.callables {
                env.register_callable(callable);
            }
            let mut diagnostics = env
                .check_statements(stmts)
                .into_iter()
                .map(|d| diagnostics::convert_syntax_diagnostic_with_index(source, &line_index, d))
                .collect::<Vec<_>>();
            if !self.extension_manifest.callables.is_empty() {
                diagnostics.extend(diagnostics::collect_callable_diagnostics(
                    stmts,
                    &table,
                    source,
                    &self.tokens,
                    &self.extension_manifest.callables,
                    true,
                ));
            }
            diagnostics
        } else {
            Vec::new()
        };

        // Standard callables are always prelude-visible without a manifest;
        // keep their canonical qualified and unqualified names available to
        // completion, hover, and typo fixes from the shared descriptor table.
        static PRELUDE_CALLABLE_NAMES: std::sync::LazyLock<Vec<String>> =
            std::sync::LazyLock::new(|| {
                let callables = animatix_core::builtins::callable::callables();
                let mut names = Vec::with_capacity(callables.len() * 2);
                for callable in callables {
                    names.push(callable.name.clone());
                    names.push(callable.qualified_name());
                }
                names
            });
        table.functions.reserve(PRELUDE_CALLABLE_NAMES.len());
        for name in PRELUDE_CALLABLE_NAMES.iter() {
            table.functions.insert(name.clone());
        }
        self.extension_manifest.apply_to(&mut table);

        self.symbols = table;

        // Source, manifest, and import changes all rebuild here; invalidate
        // their cached diagnostics together.
        *self.diagnostics_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.rebuild_count += 1;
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

fn imports_to_source(imports: &[Stmt]) -> String {
    imports
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::Import { path, alias, .. } => Some(match alias {
                Some(alias) => format!(r#"import "{path}" as {alias}"#),
                None => format!(r#"import "{path}""#),
            }),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// Per-import metadata, evaluated once when refreshing the module graph.
fn has_spatial_actor(stmts: &[Stmt]) -> bool {
    let mut found = false;
    let spatial = |ty: &str, props: &[animatix_syntax::ast::Property]| {
        use animatix_core::spatial::{SpatialRole, role_for_type};
        let role = role_for_type(ty);
        role == SpatialRole::Space
            || role.model_only()
            || props.iter().any(|p| matches!(p.name.as_str(), "xyz" | "rotate_deg"))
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
