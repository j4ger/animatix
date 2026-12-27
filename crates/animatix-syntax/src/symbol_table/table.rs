use super::*;

impl SymbolTable {
    /// Merge symbols from another table into this one.
    pub fn merge(&mut self, other: &SymbolTable) {
        if let Some(scope) = &other.spatial_imports {
            self.spatial_imports = Some(scope.clone());
        }
        for (name, info) in &other.labels {
            if !self.labels.contains_key(name) {
                self.labels.insert(name.clone(), info.clone());
            }
        }
        for (name, info) in &other.components {
            // Cross-file component visibility requires `pub`, including for
            // direct imports. ModuleGraph applies the same rule when building
            // its component registry.
            if info.is_pub && !self.components.contains_key(name) {
                self.components.insert(name.clone(), info.clone());
            }
        }
        for (name, def) in &other.component_defs {
            if def.is_pub && !self.component_defs.contains_key(name) {
                self.component_defs.insert(name.clone(), def.clone());
            }
        }
        for (name, info) in &other.scenes {
            if !self.scenes.contains_key(name) {
                self.scenes.insert(name.clone(), info.clone());
            }
        }
        for (name, annotation) in &other.type_aliases {
            self.type_aliases.entry(name.clone()).or_insert_with(|| annotation.clone());
        }
        for (name, props) in &other.extra_properties {
            for prop in props {
                self.insert_property(name.clone(), prop.clone());
            }
        }
        for (ty, prop_map) in &other.extra_property_types {
            for (prop, value_ty) in prop_map {
                self.insert_property_type_if_absent(ty.clone(), prop.clone(), value_ty.clone());
            }
        }
        for name in &other.pub_functions {
            self.extra_functions.insert(name.clone());
            self.pub_functions.insert(name.clone());
        }
        for (name, function) in &other.function_defs {
            if function.is_pub {
                self.function_defs.entry(name.clone()).or_insert_with(|| function.clone());
            }
        }
        // The unused-label pass reads three sets besides `labels`, and a
        // direct import flattens `labels` without them, which made every
        // private name in an imported library look unused *in the importing
        // file* — `check examples/animation/36_light_pack.amx` reported
        // `Unused binding: 'p'` for a `let` inside `Ticker`'s `always` block
        // that the very next line reads, at the importer's 1:1. References
        // belong to the table that declares the name, and the component/array
        // exemptions are not scene actors in either file, so all three travel
        // with the labels they describe.
        for name in &other.referenced_labels {
            self.referenced_labels.insert(name.clone());
        }
        for name in &other.component_internal_labels {
            self.component_internal_labels.insert(name.clone());
        }
        for name in &other.array_labels {
            self.array_labels.insert(name.clone());
        }
        // Labels/components/namespaces feed the memoized type environment.
        self.type_env_cache = std::sync::OnceLock::new();
    }

    /// Return a table containing only exports visible through an aliased
    /// import: `pub let` values, `pub component` definitions, `pub type`
    /// aliases, scenes, and nested namespaces.
    pub fn exported_namespace(&self) -> SymbolTable {
        SymbolTable {
            labels: self
                .labels
                .iter()
                .filter(|(_, info)| info.is_pub && matches!(info.kind, LabelKind::Let))
                .map(|(name, info)| (name.clone(), info.clone()))
                .collect(),
            components: self
                .components
                .iter()
                .filter(|(_, info)| info.is_pub)
                .map(|(name, info)| (name.clone(), info.clone()))
                .collect(),
            component_defs: self
                .component_defs
                .iter()
                .filter(|(_, def)| def.is_pub)
                .map(|(name, def)| (name.clone(), def.clone()))
                .collect(),
            type_aliases: self.type_aliases.clone(),
            extra_functions: self.pub_functions.clone(),
            pub_functions: self.pub_functions.clone(),
            function_defs: self
                .function_defs
                .iter()
                .filter(|(_, function)| function.is_pub)
                .map(|(name, function)| (name.clone(), function.clone()))
                .collect(),
            scenes: self.scenes.clone(),
            namespaces: self.namespaces.clone(),
            ..Default::default()
        }
    }

    /// Resolve a namespace table by qualified path (e.g., `lib::inner`).
    pub fn namespace_table(&self, qualified_name: &str) -> Option<&SymbolTable> {
        let Some((namespace, rest)) = qualified_name.split_once("::") else {
            return self.namespaces.get(qualified_name);
        };
        let ns = self.namespaces.get(namespace)?;
        ns.namespace_table(rest)
    }

    /// Look up a label by namespace-qualified name (e.g., `lib::inner::value`).
    /// Returns the label info if found in the specified namespace.
    pub fn resolve_namespaced_label(&self, qualified_name: &str) -> Option<&LabelInfo> {
        resolve_namespaced(self, qualified_name, |table| &table.labels)
    }

    /// Look up a component by namespace-qualified name (e.g., `lib::inner::MyComponent`).
    pub fn resolve_namespaced_component(&self, qualified_name: &str) -> Option<&ComponentInfo> {
        resolve_namespaced(self, qualified_name, |table| &table.components)
    }

    /// Look up a component AST definition by namespace-qualified name (e.g., `lib::inner::MyComponent`).
    pub fn resolve_namespaced_component_def(
        &self,
        qualified_name: &str,
    ) -> Option<&crate::ast::ComponentDef> {
        resolve_namespaced(self, qualified_name, |table| &table.component_defs)
    }

    /// Get all labels in a specific namespace (for completions).
    pub fn namespace_labels(&self, namespace: &str) -> Vec<&str> {
        self.namespace_table(namespace)
            .map(|ns| ns.labels.keys().map(|s| s.as_str()).collect())
            .unwrap_or_default()
    }

    /// Get all components in a specific namespace (for completions).
    pub fn namespace_components(&self, namespace: &str) -> Vec<&str> {
        self.namespace_table(namespace)
            .map(|ns| ns.components.keys().map(|s| s.as_str()).collect())
            .unwrap_or_default()
    }

    /// Resolve a public function by `module::name` through nested namespaces.
    pub fn resolve_namespaced_function(&self, qualified_name: &str) -> Option<&FunctionInfo> {
        resolve_namespaced(self, qualified_name, |table| &table.function_defs)
    }

    /// Resolve a type alias by `module::Name` through nested namespaces.
    pub fn resolve_namespaced_type_alias(&self, qualified_name: &str) -> Option<&TypeAnnotation> {
        resolve_namespaced(self, qualified_name, |table| &table.type_aliases)
    }
}

/// Resolve a `::`-qualified name through nested namespaces and read `map` from the
/// namespace that owns its last segment.
fn resolve_namespaced<'a, T>(
    mut table: &'a SymbolTable,
    qualified_name: &str,
    map: fn(&SymbolTable) -> &HashMap<String, T>,
) -> Option<&'a T> {
    let mut rest = qualified_name;
    loop {
        let (namespace, tail) = rest.split_once("::")?;
        table = table.namespaces.get(namespace)?;
        if !tail.contains("::") {
            return map(table).get(tail);
        }
        rest = tail;
    }
}
