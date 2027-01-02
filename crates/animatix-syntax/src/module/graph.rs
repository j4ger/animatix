use super::helpers::*;
use super::*;

fn parse_module(path: &Path, source: &str, file: FileId) -> Result<Vec<Stmt>, ModuleError> {
    let parsed = crate::parser::parse_impl_without_tokens(source, Some(file));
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
                crate::token::TokenIssueKind::UnterminatedMath => None,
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

    /// Return the in-memory or built-in stdlib source for a path, if any.
    pub fn source(&self, path: &Path) -> Option<&str> {
        self.sources
            .get(path)
            .or_else(|| std_modules::std_source_for_virtual_path(path))
    }

    /// Insert or replace a source without clearing unrelated parsed modules.
    ///
    /// Only the replaced path is invalidated. This is the right granularity for
    /// temporary source overrides and analyzer workspace updates, where other
    /// imported files remain unchanged.
    pub fn upsert_source(&mut self, path: PathBuf, source: impl Into<String>) {
        let _ = self.set_source_for_path(path, source.into());
    }

    /// Update a source override and return any previously loaded dependent
    /// paths that were evicted so callers (such as `Workspace`) can reload them.
    pub fn upsert_source_and_evicted(
        &mut self,
        path: PathBuf,
        source: impl Into<String>,
    ) -> Vec<PathBuf> {
        self.set_source_for_path(path, source.into())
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
        self.files.get(&id).map(|module| {
            module
                .symbols
                .get_or_init(|| crate::symbol_table::SymbolTable::build(&module.statements))
                .clone()
        })
    }

    /// Resolve imports for a file and return a merged symbol table containing
    /// local symbols plus exported symbols from imported files.
    ///
    /// This mirrors the analyzer's virtual workspace semantics: aliased imports
    /// become namespaces, direct imports are flattened, and missing imports are
    /// skipped instead of failing the whole workspace.
    pub fn resolve_symbols(&self, path: &Path) -> crate::symbol_table::SymbolTable {
        let Some(entry_id) = self.file_id_for_path(path) else {
            return crate::symbol_table::SymbolTable::default();
        };
        let mut visited = HashSet::new();
        self.resolve_symbols_by_id(entry_id, &mut visited)
    }

    /// Resolve only the symbols imported by `path` (excluding `path`'s own local
    /// declarations), so incremental analyzers can cache imported symbols across
    /// edits to `path` without retaining stale local declarations.
    pub fn resolve_import_symbols(&self, path: &Path) -> crate::symbol_table::SymbolTable {
        let Some(entry_id) = self.file_id_for_path(path) else {
            return crate::symbol_table::SymbolTable::default();
        };
        let Some(module) = self.files.get(&entry_id) else {
            return crate::symbol_table::SymbolTable::default();
        };
        let mut merged = crate::symbol_table::SymbolTable::default();
        let mut visited = HashSet::from([entry_id]);
        self.merge_module_imports(module, &mut merged, &mut visited);
        merged
    }

    fn resolve_symbols_by_id(
        &self,
        file_id: FileId,
        visited: &mut HashSet<FileId>,
    ) -> crate::symbol_table::SymbolTable {
        let Some(module) = self.files.get(&file_id) else {
            return crate::symbol_table::SymbolTable::default();
        };
        let mut merged = module
            .symbols
            .get_or_init(|| crate::symbol_table::SymbolTable::build(&module.statements))
            .clone();
        if !visited.insert(file_id) {
            return merged;
        }

        self.merge_module_imports(module, &mut merged, visited);

        visited.remove(&file_id);
        merged
    }

    fn merge_module_imports(
        &self,
        module: &ParsedModule,
        merged: &mut crate::symbol_table::SymbolTable,
        visited: &mut HashSet<FileId>,
    ) {
        if let Some(resolved_imports) = &module.resolved_imports {
            for (import_id, alias) in resolved_imports {
                let resolved = self.resolve_symbols_by_id(*import_id, visited);
                merge_resolved_import(merged, alias.as_deref(), &resolved);
            }
        } else {
            for (import_path, alias) in &module.imports {
                let resolved_path = Self::resolve_path(&module.path, import_path);
                if let Some(import_id) = self.file_id_for_path(&resolved_path) {
                    let resolved = self.resolve_symbols_by_id(import_id, visited);
                    merge_resolved_import(merged, alias.as_deref(), &resolved);
                }
            }
        }
    }

    /// Cache local symbols without resolving imports, so analyzers can handle
    /// missing imports. `load_program` later resolves imports normally and
    /// reuses the cached module.
    pub fn load_file_standalone(&mut self, path: &Path) -> Result<(), ModuleError> {
        let key = self.path_key(path)?;
        if self.paths.get(&key).is_some_and(|id| self.files.contains_key(id)) {
            return Ok(());
        }

        let source = self
            .source(&key)
            .map(str::to_owned)
            .ok_or_else(|| ModuleError::FileNotFound(key.clone()))?;
        let id = self.source_id(&key);
        let statements = parse_module(&key, &source, id)?;
        let imports = collect_imports(&statements);
        let has_scenes = statements.iter().any(|stmt| matches!(stmt, Stmt::Scene { .. }));
        self.paths.insert(key.clone(), id);
        self.files.insert(
            id,
            ParsedModule {
                path: key,
                statements,
                imports,
                resolved_imports: None,
                has_scenes,
                symbols: std::sync::OnceLock::new(),
            },
        );
        Ok(())
    }

    fn set_source_for_path(&mut self, path: PathBuf, source: String) -> Vec<PathBuf> {
        self.sources.add_source(path.clone(), source);
        let path = source_map::normalize_path(&path);
        self.invalidate_file_and_dependents(&path)
    }

    /// Remove a source override without clearing unrelated parsed modules.
    fn clear_source_for_path(&mut self, path: &Path) {
        self.sources.remove_source(path);
        let path = source_map::normalize_path(path);
        let _ = self.invalidate_file_and_dependents(&path);
    }

    /// Invalidate a path plus every parsed module that (transitively) imports
    /// it, so parents cannot keep using a stale version of the replaced file.
    /// Returns the evicted dependent paths (excluding `changed`).
    fn invalidate_file_and_dependents(&mut self, changed: &Path) -> Vec<PathBuf> {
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
        let mut evicted_dependents = Vec::new();
        for path in removed {
            if let Some(old_id) = self.paths.remove(&path) {
                self.files.remove(&old_id);
                if path != changed {
                    evicted_dependents.push(path);
                }
            }
        }
        evicted_dependents
    }

    fn path_key(&self, path: &Path) -> Result<PathBuf, ModuleError> {
        let normalized = source_map::normalize_path(path);
        if self.sources.contains(&normalized) || std_modules::is_std_virtual_path(&normalized) {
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
        if let Some(canonical) = std_modules::normalize_std_import(import_path) {
            return std_modules::std_virtual_path(canonical);
        }
        source_map::resolve_import(base_file, import_path)
    }

    fn load_file(
        &mut self,
        path: &Path,
        visiting: &mut HashSet<PathBuf>,
    ) -> Result<LoadResult, ModuleError> {
        if !std_modules::is_std_virtual_path(path) {
            self.observe_disk_source(path);
        }
        let key = self.path_key(path)?;

        if let Some(&id) = self.paths.get(&key) {
            if let Some(module) = self.files.get(&id)
                && module.resolved_imports.is_some()
            {
                let import_ids = self.collect_import_ids(id);
                return Ok(LoadResult { id, import_ids });
            }
            // Module was previously loaded standalone; resolve its imports now.
            if let Some(imports) = self.files.get(&id).map(|m| m.imports.clone()) {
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
                let mut all_import_ids = Vec::new();
                let mut seen_import_ids = HashSet::new();
                let mut resolved_imports = Vec::with_capacity(imports.len());
                for import in &imports {
                    let import_path = Self::resolve_path(&key, &import.0);
                    let result = match self.load_file(&import_path, visiting) {
                        Ok(res) => res,
                        Err(err) => {
                            visiting.remove(&key);
                            return Err(err);
                        },
                    };
                    resolved_imports.push((result.id, import.1.clone()));
                    Self::extend_unique_import_ids(
                        &mut all_import_ids,
                        &mut seen_import_ids,
                        result.id,
                        result.import_ids,
                    );
                }
                if let Some(module) = self.files.get_mut(&id) {
                    module.resolved_imports = Some(resolved_imports);
                }
                visiting.remove(&key);
                return Ok(LoadResult {
                    id,
                    import_ids: all_import_ids,
                });
            }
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

        let source = if let Some(source) = self.source(&key) {
            source.to_owned()
        } else {
            self.read_disk_source(path, &key)
                .map_err(|_| ModuleError::FileNotFound(key.clone()))?
        };

        let id = self.source_id(&key);
        let statements = parse_module(&key, &source, id)?;

        let imports = collect_imports(&statements);
        let has_scenes = statements.iter().any(|stmt| matches!(stmt, Stmt::Scene { .. }));

        let mut all_import_ids = Vec::new();
        let mut seen_import_ids = HashSet::new();
        let mut resolved_imports = Vec::with_capacity(imports.len());

        for import in &imports {
            let import_path = Self::resolve_path(&key, &import.0);

            let result = match self.load_file(&import_path, visiting) {
                Ok(res) => res,
                Err(err) => {
                    visiting.remove(&key);
                    return Err(err);
                },
            };
            resolved_imports.push((result.id, import.1.clone()));
            Self::extend_unique_import_ids(
                &mut all_import_ids,
                &mut seen_import_ids,
                result.id,
                result.import_ids,
            );
        }

        self.paths.insert(key.clone(), id);

        let module = ParsedModule {
            path: key.clone(),
            statements,
            imports,
            resolved_imports: Some(resolved_imports),
            has_scenes,
            symbols: std::sync::OnceLock::new(),
        };

        self.files.insert(id, module);

        visiting.remove(&key);

        Ok(LoadResult {
            id,
            import_ids: all_import_ids,
        })
    }

    fn extend_unique_import_ids(
        all_import_ids: &mut Vec<FileId>,
        seen_import_ids: &mut HashSet<FileId>,
        direct_id: FileId,
        transitive_ids: Vec<FileId>,
    ) {
        if seen_import_ids.insert(direct_id) {
            all_import_ids.push(direct_id);
        }
        for transitive_id in transitive_ids {
            if seen_import_ids.insert(transitive_id) {
                all_import_ids.push(transitive_id);
            }
        }
    }

    fn collect_import_ids(&self, file_id: FileId) -> Vec<FileId> {
        let mut collected = Vec::new();
        let mut seen = HashSet::from([file_id]);
        let mut queue = std::collections::VecDeque::from([file_id]);
        while let Some(current) = queue.pop_front() {
            let Some(edges) =
                self.files.get(&current).and_then(|module| module.resolved_imports.as_ref())
            else {
                continue;
            };
            for &(target_id, _) in edges {
                if seen.insert(target_id) {
                    collected.push(target_id);
                    queue.push_back(target_id);
                }
            }
        }
        collected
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
            Some(previous) => {
                let _ = self.set_source_for_path(path.to_path_buf(), previous);
            },
            None => self.clear_source_for_path(path),
        }
        result
    }

    /// Load an entry file and return a fully resolved `LoadedProgram`.
    pub fn load_program(&mut self, path: &Path) -> Result<LoadedProgram, ModuleError> {
        self.load_program_inner(path)
    }

    /// Traverse reachable imports from `path` without mutating `self.files` or
    /// `self.paths`, returning every missing import path in encounter order.
    pub fn missing_imports(&mut self, path: &Path) -> Result<Vec<PathBuf>, ModuleError> {
        let mut queue = std::collections::VecDeque::from([path.to_path_buf()]);
        let mut visited = HashSet::new();
        let mut missing_paths = Vec::new();
        let mut missing_seen = HashSet::new();

        while let Some(candidate) = queue.pop_front() {
            if !std_modules::is_std_virtual_path(&candidate) {
                self.observe_disk_source(&candidate);
            }
            let key = match self.path_key(&candidate) {
                Ok(key) => key,
                Err(ModuleError::FileNotFound(missing)) => {
                    if missing_seen.insert(missing.clone()) {
                        missing_paths.push(missing);
                    }
                    continue;
                },
                Err(other) => return Err(other),
            };
            if !visited.insert(key.clone()) {
                continue;
            }
            if let Some(module) = self.paths.get(&key).and_then(|id| self.files.get(id)) {
                for (import_path, _) in &module.imports {
                    queue.push_back(Self::resolve_path(&key, import_path));
                }
                continue;
            }
            let source = if let Some(source) = self.source(&key) {
                source.to_owned()
            } else {
                match self.read_disk_source(&candidate, &key) {
                    Ok(source) => source,
                    Err(_) => {
                        if missing_seen.insert(key.clone()) {
                            missing_paths.push(key);
                        }
                        continue;
                    },
                }
            };
            let id = self.source_id(&key);
            let statements = parse_module(&key, &source, id)?;
            for (import_path, _) in collect_imports(&statements) {
                queue.push_back(Self::resolve_path(&key, &import_path));
            }
        }

        Ok(missing_paths)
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

    /// Return raw and optionally mapped views of the same source snapshot without
    /// mutating the graph's parsed-module cache. When no reachable module matches
    /// `needs_map`, cloning, mapping, and the second collection pass are skipped.
    /// The mapper must preserve imports and names.
    pub fn load_program_mapped(
        &mut self,
        path: &Path,
        source: Option<&str>,
        needs_map: impl Fn(&[Stmt]) -> bool,
        mut map: impl FnMut(&Path, Vec<Stmt>) -> Vec<Stmt>,
    ) -> Result<(LoadedProgram, Option<LoadedProgram>), ModuleError> {
        let mut load = |graph: &mut Self| {
            let loaded = graph.load_file(path, &mut HashSet::new())?;
            let entry = loaded.id;
            let raw = graph.collect_program(entry)?;
            let should_map = std::iter::once(entry)
                .chain(loaded.import_ids.iter().copied())
                .filter_map(|id| graph.files.get(&id))
                .any(|module| needs_map(&module.statements));
            if !should_map {
                return Ok((raw, None));
            }
            let mut mapped = graph.clone();
            for module in mapped.files.values_mut() {
                module.statements = map(&module.path, std::mem::take(&mut module.statements));
                module.symbols = std::sync::OnceLock::new();
            }
            Ok((raw, Some(mapped.collect_program(entry)?)))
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
        let mut ns_cache = HashMap::new();
        self.collect_module_function_scopes(
            entry_id,
            &mut Vec::new(),
            &mut module_fns,
            &mut function_modules,
            &mut ns_cache,
        );
        let mut scene_paths = HashMap::new();
        self.collect_scene_paths(entry_id, &mut scene_paths, &mut Vec::new());

        let entry_scope =
            self.files.get(&entry_id).and_then(|module| function_modules.get(&module.path));
        let namespaces = if let Some(scope) = entry_scope {
            // Component positions and particle_shape references also accept qualified names.
            components.extend(
                scope
                    .components
                    .iter()
                    .filter(|(name, _)| name.contains("::"))
                    .map(|(name, entry)| (name.clone(), entry.clone())),
            );
            scope.namespaces.clone()
        } else {
            HashMap::new()
        };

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

    pub(super) fn collect_module_fns_from_stmt(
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
            | Stmt::RelativeEndKeyframe { body, .. }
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
            for (import_id, alias) in module.resolved_imports.as_deref().unwrap_or_default() {
                if alias.is_some() {
                    continue; // Aliased imports are not flattened
                }
                self.flatten_module_stmts(*import_id, entry_id, result, visited);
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
            for (import_id, _) in module.resolved_imports.as_deref().unwrap_or_default() {
                self.collect_components_recursive(*import_id, entry_id, components, visited)?;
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

fn merge_resolved_import(
    merged: &mut crate::symbol_table::SymbolTable,
    alias: Option<&str>,
    resolved: &crate::symbol_table::SymbolTable,
) {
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
        merged.namespaces.insert(alias.to_string(), exported);
    } else {
        // Direct import: merge all symbols (backward-compatible flatten).
        merged.merge(resolved);
    }
}

impl Default for ModuleGraph {
    fn default() -> Self {
        Self::new()
    }
}
