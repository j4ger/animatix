use super::*;
use animatix_core::actor_query::{ModelPropertyType, model_property_type};
use animatix_core::spatial::Domain;

/// A contextual override for properties whose model-space contract differs
/// from the same actor's planar contract.
pub fn spatial_property_type(domain: Domain, actor: &str, property: &str) -> Option<Type> {
    if domain != Domain::Model {
        return None;
    }
    Some(match model_property_type(actor, property)? {
        ModelPropertyType::Vec3 => Type::Vec3,
        ModelPropertyType::CurveFunction => function_type(1, Type::Vec3),
        ModelPropertyType::SurfaceFunction => {
            function_type(2, Type::Union(vec![Type::Num, Type::Vec3]))
        },
    })
}

fn function_type(arity: usize, result: Type) -> Type {
    Type::Function {
        params: vec![Type::Num; arity],
        ret: Box::new(result),
    }
}

/// Resolve a property type for a primitive actor type.
///
/// This is a pure lookup in [`known_property_types`], the derived per-actor-type
/// table built from the descriptor rows in `animatix-core` (via
/// `schema::property_specs`). Resolving per actor type is the point: a property
/// that exists on some other actor is not a property of this one, so
/// `rect.code` or `rect.standoff` must not type-check. It also keeps the type
/// the table declares, such as `Color` for `color` and `stroke`.
pub fn property_type(actor_type: &str, property: &str) -> Option<Type> {
    let table = known_property_types_nested();
    if let Some(ty) = table.get(actor_type).and_then(|props| props.get(property)) {
        return Some(ty.clone());
    }
    let canonical_ty = animatix_core::builtins::canonical_actor_type(actor_type);
    let canonical_prop = animatix_core::builtins::canonical_property_alias(actor_type, property);
    if canonical_ty == actor_type && canonical_prop == property {
        return None;
    }
    table.get(canonical_ty).and_then(|props| props.get(canonical_prop)).cloned()
}

fn known_property_types_nested() -> &'static HashMap<String, HashMap<String, Type>> {
    static NESTED: std::sync::OnceLock<HashMap<String, HashMap<String, Type>>> =
        std::sync::OnceLock::new();
    NESTED.get_or_init(|| {
        let mut nested: HashMap<String, HashMap<String, Type>> = HashMap::new();
        for ((actor_ty, prop_name), ty) in known_property_types() {
            nested
                .entry(actor_ty.clone())
                .or_default()
                .insert(prop_name.clone(), ty.clone());
        }
        nested
    })
}

/// Known property types per `(actor_type, property)` pair.
///
/// This is the shared source for the syntax typechecker, analyzer-level
/// property diagnostics, property completions, and [`property_type`] itself:
/// there is one property table, derived from the descriptor rows.
pub fn known_property_types() -> &'static HashMap<(String, String), Type> {
    static CACHE: std::sync::OnceLock<HashMap<(String, String), Type>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let mut map = HashMap::new();
        for spec in property_specs() {
            for actor_type in spec.actor_types {
                let role = animatix_core::spatial::role_for_type(actor_type);
                let ty = if role == animatix_core::spatial::SpatialRole::Box && spec.name == "size"
                {
                    Type::Vec3
                } else if role == animatix_core::spatial::SpatialRole::Tube && spec.name == "points"
                {
                    Type::List(Box::new(Type::Vec3))
                } else if spec.name == "source"
                    && animatix_core::builtins::caps_for_type(actor_type)
                        .is_some_and(|c| c.is_actor_source_owner())
                {
                    Type::Actor("Actor".into())
                } else if spec.name == "role" {
                    Type::Enum(
                        animatix_core::roles::ROLES
                            .iter()
                            .filter(|(role, _)| role.applies_to(actor_type))
                            .map(|&(_, name)| name.to_owned())
                            .collect(),
                    )
                } else {
                    spec.ty.clone()
                };
                map.insert((actor_type.to_string(), spec.name.to_string()), ty);
            }
        }
        // Property aliases derived from `animatix-core` SSOT.
        for &(actor_ty, alias_prop, canonical_prop) in animatix_core::builtins::PROPERTY_ALIASES {
            if let Some(ty) = map.get(&(actor_ty.to_string(), canonical_prop.to_string())).cloned()
            {
                map.insert((actor_ty.to_string(), alias_prop.to_string()), ty);
            }
        }
        // Built-in actor type aliases (e.g. `Circle` -> `Ellipse`) inherit all properties.
        for alias in animatix_core::builtins::ACTOR_ALIASES {
            let inherited: Vec<(String, Type)> = map
                .iter()
                .filter(|((ty, _), _)| ty == alias.target_type)
                .map(|((_, prop), prop_ty)| (prop.clone(), prop_ty.clone()))
                .collect();
            for (prop, prop_ty) in inherited {
                map.insert((alias.alias_name.to_string(), prop), prop_ty);
            }
        }
        // Built-in effect stage parameters (including `Pattern.kind` bare enums + `enabled`).
        for effect in crate::schema::effect_specs() {
            for param in &effect.params {
                if let Some(ty) = crate::symbol_table::effect_param_type(param) {
                    map.entry((effect.type_name.to_string(), param.name.to_string())).or_insert(ty);
                }
            }
            map.entry((effect.type_name.to_string(), "enabled".to_string()))
                .or_insert(Type::Bool);
        }
        map
    })
}

/// Known property names per actor type, derived from [`known_property_types`].
///
/// Keeping this derived avoids the analyzer maintaining a second hand-written
/// property registry that can drift from the type checker.
pub fn known_properties() -> &'static HashMap<String, Vec<String>> {
    static CACHE: std::sync::OnceLock<HashMap<String, Vec<String>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let mut map = HashMap::<String, Vec<String>>::new();
        for spec in property_specs() {
            for actor_type in spec.actor_types {
                let properties = map.entry(actor_type.to_string()).or_default();
                if !properties.iter().any(|existing| existing == spec.name) {
                    properties.push(spec.name.to_string());
                }
            }
        }
        for &(actor_ty, alias_prop, _) in animatix_core::builtins::PROPERTY_ALIASES {
            let properties = map.entry(actor_ty.to_string()).or_default();
            if !properties.iter().any(|existing| existing == alias_prop) {
                properties.push(alias_prop.to_string());
            }
        }
        for alias in animatix_core::builtins::ACTOR_ALIASES {
            if let Some(target_props) = map.get(alias.target_type).cloned() {
                map.insert(alias.alias_name.to_string(), target_props);
            }
        }
        map
    })
}
