use super::helpers::*;
use super::*;

fn parse_module(path: &Path, source: &str, file: FileId) -> Result<Vec<Stmt>, ModuleError> {
    let parsed = crate::parser::parse_impl(source, Some(file));
    let mut errors = parsed.errors;
    for issue in parsed.token_issues {
        let (line, column) = crate::token::byte_to_line_col(source, issue.span.start);
        errors.push(ParseError {
            source_path: None,
            message: issue.kind.to_string(),
            line: line + 1,
            column: column + 1,
            span: issue.span.start..issue.span.end,
            expected: Vec::new(),
            found: None,
            context: Vec::new(),
            presentation: match issue.kind {
                crate::token::TokenIssueKind::UnterminatedString => {
                    Some(crate::diagnostics::ParsePresentation::Rule {
                        id: "diagnostic-parse-unterminated-string".to_owned(),
                        argument: None,
                    })
                },
            },
        });
    }
    if errors.is_empty() {
        return Ok(parsed.ast.unwrap_or_default());
    }
    for error in &mut errors {
        error.source_path = Some(path.to_owned());
    }
    Err(ModuleError::ParseErrors(errors))
}

impl ModuleGraph {
    /// Create an empty `ModuleGraph`.
    pub fn new() -> Self {
        ModuleGraph {
            files: HashMap::new(),
            source_ids: HashMap::new(),
            paths: HashMap::new(),
            sources: source_map::SourceMap::new(),
            source_access: SourceAccess::DiskAndSources,
            disk_sources: None,
        }
    }

    /// Configure whether paths may be read from disk.
    ///
    /// Analyzer/LSP workspaces should use [`SourceAccess::SourcesOnly`] so
    /// virtual documents never resolve through the filesystem.
    pub fn with_source_access(mut self, source_access: SourceAccess) -> Self {
        self.source_access = source_access;
        self
    }

    /// Register an absolute in-memory path. Imports can resolve from the same
    /// map without disk access. Invalidate parsed modules so cached parents
    /// cannot retain a replaced import's `FileId`.
    pub fn add_source(&mut self, path: PathBuf, source: impl Into<String>) {
        self.sources.add_source(path, source.into());
        self.files.clear();
        self.paths.clear();
    }

    /// Remove a source and clear parsed modules as in [`Self::add_source`].
    pub fn remove_source(&mut self, path: &Path) {
        self.sources.remove_source(path);
        self.files.clear();
        self.paths.clear();
    }

    /// Return the in-memory source for a registered path, if any.
    pub fn source(&self, path: &Path) -> Option<&str> {
        self.sources.get(path)
    }

    /// Insert or replace a source without clearing unrelated parsed modules.
    ///
    /// Only the replaced path is invalidated. This is the right granularity for
    /// temporary source overrides and analyzer workspace updates, where other
    /// imported files remain unchanged.
    pub fn upsert_source(&mut self, path: PathBuf, source: impl Into<String>) {
        self.set_source_for_path(path, source.into());
    }

    /// Remove a source override without clearing unrelated parsed modules.
    pub fn remove_source_for_path(&mut self, path: &Path) {
        self.clear_source_for_path(path);
    }

    /// Return the parsed AST for a registered path, if any.
    pub fn file_ast(&self, path: &Path) -> Option<&[Stmt]> {
        let id = self.file_id_for_path(path)?;
        self.files.get(&id).map(|module| module.statements.as_slice())
    }

    /// Source paths in the loaded import graph.
    pub fn loaded_paths(&self) -> impl Iterator<Item = &Path> {
        self.files.values().map(|module| module.path.as_path())
    }

    /// Return the imports for a registered path, if any.
    pub fn file_imports(&self, path: &Path) -> Option<&[(String, Option<String>)]> {
        let id = self.file_id_for_path(path)?;
        self.files.get(&id).map(|module| module.imports.as_slice())
    }

    /// Return the extracted symbol table for a registered path, if any.
    pub fn file_symbols(&self, path: &Path) -> Option<crate::symbol_table::SymbolTable> {
        let id = self.file_id_for_path(path)?;
        self.files.get(&id).map(|module| module.symbols.clone())
    }

