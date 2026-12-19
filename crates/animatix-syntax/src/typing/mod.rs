//! Symbol-aware type inference for Animatix expressions.
//!
//! This module provides the internal type model shared by the syntax
//! typechecker and the analyzer. It deliberately keeps user-facing
//! [`TypeAnnotation`](crate::ast::TypeAnnotation) separate from the richer
//! internal `Type` used during inference.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use crate::ast::{BinaryOp, Expr, TypeAnnotation};
pub use crate::builtins::{COLOR_NAMES as NAMED_COLOR_NAMES, named_color_rgba};
use crate::schema::property_specs;

/// A namespaced value, either a concrete type or a nested namespace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NamespaceType {
    /// A concrete exported value type.
    Value(Type),
    /// A nested namespace with named members.
    Namespace(HashMap<String, NamespaceType>),
}

/// Internal inferred type for expressions.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    /// Accepts any value.
    Any,
    /// Internal error-recovery sentinel; silent in downstream compatibility checks.
    Error,
    /// Number.
    Num,
    /// Duration normalized to seconds.
    Duration,
    /// Reusable timeline plan value.
    Timeline,
    /// No-value result.
    Unit,
    /// String.
    Str,
    /// Boolean.
    Bool,
    /// 2D vector.
    Vec2,
    /// 3D vector.
    Vec3,
    /// 4D vector.
    Vec4,
    /// RGBA color.
    Color,
    /// Easing curve.
    Easing,
    /// Actor label.
    Actor(String),
    /// Named faces of a built-in solid.
    FaceSet(animatix_core::spatial::SpatialRole),
    /// Component instance.
    Component(String),
    /// Scene reference.
    Scene,
    /// Homogeneous list.
    List(Box<Type>),
    /// Heterogeneous tuple.
    Tuple(Vec<Type>),
    /// Union of accepted types.
    Union(Vec<Type>),
    /// Named enum choices used by manifest/native extension properties.
    Enum(Vec<String>),
    /// Function value.
    Function {
        /// Function parameter types.
        params: Vec<Type>,
        /// Function return type.
        ret: Box<Type>,
    },
}

/// Component parameter and statically declared actor-member signature.
#[derive(Clone, Debug, Default)]
pub struct ComponentSignature {
    /// Parameter name -> inferred parameter type.
    pub params: HashMap<String, Type>,
    /// Stable authored member path -> actor, component, or actor-array type.
    pub members: HashMap<String, Type>,
}

/// A symbol-aware type environment.
///
/// The environment is intentionally owned and cloneable so the analyzer can
/// snapshot it for hover/completion queries.
#[derive(Clone, Debug, Default)]
pub struct TypeEnv {
    scopes: Vec<HashMap<String, Type>>,
    actors: HashMap<String, Type>,
    pub(crate) endpoint_types: EndpointTypes,
    pub(crate) declared_actor_paths: HashMap<String, Type>,
    components: HashMap<String, ComponentSignature>,
    instances: HashMap<String, String>,
    arrays: HashMap<String, Type>,
    aliases: HashMap<String, TypeAnnotation>,
    namespaces: HashMap<String, NamespaceType>,
    builtins: HashMap<String, Type>,
    functions: HashMap<String, Type>,
    state_signals: HashMap<String, Type>,
    construct_types: HashMap<String, Type>,
    monomorphized_returns: HashMap<(String, Vec<Type>), Type>,
}

/// The language's built-in bare identifiers, keyed by borrowed names.
///
/// Consulted by [`TypeEnv::lookup_ident`] *after* the environment's own
/// `builtins` map, so a user binding still shadows a built-in. Built once per
/// process; see [`TypeEnv::with_stdlib`] for why this is not copied into every
/// environment.
static STDLIB_BUILTINS: LazyLock<HashMap<&'static str, Type>> = LazyLock::new(|| {
    let mut table: HashMap<&'static str, Type> =
        NAMED_COLOR_NAMES.iter().map(|name| (*name, Type::Color)).collect();
    // Mathematical constants derived from the authoritative core table.
    table.extend(
        animatix_core::builtins::constants::MathConst::ALL_NAMES
            .iter()
            .map(|name| (*name, Type::Num)),
    );
    // Frame time and canvas shortcuts.
    table.extend([
        ("t", Type::Num),
        ("scene_width", Type::Num),
        ("scene_height", Type::Num),
        ("w", Type::Num),
        ("h", Type::Num),
        ("center", Type::Vec2),
    ]);
    table
});

/// The language's built-in construct types.
static STDLIB_CONSTRUCTS: LazyLock<HashMap<&'static str, Type>> = LazyLock::new(|| {
    HashMap::from([
        ("Color", Type::Color),
        ("Point", Type::Tuple(vec![Type::Num, Type::Num])),
    ])
});

/// Function types derived once from the standard callable catalog.
///
/// Expression inference frequently sees the same callable on every analyzer
/// rebuild. Re-converting each catalog parameter there allocated nested type
/// vectors per occurrence even though catalog signatures are immutable.
static STDLIB_FUNCTIONS: LazyLock<HashMap<String, Type>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    for callable in animatix_core::builtins::callable::callables() {
        let ty = Type::Function {
            params: callable
                .params
                .iter()
                .map(|param| Type::from_callable_type(&param.ty))
                .collect(),
            ret: Box::new(Type::from_callable_type(&callable.return_type)),
        };
        if callable.namespace == "std" {
            map.insert(callable.name.clone(), ty.clone());
        }
        map.insert(callable.qualified_name(), ty);
    }
    map
});

mod env;
mod infer;
mod namespace_type;
mod spatial;
mod tables;
pub(crate) use spatial::EndpointTypes;
#[cfg(test)]
mod tests;
mod type_impl;

pub(crate) use env::transform_type;
pub use infer::*;
pub use tables::*;
