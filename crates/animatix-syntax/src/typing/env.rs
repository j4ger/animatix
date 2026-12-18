use super::*;

impl TypeEnv {
    /// Create an empty type environment.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create an environment seeded with the language's built-in vocabulary.
    ///
    /// The built-ins are **not** copied into this environment: they live in the
    /// `STDLIB_*` tables below and are consulted by the lookups after the
    /// environment's own maps. Seeding would insert ~60 `String` keys, and a
    /// keystroke rebuild constructs one environment per annotation
    /// (`SymbolTable::typed_resolve_annotation`) and per inferred expression
    /// (`SymbolTable::infer_expr_type`), so that copy is a fixed cost on every
    /// analyzer update rather than a one-time one.
    pub fn with_stdlib() -> Self {
        Self::new()
    }

    /// Register a user-facing type alias, resolving it lazily so aliases may
    /// reference aliases declared later in the file.
    pub fn register_alias(&mut self, name: &str, annotation: &TypeAnnotation) {
        self.aliases.insert(name.to_string(), annotation.clone());
    }

    /// Resolve a type annotation, following named aliases.
    ///
    /// Unresolved aliases resolve to `Any` instead of failing so the gradual
    /// type checker keeps accepting otherwise valid files; callers that need a
    /// hard diagnostic should use [`Self::unresolved_alias`] on the annotation
    /// before treating the value as usable.
    pub fn resolve_annotation(&self, annotation: &TypeAnnotation) -> Type {
        self.resolve_annotation_inner(annotation, &mut HashSet::new())
            .unwrap_or(Type::Any)
    }

    /// Return the first unresolved alias path in this annotation, if any.
    pub fn unresolved_alias(&self, annotation: &TypeAnnotation) -> Option<String> {
        self.resolve_annotation_inner(annotation, &mut HashSet::new()).err()
    }

    pub(super) fn resolve_annotation_inner(
        &self,
        annotation: &TypeAnnotation,
        visiting: &mut HashSet<String>,
    ) -> Result<Type, String> {
        match annotation {
            TypeAnnotation::Alias(name) => self.resolve_alias_path(name, visiting),
            TypeAnnotation::List(inner) => {
                Ok(Type::List(Box::new(self.resolve_annotation_inner(inner, visiting)?)))
            },
            TypeAnnotation::Tuple(items) => Ok(Type::Tuple(
                items
                    .iter()
                    .map(|item| self.resolve_annotation_inner(item, visiting))
                    .collect::<Result<Vec<_>, _>>()?,
            )),
            TypeAnnotation::Function { params, ret } => Ok(Type::Function {
                params: params
                    .iter()
                    .map(|param| self.resolve_annotation_inner(param, visiting))
                    .collect::<Result<Vec<_>, _>>()?,
                ret: Box::new(self.resolve_annotation_inner(ret, visiting)?),
            }),
            TypeAnnotation::Union(types) => Ok(Type::Union(
                types
                    .iter()
                    .map(|ty| self.resolve_annotation_inner(ty, visiting))
                    .collect::<Result<Vec<_>, _>>()?,
            )),
            _ => Ok(Type::from_annotation(annotation)),
        }
    }

    pub(super) fn resolve_alias_path(
        &self,
        name: &str,
        visiting: &mut HashSet<String>,
    ) -> Result<Type, String> {
        if !visiting.insert(name.to_string()) {
            return Err(name.to_string());
        }
        let result = match self.aliases.get(name) {
            Some(annotation) => self.resolve_annotation_inner(annotation, visiting),
            None => Err(name.to_string()),
        };
        visiting.remove(name);
        result
    }

