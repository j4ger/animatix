use super::helpers::*;
use super::*;

impl ModuleGraph {
    pub(super) fn collect_module_function_scopes(
        &self,
        file_id: FileId,
        visited: &mut Vec<FileId>,
        visible: &mut HashMap<String, FnTemplate>,
        scopes: &mut HashMap<PathBuf, FunctionModule>,
        ns_cache: &mut HashMap<FileId, Namespace>,
    ) {
        if visited.contains(&file_id) {
            return;
        }
        let Some(module) = self.files.get(&file_id) else {
            return;
        };
        if let Some(existing) = scopes.get(&module.path) {
            visible.extend(existing.visible_functions.clone());
            return;
        }
        visited.push(file_id);
        for (import_id, alias) in module.resolved_imports.as_deref().unwrap_or_default() {
            if alias.is_some() {
                let mut hidden = HashMap::new();
                self.collect_module_function_scopes(
                    *import_id,
                    visited,
                    &mut hidden,
                    scopes,
                    ns_cache,
                );
            } else {
                self.collect_module_function_scopes(*import_id, visited, visible, scopes, ns_cache);
            }
        }
        let local = Self::collect_module_fns_at_path(&module.statements, &module.path);
        visible.extend(local.clone());
        let mut visible_functions = HashMap::new();
        for (import_id, alias) in module.resolved_imports.as_deref().unwrap_or_default() {
            if alias.is_some() {
                continue;
            }
            if let Some(imp_mod) = self.files.get(import_id)
                && let Some(imp_scope) = scopes.get(&imp_mod.path)
            {
                visible_functions.extend(imp_scope.visible_functions.clone());
            }
        }
        visible_functions.extend(local.clone());
        let visible_lets = self.collect_function_module_lets(file_id, true, &mut Vec::new());
        scopes.insert(
            module.path.clone(),
            FunctionModule {
                statements: module.statements.clone(),
                functions: local,
                visible_functions,
                visible_lets,
                namespaces: self.collect_resolved_namespaces(file_id, ns_cache),
                components: std::sync::Arc::new(self.collect_function_module_components(
                    file_id,
                    true,
                    &mut Vec::new(),
                )),
                type_aliases: std::sync::Arc::new(self.collect_function_module_type_aliases(
                    file_id,
                    true,
                    &mut Vec::new(),
                )),
            },
        );
        visited.pop();
    }