    /// Resolve imports for a file and return a merged symbol table containing
    /// local symbols plus exported symbols from imported files.
    ///
    /// This mirrors the analyzer's virtual workspace semantics: aliased imports
    /// become namespaces, direct imports are flattened, and missing imports are
    /// skipped instead of failing the whole workspace.
    pub fn resolve_symbols(&self, path: &Path) -> crate::symbol_table::SymbolTable {
        let mut visited = HashSet::new();
        self.resolve_symbols_inner(path, &mut visited)
    }

    fn resolve_symbols_inner(
        &self,
        path: &Path,
        visited: &mut HashSet<PathBuf>,
    ) -> crate::symbol_table::SymbolTable {
        let mut merged = self.file_symbols(path).unwrap_or_default();
        if !visited.insert(source_map::normalize_path(path)) {
            return merged;
        }

        if let Some(module_path) = self
            .file_id_for_path(path)
            .and_then(|id| self.files.get(&id))
            .map(|module| module.path.clone())
            && let Some(imports) = self.file_imports(&module_path)
        {
            for (import_path, alias) in imports {
                let import_path = Self::resolve_path(&module_path, import_path);
                let resolved = self.resolve_symbols_inner(&import_path, visited);
                if let Some(alias) = alias {
                    // Aliased import: store only pub exports under the namespace.
                    // Nested scenes are also exposed as `alias.SceneName`,
                    // matching the runtime namespace scene registry.
                    let exported = resolved.exported_namespace();
                    for (scene_name, info) in &exported.scenes {
                        merged
                            .scenes
                            .entry(format!("{alias}.{scene_name}"))
                            .or_insert_with(|| info.clone());
                    }
                    merged.namespaces.insert(alias.clone(), exported);
                } else {
                    // Direct import: merge all symbols (backward-compatible flatten).
                    merged.merge(&resolved);
                }
            }
        }

        visited.remove(&source_map::normalize_path(path));
        merged
    }

    /// Cache local symbols without resolving imports, so analyzers can handle
    /// missing imports. `load_program` later resolves imports normally and
    /// reuses the cached module.
    pub fn load_file_standalone(&mut self, path: &Path) -> Result<(), ModuleError> {
        let key = self.path_key(path)?;
        if self.paths.contains_key(&key) {
            return Ok(());
        }

        let source = self
            .sources
            .get(&key)
            .map(str::to_owned)
            .ok_or_else(|| ModuleError::FileNotFound(key.clone()))?;
        let id = self.source_id(&key);
        let statements = parse_module(&key, &source, id)?;
        let imports = collect_imports(&statements);
        let symbols = crate::symbol_table::SymbolTable::build(&statements);
        self.paths.insert(key.clone(), id);
        self.files.insert(
            id,
            ParsedModule {
                path: key,
                statements,
                imports,
                symbols,
            },
        );
        Ok(())
    }

    fn set_source_for_path(&mut self, path: PathBuf, source: String) {
        self.sources.add_source(path.clone(), source);
        let path = source_map::normalize_path(&path);
        self.invalidate_file_and_dependents(&path);
    }

    /// Remove a source override without clearing unrelated parsed modules.
    fn clear_source_for_path(&mut self, path: &Path) {
        self.sources.remove_source(path);
        let path = source_map::normalize_path(path);
        self.invalidate_file_and_dependents(&path);
    }

    /// Invalidate a path plus every parsed module that (transitively) imports
    /// it, so parents cannot keep using a stale version of the replaced file.
    fn invalidate_file_and_dependents(&mut self, changed: &Path) {
        let mut removed = HashSet::from([changed.to_path_buf()]);
        loop {
            let mut found = false;
            for module in self.files.values() {
                if removed.contains(&module.path) {
                    continue;
                }
                let imports_changed = module.imports.iter().any(|(import, _)| {
                    let target = Self::resolve_path(&module.path, import);
                    removed.contains(&target)
                });
                if imports_changed {
                    removed.insert(module.path.clone());
                    found = true;
                }
            }
            if !found {
                break;
            }
        }
        for path in removed {
            if let Some(old_id) = self.paths.remove(&path) {
                self.files.remove(&old_id);
            }
        }
    }

