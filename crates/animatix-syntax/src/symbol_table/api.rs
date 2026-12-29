use std::sync::LazyLock;

use super::*;

/// Immutable process-wide built-in vocabulary shared across all [`SymbolTable`]
/// instances instead of deep-cloning ~2,500+ strings/types per keystroke or build.
pub(crate) struct BuiltinSymbols {
    pub types: HashSet<String>,
    pub keywords: HashSet<String>,
    /// Both unqualified (`fade_in`) and qualified (`std::fade_in`) prelude callables.
    pub functions: HashSet<String>,
    pub properties: HashMap<String, Vec<String>>,
    /// Fast O(1) membership check per built-in type.
    pub property_sets: HashMap<String, HashSet<String>>,
    /// Nested map `actor_type -> (property_name -> Type)` for zero-allocation lookups.
    pub property_types: HashMap<String, HashMap<String, typing::Type>>,
    pub effect_names: HashSet<String>,
}

pub(crate) fn builtin_symbols() -> &'static BuiltinSymbols {
    static BUILTINS: LazyLock<BuiltinSymbols> = LazyLock::new(|| {
        let mut types: HashSet<String> = crate::builtins::types().iter().cloned().collect();
        let keywords: HashSet<String> =
            crate::builtins::KEYWORDS.iter().map(|s| (*s).to_string()).collect();

        let callables = animatix_core::builtins::callable::callables();
        let mut functions = HashSet::with_capacity(callables.len() * 2);
        for callable in callables {
            if callable.namespace == "std" {
                functions.insert(callable.name.clone());
            }
            functions.insert(callable.qualified_name());
        }

        let mut properties = typing::known_properties().clone();
        let mut property_types: HashMap<String, HashMap<String, typing::Type>> = HashMap::new();
        for ((actor_ty, prop_name), ty) in typing::known_property_types() {
            property_types
                .entry(actor_ty.clone())
                .or_default()
                .insert(prop_name.clone(), ty.clone());
        }

        // FluentResources declarations use resource syntax without creating a drawable primitive.
        let fluent_ty = animatix_core::builtins::FLUENT_RESOURCES_TYPE;
        types.insert(fluent_ty.into());
        let message_properties = ["source", "default_locale"];
        properties.insert(
            fluent_ty.into(),
            message_properties.iter().map(|name| (*name).to_owned()).collect(),
        );
        let fluent_prop_types = property_types.entry(fluent_ty.into()).or_default();
        for name in message_properties {
            fluent_prop_types.insert(name.into(), typing::Type::Str);
        }

        // Effects are declared like actors but are not primitives; register their
        // type names and declared parameters so property diagnostics and
        // completion treat `soft: Blur, radius: 10` as valid.
        let mut effect_names = HashSet::new();
        for spec in crate::schema::effect_specs() {
            types.insert(spec.type_name.to_string());
            effect_names.insert(spec.type_name.to_string());
            let mut names: Vec<String> =
                spec.params.iter().map(|param| param.name.to_string()).collect();
            // Every effect has the implicit `enabled` toggle (runtime default
            // `true`); seed it so `soft.enabled = true` validates.
            names.push("enabled".to_string());
            properties.insert(spec.type_name.to_string(), names);
            let effect_prop_types = property_types.entry(spec.type_name.to_string()).or_default();
            for param in &spec.params {
                if let Some(ty) = effect_param_type(param) {
                    effect_prop_types.insert(param.name.to_string(), ty);
                }
            }
            effect_prop_types.insert("enabled".to_string(), typing::Type::Bool);
        }

        let property_sets = properties
            .iter()
            .map(|(ty, props)| (ty.clone(), props.iter().cloned().collect()))
            .collect();

        BuiltinSymbols {
            types,
            keywords,
            functions,
            properties,
            property_sets,
            property_types,
            effect_names,
        }
    });
    &BUILTINS
}

impl SymbolTable {
    /// `true` when `ty` names a built-in, user-defined, or extension type.
    pub fn has_type(&self, ty: &str) -> bool {
        self.extra_types.contains(ty)
            || (self.include_builtins && builtin_symbols().types.contains(ty))
    }