    /// Collect module-level `let` bindings visible without a namespace prefix.
    /// Unaliased imports contribute their public `pub let` bindings (including
    /// transitive unaliased re-exports), overlaid with this module's own `let`s.
    fn collect_function_module_lets(
        &self,
        file_id: FileId,
        include_private: bool,
        visited: &mut Vec<FileId>,
    ) -> HashMap<String, Expr> {
        if visited.contains(&file_id) {
            return HashMap::new();
        }
        let Some(module) = self.files.get(&file_id) else {
            return HashMap::new();
        };
        visited.push(file_id);
        let mut lets = HashMap::new();
        for (import_id, alias) in module.resolved_imports.as_deref().unwrap_or_default() {
            if alias.is_none() {
                lets.extend(self.collect_function_module_lets(*import_id, false, visited));
            }
        }
        if include_private {
            for stmt in &module.statements {
                if let Stmt::LetDecl { name, value, .. } = stmt {
                    lets.insert(name.clone(), value.clone());
                }
            }
        } else {
            lets.extend(collect_pub_lets(&module.statements));
        }
        visited.pop();
        lets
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
        for (import_id, alias) in module.resolved_imports.as_deref().unwrap_or_default() {
            let imported = self.collect_function_module_components(*import_id, false, visited);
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

    /// Collect the type aliases visible from one source module. Imported
    /// unaliased public aliases keep their simple names; aliased imports are
    /// qualified so private definitions never leak into the caller's scope.
    fn collect_function_module_type_aliases(
        &self,
        file_id: FileId,
        include_private: bool,
        visited: &mut Vec<FileId>,
    ) -> HashMap<String, TypeAnnotation> {
        if visited.contains(&file_id) {
            return HashMap::new();
        }
        let Some(module) = self.files.get(&file_id) else {
            return HashMap::new();
        };
        visited.push(file_id);
        let mut aliases = HashMap::new();
        for (import_id, alias) in module.resolved_imports.as_deref().unwrap_or_default() {
            let imported = self.collect_function_module_type_aliases(*import_id, false, visited);
            for (name, annotation) in imported {
                let visible_name =
                    alias.as_ref().map_or(name.clone(), |alias| format!("{alias}::{name}"));
                aliases.insert(visible_name, annotation);
            }
        }
        // Collect all local aliases first so transitive chains (even through private aliases)
        // resolve within their defining module before crossing namespace boundaries.
        let mut all_visible = aliases.clone();
        let mut local_decls: Vec<(bool, String, TypeAnnotation)> = Vec::new();
        for stmt in &module.statements {
            if let Stmt::TypeAlias {
                is_pub,
                name,
                annotation,
                ..
            } = stmt
            {
                all_visible.insert(name.clone(), annotation.clone());
                local_decls.push((*is_pub, name.clone(), annotation.clone()));
            }
        }
        for (is_pub, name, annotation) in local_decls {
            if !include_private && !is_pub {
                continue;
            }
            let mut resolved = annotation;
            let mut seen = HashSet::new();
            seen.insert(name.clone());
            while let TypeAnnotation::Alias(ref target) = resolved {
                if !seen.insert(target.clone()) {
                    break;
                }
                let Some(next) = all_visible.get(target) else {
                    break;
                };
                resolved = next.clone();
            }
            aliases.insert(name, resolved);
        }
        visited.pop();
        aliases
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

    fn resolve_namespace(
        &self,
        file_id: FileId,
        definition_path: PathBuf,
        ns_cache: &mut HashMap<FileId, Namespace>,
    ) -> Namespace {
        if let Some(cached) = ns_cache.get(&file_id) {
            return cached.clone();
        }
        let Some(module) = self.files.get(&file_id) else {
            return Namespace {
                definition_path,
                ..Namespace::default()
            };
        };
        let namespaces = self.collect_resolved_namespaces(file_id, ns_cache);
        let resolved = Namespace {
            definition_path,
            exports: resolve_exports(collect_pub_lets(&module.statements), &namespaces),
            type_exports: collect_pub_type_aliases(&module.statements),
            component_exports: collect_pub_components(&module.statements),
            function_exports: Self::collect_module_fns_at_path(&module.statements, &module.path)
                .into_iter()
                .filter(|(_, function)| function.is_pub)
                .collect(),
            scenes: self.collect_resolved_scenes(file_id),
            namespaces,
        };
        ns_cache.insert(file_id, resolved.clone());
        resolved
    }

    /// Collect nested namespaces for a module's aliased imports.
    fn collect_resolved_namespaces(
        &self,
        file_id: FileId,
        ns_cache: &mut HashMap<FileId, Namespace>,
    ) -> HashMap<String, Namespace> {
        let mut namespaces = HashMap::new();
        let Some(module) = self.files.get(&file_id) else {
            return namespaces;
        };

        for (sub_id, alias) in module.resolved_imports.as_deref().unwrap_or_default() {
            let Some(alias) = alias else {
                continue;
            };
            let Some(sub_module) = self.files.get(sub_id) else {
                continue;
            };
            namespaces.insert(
                alias.clone(),
                self.resolve_namespace(*sub_id, sub_module.path.clone(), ns_cache),
            );
        }

        namespaces
    }

    fn module_tree_has_scenes(&self, file_id: FileId, visited: &mut Vec<FileId>) -> bool {
        if visited.contains(&file_id) {
            return false;
        }
        let Some(module) = self.files.get(&file_id) else {
            return false;
        };
        if module.has_scenes {
            return true;
        }
        visited.push(file_id);
        for (import_id, _) in module.resolved_imports.as_deref().unwrap_or_default() {
            if self.module_tree_has_scenes(*import_id, visited) {
                return true;
            }
        }
        false
    }

    pub(super) fn collect_scene_paths(
        &self,
        file_id: FileId,
        scene_paths: &mut HashMap<String, PathBuf>,
        visited: &mut Vec<FileId>,
    ) {
        if visited.contains(&file_id) {
            return;
        }
        visited.push(file_id);
        if let Some(module) = self.files.get(&file_id) {
            for (import_id, alias) in module.resolved_imports.as_deref().unwrap_or_default() {
                if alias.is_some() {
                    continue;
                }
                self.collect_scene_paths(*import_id, scene_paths, visited);
            }
            if module.has_scenes {
                for stmt in &module.statements {
                    if let Stmt::Scene { name, .. } = stmt {
                        scene_paths.insert(name.clone(), module.path.clone());
                    }
                }
            }
        }
        visited.pop();
    }

    /// Collect resolved scene data for a module, flattening the module's
    /// statements and extracting `Stmt::Scene` nodes with their file prelude.
    fn collect_resolved_scenes(&self, file_id: FileId) -> HashMap<String, SceneData> {
        if !self.module_tree_has_scenes(file_id, &mut Vec::new()) {
            return HashMap::new();
        }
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
        for (sub_id, alias) in module.resolved_imports.as_deref().unwrap_or_default() {
            if let Some(alias) = alias {
                let sub_scenes = self.collect_resolved_scenes(*sub_id);
                for (name, data) in sub_scenes {
                    scenes.insert(format!("{}.{}", alias, name), data);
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
            for (import_id, alias) in module.resolved_imports.as_deref().unwrap_or_default() {
                if alias.is_some() {
                    continue;
                }
                self.flatten_module_stmts_with_origin(*import_id, result, visited);
            }
            for stmt in &module.statements {
                if let Some(stmt) = strip_imports(stmt) {
                    result.push((module.path.clone(), stmt));
                }
            }
        }
        visited.pop();
    }
}