    fn path_key(&self, path: &Path) -> Result<PathBuf, ModuleError> {
        let normalized = source_map::normalize_path(path);
        if self.sources.contains(&normalized) {
            return Ok(normalized);
        }
        match self.source_access {
            SourceAccess::SourcesOnly => Err(ModuleError::FileNotFound(normalized)),
            SourceAccess::DiskAndSources => self.sources.path_key(path).map_err(|err| match err {
                source_map::SourceMapError::FileNotFound(path) => ModuleError::FileNotFound(path),
            }),
        }
    }

    fn file_id_for_path(&self, path: &Path) -> Option<FileId> {
        self.path_key(path).ok().and_then(|key| self.paths.get(&key).copied())
    }

    fn source_id(&mut self, path: &Path) -> FileId {
        let next = FileId::new(self.source_ids.len() as u32);
        *self.source_ids.entry(path.to_owned()).or_insert(next)
    }

    fn resolve_path(base_file: &Path, import_path: &str) -> PathBuf {
        source_map::resolve_import(base_file, import_path)
    }

    fn load_file(
        &mut self,
        path: &Path,
        visiting: &mut HashSet<PathBuf>,
    ) -> Result<LoadResult, ModuleError> {
        self.observe_disk_source(path);
        let key = self.path_key(path)?;

        if let Some(&id) = self.paths.get(&key) {
            let import_ids = self.collect_import_ids(id);
            return Ok(LoadResult { import_ids });
        }

        if visiting.contains(&key) {
            let cycle_path: Vec<PathBuf> = visiting
                .iter()
                .skip_while(|p| *p != &key)
                .chain(std::iter::once(&key))
                .cloned()
                .collect();
            return Err(ModuleError::CycleDetected(cycle_path));
        }

        visiting.insert(key.clone());

        let source = if let Some(source) = self.sources.get(&key) {
            source.to_owned()
        } else {
            self.read_disk_source(path, &key)
                .map_err(|_| ModuleError::FileNotFound(key.clone()))?
        };

        let id = self.source_id(&key);
        let statements = parse_module(&key, &source, id)?;

        let imports = collect_imports(&statements);

        self.paths.insert(key.clone(), id);

        let mut all_import_ids = Vec::new();

        for import in &imports {
            let import_path = Self::resolve_path(&key, &import.0);

            let result = self.load_file(&import_path, visiting)?;
            let import_id = self
                .file_id_for_path(&import_path)
                .ok_or_else(|| ModuleError::FileNotFound(import_path.clone()))?;
            all_import_ids.push(import_id);
            all_import_ids.extend(result.import_ids);
        }

        let module = ParsedModule {
            path: key.clone(),
            statements: statements.clone(),
            imports: imports.clone(),
            symbols: crate::symbol_table::SymbolTable::build(&statements),
        };

        self.files.insert(id, module);

        visiting.remove(&key);

        Ok(LoadResult {
            import_ids: all_import_ids,
        })
    }

    fn collect_import_ids(&self, file_id: FileId) -> Vec<FileId> {
        if let Some(module) = self.files.get(&file_id) {
            module
                .imports
                .iter()
                .filter_map(|imp| {
                    let path = Self::resolve_path(&module.path, &imp.0);
                    self.file_id_for_path(&path)
                })
                .collect()
        } else {
            Vec::new()
        }
    }

    /// Load an entry file and return all flattened top-level statements.
    pub fn load_entry(&mut self, path: &Path) -> Result<Vec<Stmt>, ModuleError> {
        self.load_entry_inner(path)
    }