    /// Check whether `ty` is a built-in/extension primitive or a local/imported component.
    pub fn has_actor_or_component_type(&self, ty: &str) -> bool {
        self.has_type(ty)
            || self.components.contains_key(ty)
            || self.resolve_namespaced_component(ty).is_some()
    }

    /// Iterate all known type names (built-in + overlay).
    pub fn all_types(&self) -> impl Iterator<Item = &str> {
        let base = self
            .include_builtins
            .then(|| builtin_symbols().types.iter().map(String::as_str));
        let extra = self
            .extra_types
            .iter()
            .filter(move |ty| !(self.include_builtins && builtin_symbols().types.contains(*ty)))
            .map(String::as_str);
        base.into_iter().flatten().chain(extra)
    }

    /// Register an overlay type name (component, extension primitive, or extension effect).
    pub fn insert_type(&mut self, ty: impl Into<String>) {
        self.extra_types.insert(ty.into());
    }

    /// `true` when `kw` is a language keyword.
    pub fn has_keyword(&self, kw: &str) -> bool {
        self.include_builtins && builtin_symbols().keywords.contains(kw)
    }

    /// Iterate all language keywords.
    pub fn all_keywords(&self) -> impl Iterator<Item = &str> {
        self.include_builtins
            .then(|| builtin_symbols().keywords.iter().map(String::as_str))
            .into_iter()
            .flatten()
    }

    /// `true` when `name` is a built-in, extension, imported, or local function.
    pub fn has_function(&self, name: &str) -> bool {
        self.extra_functions.contains(name)
            || (self.include_builtins && builtin_symbols().functions.contains(name))
    }

    /// Iterate all visible function names (built-in + overlay).
    pub fn all_functions(&self) -> impl Iterator<Item = &str> {
        let base = self
            .include_builtins
            .then(|| builtin_symbols().functions.iter().map(String::as_str));
        let extra = self
            .extra_functions
            .iter()
            .filter(move |name| {
                !(self.include_builtins && builtin_symbols().functions.contains(*name))
            })
            .map(String::as_str);
        base.into_iter().flatten().chain(extra)
    }

    /// Overlay function names (user, imported, and extension functions — excludes static built-ins).
    pub fn user_functions(&self) -> &HashSet<String> {
        &self.extra_functions
    }

    /// `true` when at least one `fn` declaration was collected from this document's AST.
    pub fn has_local_functions(&self) -> bool {
        self.has_local_fn_decls
    }

    /// `true` when any visible function name starts with `prefix` (e.g. `"std::"` or `"demo::"`).
    pub fn has_function_with_prefix(&self, prefix: &str) -> bool {
        self.extra_functions.iter().any(|name| name.starts_with(prefix))
            || (self.include_builtins
                && builtin_symbols().functions.iter().any(|name| name.starts_with(prefix)))
    }

    /// Register an overlay function name (user, imported, or extension callable).
    pub fn insert_function(&mut self, name: impl Into<String>) {
        self.extra_functions.insert(name.into());
    }

    /// `true` when `ty` has a known property table (built-in or extension).
    pub fn has_properties_for(&self, ty: &str) -> bool {
        self.extra_properties.contains_key(ty)
            || (self.include_builtins && builtin_symbols().properties.contains_key(ty))
    }

    /// `true` when `prop` is a known property on `ty` (built-in or extension).
    pub fn has_property(&self, ty: &str, prop: &str) -> bool {
        if self.include_builtins
            && builtin_symbols().property_sets.get(ty).is_some_and(|set| set.contains(prop))
        {
            return true;
        }
        self.extra_properties
            .get(ty)
            .is_some_and(|props| props.iter().any(|existing| existing == prop))
    }

    /// Iterate known property names for `ty`, returning `None` if `ty` has no property table.
    pub fn properties_for(&self, ty: &str) -> Option<impl Iterator<Item = &str>> {
        let base = if self.include_builtins {
            builtin_symbols().properties.get(ty).map(Vec::as_slice)
        } else {
            None
        };
        let extra = self.extra_properties.get(ty).map(Vec::as_slice);
        if base.is_none() && extra.is_none() {
            return None;
        }
        let base_set = if self.include_builtins {
            builtin_symbols().property_sets.get(ty)
        } else {
            None
        };
        let base_iter = base.into_iter().flatten().map(String::as_str);
        let extra_iter = extra
            .into_iter()
            .flatten()
            .filter(move |name| base_set.is_none_or(|set| !set.contains(*name)))
            .map(String::as_str);
        Some(base_iter.chain(extra_iter))
    }