    /// Push a lexical scope.
    pub fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    /// Pop a lexical scope.
    pub fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    /// Bind a local variable, parameter, or loop variable.
    pub fn bind(&mut self, name: &str, ty: Type) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), ty);
        } else {
            self.builtins.insert(name.to_string(), ty);
        }
    }

    /// Register a function type for user functions and component methods.
    pub fn register_function(&mut self, name: &str, ty: Type) {
        self.functions.insert(name.to_string(), ty);
    }

    /// Record the inferred return type for a monomorphized function call.
    pub fn register_monomorphized_return(&mut self, name: &str, arg_types: Vec<Type>, ret: Type) {
        self.monomorphized_returns.insert((name.to_string(), arg_types), ret);
    }

    /// Look up the inferred return type for a monomorphized function call.
    pub fn lookup_monomorphized_return(&self, name: &str, arg_types: &[Type]) -> Option<Type> {
        self.monomorphized_returns.get(&(name.to_string(), arg_types.to_vec())).cloned()
    }

    /// Register an exported `evolve` `pub state` variable as a callable time signal.
    pub fn declare_state_signal(&mut self, name: &str, ty: Type) {
        self.state_signals.insert(name.to_string(), ty);
    }

    /// Look up the value type returned by calling an exported `pub state` variable.
    pub fn lookup_state_signal(&self, name: &str) -> Option<Type> {
        self.state_signals.get(name).cloned()
    }

    /// Declare an actor label with its primitive/component type name.
    pub fn declare_actor(&mut self, label: &str, ty: &str) {
        self.actors.insert(label.to_string(), Type::Actor(ty.to_string()));
    }

    /// Declare an array base label and its element type.
    ///
    /// Repeated declarations for the same array base widen into a deduplicated
    /// union when element types differ (e.g. mixed `Rect` and `Text` entries).
    pub fn declare_array(&mut self, label: &str, element_type: Type) {
        let next = match self.arrays.get(label) {
            Some(Type::List(existing)) => widen_element_type(existing, element_type),
            _ => element_type,
        };
        self.arrays.insert(label.to_string(), Type::List(Box::new(next)));
    }

    /// Register a component signature.
    pub fn register_component(&mut self, name: &str, signature: ComponentSignature) {
        self.components.insert(name.to_string(), signature);
    }

    /// Declare a component instance label.
    pub fn declare_component_instance(&mut self, label: &str, component_name: &str) {
        self.instances.insert(label.to_string(), component_name.to_string());
    }

    /// Look up a bare identifier: local scope, actor, component instance,
    /// array base, then builtin constant.
    pub fn lookup_ident(&self, name: &str) -> Option<Type> {
        for scope in self.scopes.iter().rev() {
            if let Some(ty) = scope.get(name) {
                return Some(ty.clone());
            }
        }
        if let Some(ty) = self.actors.get(name) {
            return Some(ty.clone());
        }
        if let Some(component) = self.instances.get(name) {
            return Some(Type::Component(component.clone()));
        }
        if let Some(ty) = self.arrays.get(name) {
            return Some(ty.clone());
        }
        if let Some(ty) = self.builtins.get(name) {
            return Some(ty.clone());
        }
        STDLIB_BUILTINS.get(name).cloned()
    }

    /// Register a concrete value in an aliased namespace.
    pub fn register_namespace_value(&mut self, alias: &str, name: &str, ty: Type) {
        let entry = self
            .namespaces
            .entry(alias.to_string())
            .or_insert_with(|| NamespaceType::Namespace(HashMap::new()));
        if let NamespaceType::Namespace(values) = entry {
            values.insert(name.to_string(), NamespaceType::Value(ty));
        }
    }

    /// Register a nested namespace value.
    pub fn register_namespace(&mut self, alias: &str, namespace: NamespaceType) {
        self.namespaces.insert(alias.to_string(), namespace);
    }

    /// Look up a namespaced path such as `deck.bar` or `accent.primary`.
    pub(crate) fn lookup_path(&self, parts: &[String]) -> Option<Type> {
        if let [namespace, category, token] = parts
            && namespace == "theme"
        {
            match category.as_str() {
                "color" if crate::builtins::THEME_COLOR_TOKENS.contains(&token.as_str()) => {
                    return Some(Type::Color);
                },
                "shape" if crate::builtins::THEME_SHAPE_TOKENS.contains(&token.as_str()) => {
                    return Some(Type::Num);
                },
                "motion" if crate::builtins::THEME_MOTION_TOKENS.contains(&token.as_str()) => {
                    return Some(Type::Num);
                },
                _ => {},
            }
        }
        if let [namespace, name] = parts
            && namespace == "theme"
            && animatix_core::roles::STYLE_TOKENS.contains(&name.as_str())
        {
            return Some(Type::Num);
        }
        if parts.len() >= 2 && COLOR_NAMESPACES.contains(&parts[0].as_str()) {
            return Some(Type::Color);
        }
        // The `scene` pseudo-object exposes layout facts to expressions.
        if parts.first().map(String::as_str) == Some("scene") {
            return match parts.get(1).map(String::as_str) {
                Some("center") | Some("dimensions") | Some("top") | Some("bottom")
                | Some("left") | Some("right") | Some("top_left") | Some("top_right")
                | Some("bottom_left") | Some("bottom_right") => {
                    if parts.len() > 2 && matches!(parts[2].as_str(), "x" | "y") {
                        Some(Type::Num)
                    } else {
                        Some(Type::Vec2)
                    }
                },
                Some("width") | Some("height") => Some(Type::Num),
                Some("background") | Some("background_color") => Some(Type::Color),
                Some("stats") => Some(Type::List(Box::new(Type::Num))),
                _ => None,
            };
        }
        let first = parts.first()?;
        if let Some(namespace) = self.namespaces.get(first) {
            let mut current = namespace;
            for part in &parts[1..parts.len() - 1] {
                match current {
                    NamespaceType::Namespace(values) => current = values.get(part)?,
                    NamespaceType::Value(_) => return None,
                }
            }
            if let Some(last) = parts.last() {
                match current {
                    NamespaceType::Namespace(values) => {
                        if let Some(NamespaceType::Value(ty)) = values.get(last) {
                            return Some(ty.clone());
                        }
                    },
                    NamespaceType::Value(ty) if parts.len() == 2 => {
                        return Some(ty.clone());
                    },
                    NamespaceType::Value(_) => {},
                }
            }
        }
        let base = self.lookup_ident(first)?;
        if parts.len() == 1 {
            return Some(base);
        }
        if let Some((property, receiver)) = parts.split_last()
            && matches!(property.as_str(), "from" | "to")
            && let Some(ty) = self.endpoint_types.get(&receiver.join("."), property)
        {
            return Some(ty);
        }
        if matches!(base, Type::Actor(_) | Type::Component(_))
            && let Some((ty, count)) = longest_actor_path(&self.declared_actor_paths, parts, 2)
        {
            return self.lookup_type_path(ty.clone(), &parts[count - 1], &parts[count..]);
        }
        self.lookup_type_path(base, first, &parts[1..])
    }

    pub(super) fn lookup_type_path(
        &self,
        receiver: Type,
        base_name: &str,
        parts: &[String],
    ) -> Option<Type> {
        let Some(first) = parts.first() else {
            return Some(receiver);
        };
        match receiver {
            Type::Actor(ref actor_ty)
                if actor_ty == "Space3D"
                    && first == "view"
                    && parts.len() == 2
                    && matches!(parts[1].as_str(), "azimuth_deg" | "pitch_deg" | "distance") =>
            {
                Some(Type::Num)
            },
            Type::Actor(_) | Type::FaceSet(_) => {
                let ty = self.lookup_property(&receiver, first)?;
                self.lookup_type_path(ty, first, &parts[1..])
            },
            Type::Union(variants) => {
                if variants.is_empty() {
                    return None;
                }
                let mut member_types = Vec::with_capacity(variants.len());
                for variant in variants {
                    let ty = self.lookup_type_path(variant, base_name, parts)?;
                    member_types.push(ty);
                }
                Some(common_type(&member_types))
            },
            Type::Component(component) => {
                let sig = self.components.get(&component)?;
                if let Some((ty, count)) = longest_actor_path(&sig.members, parts, 1) {
                    return self.lookup_type_path(ty.clone(), &parts[count - 1], &parts[count..]);
                }
                let ty = sig
                    .params
                    .get(first)
                    .cloned()
                    .or_else(|| self.arrays.get(&format!("{base_name}.{first}")).cloned())
                    .or_else(|| actor_point_member(first))?;
                self.lookup_type_path(ty, first, &parts[1..])
            },
            Type::List(_) | Type::Str if first == "length" && parts.len() == 1 => Some(Type::Num),
            Type::Str if first == "char_count" && parts.len() == 1 => Some(Type::Num),
            Type::Vec2 | Type::Vec3 if parts.len() == 1 => self.lookup_property(&receiver, first),
            _ => None,
        }
    }

    /// Resolve an actor/component property by name.
    pub(crate) fn lookup_property(&self, receiver: &Type, name: &str) -> Option<Type> {
        match receiver {
            Type::Actor(actor_ty) => {
                let role = animatix_core::spatial::role_for_type(actor_ty);
                if name == "faces" && !role.face_slots().is_empty() {
                    return Some(Type::FaceSet(role));
                }
                if actor_ty == "Anchor" {
                    return animatix_core::builtins::members::ANCHOR_POINT_MEMBERS
                        .contains(&name)
                        .then_some(Type::Vec2);
                }
                property_type(actor_ty, name).or_else(|| actor_point_member(name))
            },
            Type::Component(component) => {
                let sig = self.components.get(component)?;
                sig.members
                    .get(name)
                    .or_else(|| sig.params.get(name))
                    .cloned()
                    .or_else(|| actor_point_member(name))
            },
            Type::FaceSet(role) if role.face_slots().contains(&name) => {
                Some(Type::Actor("Plane".into()))
            },
            Type::Union(variants) => {
                if variants.is_empty() {
                    return None;
                }
                let mut member_types = Vec::with_capacity(variants.len());
                for variant in variants {
                    let ty = self.lookup_property(variant, name)?;
                    member_types.push(ty);
                }
                Some(common_type(&member_types))
            },
            Type::List(_) | Type::Str if name == "length" => Some(Type::Num),
            Type::Str if name == "char_count" => Some(Type::Num),
            Type::Vec2 | Type::Vec3 if matches!(name, "x" | "y") => Some(Type::Num),
            Type::Vec3 if name == "z" => Some(Type::Num),
            _ => None,
        }
    }

    /// Look up a function return type.
    pub fn function_type(&self, name: &str) -> Option<Type> {
        if let Some(ty) = self.functions.get(name) {
            return Some(ty.clone());
        }
        let canonical = name.strip_prefix("std::").unwrap_or(name);
        super::STDLIB_FUNCTIONS.get(canonical).cloned()
    }

    /// Look up only a callable's result type without materializing its full
    /// parameter signature. Call-expression inference uses this for the common
    /// direct-call path; value-position identifiers still use `function_type`.
    pub fn function_return_type(&self, name: &str) -> Option<Type> {
        if let Some(Type::Function { ret, .. }) = self.functions.get(name) {
            return Some(ret.as_ref().clone());
        }
        let canonical = name.strip_prefix("std::").unwrap_or(name);
        match super::STDLIB_FUNCTIONS.get(canonical) {
            Some(Type::Function { ret, .. }) => Some(ret.as_ref().clone()),
            _ => None,
        }
    }

    /// Look up a construct type.
    pub fn construct_type(&self, name: &str) -> Option<Type> {
        if let Some(ty) = self.construct_types.get(name) {
            return Some(ty.clone());
        }
        STDLIB_CONSTRUCTS.get(name).cloned()
    }
}