    fn load_entry_inner(&mut self, path: &Path) -> Result<Vec<Stmt>, ModuleError> {
        let mut visiting = HashSet::new();
        let key = self.path_key(path)?;

        self.load_file(path, &mut visiting)?;

        let entry_id = self
            .paths
            .get(&key)
            .copied()
            .ok_or_else(|| ModuleError::FileNotFound(path.to_path_buf()))?;

        let mut result = Vec::new();
        self.flatten_module_stmts(entry_id, entry_id, &mut result, &mut Vec::new());

        Ok(result)
    }

    /// Run with a temporary source override; restore the prior source (or its
    /// absence) on both success and error.
    pub fn with_source<T>(
        &mut self,
        path: &Path,
        source: &str,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let previous = self.sources.get(path).map(str::to_owned);
        self.set_source_for_path(path.to_path_buf(), source.to_string());
        let result = f(self);
        match previous {
            Some(previous) => self.set_source_for_path(path.to_path_buf(), previous),
            None => self.clear_source_for_path(path),
        }
        result
    }

    /// Load an entry file and return a fully resolved `LoadedProgram`.
    pub fn load_program(&mut self, path: &Path) -> Result<LoadedProgram, ModuleError> {
        self.load_program_inner(path)
    }

    fn load_program_inner(&mut self, path: &Path) -> Result<LoadedProgram, ModuleError> {
        let mut visiting = HashSet::new();
        let key = self.path_key(path)?;

        self.load_file(path, &mut visiting)?;

        let entry_id = self
            .paths
            .get(&key)
            .copied()
            .ok_or_else(|| ModuleError::FileNotFound(path.to_path_buf()))?;

        self.collect_program(entry_id)
    }

    /// Return raw and mapped views of the same source snapshot without mutating
    /// the graph's parsed-module cache. The mapper must preserve imports and names.
    pub fn load_program_mapped(
        &mut self,
        path: &Path,
        source: Option<&str>,
        mut map: impl FnMut(&Path, Vec<Stmt>) -> Vec<Stmt>,
    ) -> Result<(LoadedProgram, LoadedProgram), ModuleError> {
        let mut load = |graph: &mut Self| {
            graph.load_file(path, &mut HashSet::new())?;
            let entry = graph
                .file_id_for_path(path)
                .ok_or_else(|| ModuleError::FileNotFound(path.to_path_buf()))?;
            let raw = graph.collect_program(entry)?;
            let mut mapped = graph.clone();
            for module in mapped.files.values_mut() {
                module.statements = map(&module.path, std::mem::take(&mut module.statements));
            }
            Ok((raw, mapped.collect_program(entry)?))
        };
        match source {
            Some(source) => self.with_source(path, source, load),
            None => load(self),
        }
    }