    /// Register an overlay property name for `ty` if not already present.
    pub fn insert_property(&mut self, ty: impl Into<String>, prop: impl Into<String>) {
        let ty = ty.into();
        let prop = prop.into();
        if self.include_builtins
            && builtin_symbols().property_sets.get(&ty).is_some_and(|set| set.contains(&prop))
        {
            return;
        }
        let props = self.extra_properties.entry(ty).or_default();
        if !props.iter().any(|existing| existing == &prop) {
            props.push(prop);
        }
    }

    /// Look up the expected type of `prop` on `ty` without allocating.
    pub fn property_type(&self, ty: &str, prop: &str) -> Option<&typing::Type> {
        if let Some(found) = self.extra_property_types.get(ty).and_then(|props| props.get(prop)) {
            return Some(found);
        }
        if self.include_builtins {
            return builtin_symbols().property_types.get(ty).and_then(|props| props.get(prop));
        }
        None
    }

    /// Register or override an overlay property type for `(ty, prop)`.
    pub fn insert_property_type(
        &mut self,
        ty: impl Into<String>,
        prop: impl Into<String>,
        value_ty: typing::Type,
    ) {
        self.extra_property_types
            .entry(ty.into())
            .or_default()
            .insert(prop.into(), value_ty);
    }

    /// Register an overlay property type only if not already defined in the overlay or built-ins.
    pub fn insert_property_type_if_absent(
        &mut self,
        ty: impl Into<String>,
        prop: impl Into<String>,
        value_ty: typing::Type,
    ) {
        let ty = ty.into();
        let prop = prop.into();
        if self.property_type(&ty, &prop).is_none() {
            self.extra_property_types.entry(ty).or_default().insert(prop, value_ty);
        }
    }

    /// `true` when `ty` names a built-in or manifest-declared effect.
    pub fn is_effect_type(&self, ty: &str) -> bool {
        self.extra_effect_names.contains(ty)
            || (self.include_builtins && builtin_symbols().effect_names.contains(ty))
    }

    /// Register a manifest-declared effect type name.
    pub fn insert_effect_name(&mut self, name: impl Into<String>) {
        self.extra_effect_names.insert(name.into());
    }

    /// Declared type of an inline child label, if collected.
    pub fn inline_child_type(&self, label: &str) -> Option<&str> {
        self.inline_child_types.get(label).map(String::as_str)
    }

    /// Get the capability flags for an actor type (built-in or extension).
    pub fn caps_of(&self, ty: &str) -> Option<animatix_core::caps::ActorCaps> {
        animatix_core::builtins::caps_for_type(ty)
    }

    /// True when `ty` is a container or effect compositing scope.
    pub fn is_container_type(&self, ty: &str) -> bool {
        self.caps_of(ty).is_some_and(|c| c.is_container || c.is_effect_scope())
    }

    /// Retrieve author-facing documentation for this type.
    pub fn doc_of(&self, ty: &str) -> Option<&str> {
        if let Some(alias) = animatix_core::builtins::actor_alias_lookup(ty)
            && !alias.doc.is_empty()
        {
            return Some(alias.doc);
        }
        animatix_core::builtins::catalog_lookup(ty).and_then(|info| {
            if info.doc.is_empty() {
                None
            } else {
                Some(info.doc)
            }
        })
    }
}

impl SymbolTable {
    /// Build a symbol table from one parsed AST in two passes.
    ///
    /// Pass 1 collects declarations (labels, components, scenes, aliases);
    /// pass 2 resolves the occurrences that can only be classified once every
    /// declaration exists (`Callout` targets, unused-label references). This is
    /// the entry point consumers should use; calling [`Self::build_from_ast`]
    /// and [`Self::collect_references`] by hand is the same work spelled out.
    pub fn build(stmts: &[Stmt]) -> Self {
        let mut table = Self::build_from_ast(stmts);
        table.collect_references(stmts);
        table
    }
}