fn longest_actor_path<'a>(
    members: &'a HashMap<String, Type>,
    parts: &[String],
    min_parts: usize,
) -> Option<(&'a Type, usize)> {
    let mut path = parts.first()?.clone();
    let mut member = (min_parts == 1).then(|| members.get(&path)).flatten().map(|ty| (ty, 1));
    for (idx, part) in parts.iter().enumerate().skip(1) {
        path.push('.');
        path.push_str(part);
        if idx + 1 >= min_parts
            && let Some(ty) = members.get(&path)
        {
            member = Some((ty, idx + 1));
        }
    }
    member
}

/// Accepted source forms for `transform`: 2/4/6-element tuples.
pub(crate) fn transform_type() -> Type {
    Type::Union(vec![
        Type::Vec2,
        Type::Vec4,
        Type::Tuple(vec![
            Type::Num,
            Type::Num,
            Type::Num,
            Type::Num,
            Type::Num,
            Type::Num,
        ]),
    ])
}

fn actor_point_member(name: &str) -> Option<Type> {
    use animatix_core::builtins::members::{ACTOR_GEOMETRY_MEMBERS, BOX_POINT_MEMBERS};
    (BOX_POINT_MEMBERS.contains(&name) || ACTOR_GEOMETRY_MEMBERS.contains(&name))
        .then_some(Type::Vec2)
}

fn push_unique_variant(variants: &mut Vec<Type>, ty: Type) {
    match ty {
        Type::Union(inner) => {
            for item in inner {
                push_unique_variant(variants, item);
            }
        },
        other => {
            if !variants.contains(&other) {
                variants.push(other);
            }
        },
    }
}

fn widen_element_type(existing: &Type, incoming: Type) -> Type {
    let mut variants = Vec::new();
    push_unique_variant(&mut variants, existing.clone());
    push_unique_variant(&mut variants, incoming);
    if variants.len() == 1 {
        variants.into_iter().next().unwrap_or(Type::Any)
    } else {
        Type::Union(variants)
    }
}