    fn collect_program(&self, entry_id: FileId) -> Result<LoadedProgram, ModuleError> {
        let mut statements = Vec::new();
        self.flatten_module_stmts(entry_id, entry_id, &mut statements, &mut Vec::new());

        let mut components = HashMap::new();
        self.collect_components_recursive(entry_id, entry_id, &mut components, &mut Vec::new())?;

        // Keep definitions grouped by their source module so a function's
        // private sibling helpers resolve in the defining lexical scope.
        let mut module_fns = HashMap::new();
        let mut function_modules = HashMap::new();
        self.collect_module_function_scopes(
            entry_id,
            &mut Vec::new(),
            &mut module_fns,
            &mut function_modules,
        );
        let mut sourced_statements = Vec::new();
        self.flatten_module_stmts_with_origin(entry_id, &mut sourced_statements, &mut Vec::new());
        let scene_paths = sourced_statements
            .into_iter()
            .filter_map(|(path, stmt)| match stmt {
                Stmt::Scene { name, .. } => Some((name, path)),
                _ => None,
            })
            .collect();

        let mut namespaces = HashMap::new();
        // Collect namespaces from the entry file's direct aliased imports,
        // resolving re-exports transitively.
        if let Some(entry_module) = self.files.get(&entry_id) {
            // Component positions and particle_shape references share the
            // entry module's qualified import names as well as its flat names.
            if let Some(scope) = function_modules.get(&entry_module.path) {
                components.extend(
                    scope
                        .components
                        .iter()
                        .filter(|(name, _)| name.contains("::"))
                        .map(|(name, entry)| (name.clone(), entry.clone())),
                );
            }
            for imp in &entry_module.imports {
                if let Some(alias) = &imp.1 {
                    let import_path = Self::resolve_path(&entry_module.path, &imp.0);
                    if let Some(import_id) = self.file_id_for_path(&import_path) {
                        let resolved_exports = self.collect_resolved_exports(import_id);
                        let resolved_type_exports = self.collect_resolved_type_exports(import_id);
                        let resolved_component_exports =
                            self.collect_resolved_component_exports(import_id);
                        let resolved_function_exports =
                            self.collect_resolved_function_exports(import_id);
                        let resolved_scenes = self.collect_resolved_scenes(import_id);
                        let resolved_namespaces = self.collect_resolved_namespaces(import_id);
                        namespaces.insert(
                            alias.clone(),
                            Namespace {
                                definition_path: import_path.clone(),
                                exports: resolved_exports,
                                type_exports: resolved_type_exports,
                                component_exports: resolved_component_exports,
                                function_exports: resolved_function_exports,
                                scenes: resolved_scenes,
                                namespaces: resolved_namespaces,
                            },
                        );
                    }
                }
            }
        }

        Ok(LoadedProgram {
            statements,
            components,
            function_context: FunctionContext {
                source_files: std::sync::Arc::new(
                    function_modules
                        .keys()
                        .filter_map(|path| self.paths.get(path).map(|id| (*id, path.clone())))
                        .collect(),
                ),
                visible: std::sync::Arc::new(module_fns.clone()),
                modules: std::sync::Arc::new(function_modules),
                scene_paths: std::sync::Arc::new(scene_paths),
            },
            module_fns,
            namespaces,
        })
    }

    /// Load an entry file with optional source override and return a fully resolved
    /// `LoadedProgram`.
    pub fn load_program_with_source(
        &mut self,
        path: &Path,
        source: Option<&str>,
    ) -> Result<LoadedProgram, ModuleError> {
        match source {
            Some(source) => self.with_source(path, source, |graph| graph.load_program_inner(path)),
            None => self.load_program(path),
        }
    }

    /// Collect module-scoped functions from a list of statements.
    /// Walks into body-bearing statements while preserving source declarations.
    #[doc(hidden)]
    pub fn collect_module_fns(stmts: &[Stmt]) -> HashMap<String, FnTemplate> {
        let mut functions = HashMap::new();
        for stmt in stmts {
            Self::collect_module_fns_from_stmt(stmt, Path::new(""), &mut functions);
        }
        functions
    }

    fn collect_module_fns_from_stmt(
        stmt: &Stmt,
        definition_path: &Path,
        functions: &mut HashMap<String, FnTemplate>,
    ) {
        match stmt {
            Stmt::FnDecl {
                is_pub,
                name,
                params,
                return_type,
                body,
                span,
            } => {
                functions.insert(
                    name.clone(),
                    FnTemplate {
                        params: params.clone(),
                        return_type: return_type.clone(),
                        body: body.clone(),
                        is_pub: *is_pub,
                        definition_path: definition_path.to_path_buf(),
                        span: *span,
                        instance_index: None,
                        component_captures: Vec::new(),
                    },
                );
            },
            Stmt::Keyframe { body, .. }
            | Stmt::RelativeKeyframe { body, .. }
            | Stmt::Sequence { body, .. }
            | Stmt::Stagger { body, .. }
            | Stmt::Always { body, .. }
            | Stmt::ForLoop { body, .. } => {
                for stmt in body {
                    Self::collect_module_fns_from_stmt(stmt, definition_path, functions);
                }
            },
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                for stmt in then_branch {
                    Self::collect_module_fns_from_stmt(stmt, definition_path, functions);
                }
                if let Some(else_body) = else_branch {
                    for stmt in else_body {
                        Self::collect_module_fns_from_stmt(stmt, definition_path, functions);
                    }
                }
            },
            Stmt::Match { arms, .. } => {
                for (_, body) in arms {
                    for stmt in body {
                        Self::collect_module_fns_from_stmt(stmt, definition_path, functions);
                    }
                }
            },
            _ => {},
        }
    }

    fn collect_module_function_scopes(
        &self,
        file_id: FileId,
        visited: &mut Vec<FileId>,
        visible: &mut HashMap<String, FnTemplate>,
        scopes: &mut HashMap<PathBuf, FunctionModule>,
    ) {
        if visited.contains(&file_id) {
            return;
        }
        let Some(module) = self.files.get(&file_id) else {
            return;
        };
        visited.push(file_id);
        for (import_path, alias) in &module.imports {
            let resolved = Self::resolve_path(&module.path, import_path);
            if let Some(import_id) = self.file_id_for_path(&resolved) {
                if alias.is_some() {
                    let mut hidden = HashMap::new();
                    self.collect_module_function_scopes(import_id, visited, &mut hidden, scopes);
                } else {
                    self.collect_module_function_scopes(import_id, visited, visible, scopes);
                }
            }
        }
        let local = Self::collect_module_fns_at_path(&module.statements, &module.path);
        visible.extend(local.clone());
        scopes.insert(
            module.path.clone(),
            FunctionModule {
                statements: module.statements.clone(),
                functions: local,
                visible_functions: self.collect_visible_module_functions(file_id, &mut Vec::new()),
                namespaces: self.collect_resolved_namespaces(file_id),
                components: self.collect_function_module_components(file_id, true, &mut Vec::new()),
            },
        );
        visited.pop();
    }

    /// Collect the component names visible from one source module. Imported
    /// unaliased components keep their public simple names; aliased imports are
    /// qualified so private definitions never leak into the caller's scope.
    fn collect_function_module_components(
        &self,
        file_id: FileId,
        include_private: bool,
        visited: &mut Vec<FileId>,
    ) -> HashMap<String, ComponentEntry> {
        if visited.contains(&file_id) {
            return HashMap::new();
        }
        let Some(module) = self.files.get(&file_id) else {
            return HashMap::new();
        };
        visited.push(file_id);
        let mut components = HashMap::new();
        for (import_path, alias) in &module.imports {
            let resolved = Self::resolve_path(&module.path, import_path);
            let Some(import_id) = self.file_id_for_path(&resolved) else {
                continue;
            };
            let imported = self.collect_function_module_components(import_id, false, visited);
            for (name, entry) in imported {
                let visible_name =
                    alias.as_ref().map_or(name.clone(), |alias| format!("{alias}::{name}"));
                components.insert(visible_name, entry);
            }
        }
        for definition in module.statements.iter().filter_map(|stmt| match stmt {
            Stmt::ComponentDef(definition, _) => Some(definition),
            _ => None,
        }) {
            if !include_private && !definition.is_pub {
                continue;
            }
            let methods = collect_component_functions(definition, &module.path);
            components.insert(
                definition.name.clone(),
                ComponentEntry {
                    definition: definition.clone(),
                    source_path: module.path.clone(),
                    methods,
                },
            );
        }
        visited.pop();
        components
    }

    /// Resolve functions addressable without a namespace from one source file.
    fn collect_visible_module_functions(
        &self,
        file_id: FileId,
        visited: &mut Vec<FileId>,
    ) -> HashMap<String, FnTemplate> {
        if visited.contains(&file_id) {
            return HashMap::new();
        }
        let Some(module) = self.files.get(&file_id) else {
            return HashMap::new();
        };
        visited.push(file_id);
        let mut visible = HashMap::new();
        for (import_path, alias) in &module.imports {
            if alias.is_some() {
                continue;
            }
            let resolved = Self::resolve_path(&module.path, import_path);
            if let Some(import_id) = self.file_id_for_path(&resolved) {
                visible.extend(self.collect_visible_module_functions(import_id, visited));
            }
        }
        visible.extend(Self::collect_module_fns_at_path(&module.statements, &module.path));
        visited.pop();
        visible
    }

    fn collect_module_fns_at_path(
        stmts: &[Stmt],
        definition_path: &Path,
    ) -> HashMap<String, FnTemplate> {
        let mut functions = HashMap::new();
        for stmt in stmts {
            Self::collect_module_fns_from_stmt(stmt, definition_path, &mut functions);
        }
        functions
    }

    fn collect_resolved_function_exports(&self, file_id: FileId) -> HashMap<String, FnTemplate> {
        let Some(module) = self.files.get(&file_id) else {
            return HashMap::new();
        };
        Self::collect_module_fns_at_path(&module.statements, &module.path)
            .into_iter()
            .filter(|(_, function)| function.is_pub)
            .collect()
    }

    /// Collect resolved exports for a module, resolving re-export paths transitively.
    fn collect_resolved_exports(&self, file_id: FileId) -> HashMap<String, Expr> {
        let module = match self.files.get(&file_id) {
            Some(m) => m,
            None => return HashMap::new(),
        };

        let import_namespaces = self.collect_resolved_namespaces(file_id);

        let raw_exports = collect_pub_lets(&module.statements);
        let import_refs: HashMap<String, &Namespace> =
            import_namespaces.iter().map(|(k, v)| (k.clone(), v)).collect();
        resolve_exports(raw_exports, &import_refs)
    }

    /// Collect exported type aliases from a module.
    fn collect_resolved_type_exports(&self, file_id: FileId) -> HashMap<String, TypeAnnotation> {
        let Some(module) = self.files.get(&file_id) else {
            return HashMap::new();
        };
        collect_pub_type_aliases(&module.statements)
    }

    /// Collect exported component definitions from a module.
    fn collect_resolved_component_exports(&self, file_id: FileId) -> HashMap<String, ComponentDef> {
        let Some(module) = self.files.get(&file_id) else {
            return HashMap::new();
        };
        collect_pub_components(&module.statements)
    }

    /// Collect nested namespaces for a module's aliased imports.
    fn collect_resolved_namespaces(&self, file_id: FileId) -> HashMap<String, Namespace> {
        let mut namespaces = HashMap::new();
        let Some(module) = self.files.get(&file_id) else {
            return namespaces;
        };

        for imp in &module.imports {
            let Some(alias) = &imp.1 else {
                continue;
            };
            let import_path = Self::resolve_path(&module.path, &imp.0);
            let Some(sub_id) = self.file_id_for_path(&import_path) else {
                continue;
            };
            namespaces.insert(
                alias.clone(),
                Namespace {
                    definition_path: import_path.clone(),
                    exports: self.collect_resolved_exports(sub_id),
                    type_exports: self.collect_resolved_type_exports(sub_id),
                    component_exports: self.collect_resolved_component_exports(sub_id),
                    function_exports: self.collect_resolved_function_exports(sub_id),
                    scenes: self.collect_resolved_scenes(sub_id),
                    namespaces: self.collect_resolved_namespaces(sub_id),
                },
            );
        }

        namespaces
    }

    /// Collect resolved scene data for a module, flattening the module's
    /// statements and extracting `Stmt::Scene` nodes with their file prelude.
    fn collect_resolved_scenes(&self, file_id: FileId) -> HashMap<String, SceneData> {
        let module = match self.files.get(&file_id) {
            Some(m) => m,
            None => return HashMap::new(),
        };

        let mut sourced = Vec::new();
        let mut visited = Vec::new();
        self.flatten_module_stmts_with_origin(file_id, &mut sourced, &mut visited);
        let flat = sourced.iter().map(|(_, stmt)| stmt.clone()).collect::<Vec<_>>();

        let mut scenes = collect_scenes_from_stmts(&flat);
        let scene_paths = sourced
            .iter()
            .filter_map(|(path, stmt)| match stmt {
                Stmt::Scene { name, .. } => Some((name.clone(), path.clone())),
                _ => None,
            })
            .collect::<HashMap<_, _>>();
        for (name, scene) in &mut scenes {
            scene.definition_path =
                scene_paths.get(name).cloned().unwrap_or_else(|| module.path.clone());
        }

        // Recursively collect scenes from aliased sub-imports.
        // These are available as "alias.SceneName" in the parent namespace.
        for imp in &module.imports {
            if let Some(alias) = &imp.1 {
                let import_path = Self::resolve_path(&module.path, &imp.0);
                if let Some(sub_id) = self.file_id_for_path(&import_path) {
                    let sub_scenes = self.collect_resolved_scenes(sub_id);
                    for (name, data) in sub_scenes {
                        scenes.insert(format!("{}.{}", alias, name), data);
                    }
                }
            }
        }

        scenes
    }

    /// Flatten statements while retaining the source module for each statement.
    fn flatten_module_stmts_with_origin(
        &self,
        file_id: FileId,
        result: &mut Vec<(PathBuf, Stmt)>,
        visited: &mut Vec<FileId>,
    ) {
        if visited.contains(&file_id) {
            return;
        }
        visited.push(file_id);
        if let Some(module) = self.files.get(&file_id) {
            for (import_path, alias) in &module.imports {
                if alias.is_some() {
                    continue;
                }
                let resolved = Self::resolve_path(&module.path, import_path);
                if let Some(import_id) = self.file_id_for_path(&resolved) {
                    self.flatten_module_stmts_with_origin(import_id, result, visited);
                }
            }
            for stmt in &module.statements {
                if let Some(stmt) = strip_imports(stmt) {
                    result.push((module.path.clone(), stmt));
                }
            }
        }
        visited.pop();
    }

    /// Inline direct imports with a cycle guard. Aliased imports stay in
    /// their own namespaces.
    fn flatten_module_stmts(
        &self,
        file_id: FileId,
        entry_id: FileId,
        result: &mut Vec<Stmt>,
        visited: &mut Vec<FileId>,
    ) {
        if visited.contains(&file_id) {
            return;
        }
        visited.push(file_id);

        if let Some(module) = self.files.get(&file_id) {
            for imp in &module.imports {
                if imp.1.is_some() {
                    continue; // Aliased imports are not flattened
                }
                let import_path = Self::resolve_path(&module.path, &imp.0);
                if let Some(import_id) = self.file_id_for_path(&import_path) {
                    self.flatten_module_stmts(import_id, entry_id, result, visited);
                }
            }

            for stmt in &module.statements {
                let stripped = if file_id == entry_id {
                    strip_imports_preserving_keyframe_spans(stmt)
                } else {
                    strip_imports(stmt)
                };
                if let Some(stmt) = stripped {
                    result.push(stmt);
                }
            }
        }
    }

    fn collect_components_recursive(
        &self,
        file_id: FileId,
        entry_id: FileId,
        components: &mut HashMap<String, ComponentEntry>,
        visited: &mut Vec<FileId>,
    ) -> Result<(), ModuleError> {
        if visited.contains(&file_id) {
            return Ok(());
        }
        visited.push(file_id);

        if let Some(module) = self.files.get(&file_id) {
            for imp in &module.imports {
                let import_path = Self::resolve_path(&module.path, &imp.0);
                if let Some(import_id) = self.file_id_for_path(&import_path) {
                    self.collect_components_recursive(import_id, entry_id, components, visited)?;
                }
            }

            for definition in collect_component_defs(&module.statements) {
                if file_id != entry_id && !definition.is_pub {
                    continue;
                }

                if let Some(existing) = components.get(&definition.name) {
                    return Err(ModuleError::DuplicateComponent {
                        name: definition.name.clone(),
                        first_path: existing.source_path.clone(),
                        second_path: module.path.clone(),
                    });
                }

                let methods = collect_component_functions(&definition, &module.path);
                components.insert(
                    definition.name.clone(),
                    ComponentEntry {
                        definition,
                        source_path: module.path.clone(),
                        methods,
                    },
                );
            }
        }

        Ok(())
    }
}

impl Default for ModuleGraph {
    fn default() -> Self {
        Self::new()
    }
}
