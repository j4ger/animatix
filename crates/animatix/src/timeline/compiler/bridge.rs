//! Shared `Value` / `TypeAnnotation` -> HIR conversion bridges used across
//! reactive modifiers (`modifiers`), `evolve` simulations, and `plot` VM compilers.

use std::sync::Arc;

use animatix_syntax::ast::TypeAnnotation;

use super::hir::{HirConst, HirTy, TypedList};
use crate::timeline::Value;

/// Convert a runtime [`Value`] slice into a homogeneous [`TypedList`].
///
/// Set `allow_strings` to `false` when targeting the pure-scalar/batch4 VM rail
/// (`plot`), which has no object registers.
pub(crate) fn list_to_typed_list_with_options(
    items: &[Value],
    allow_strings: bool,
) -> Option<TypedList> {
    let Some(first) = items.first() else {
        return Some(TypedList::Scalar(Arc::from([])));
    };
    match first {
        Value::Num(_) | Value::Duration(_) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::Num(n) | Value::Duration(n) => out.push(*n),
                    _ => return None,
                }
            }
            Some(TypedList::Scalar(Arc::from(out)))
        },
        Value::Vec2(_) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Value::Vec2(v) = item else {
                    return None;
                };
                out.push(*v);
            }
            Some(TypedList::Vec2(Arc::from(out)))
        },
        Value::Vec3(_) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Value::Vec3(v) = item else {
                    return None;
                };
                out.push(*v);
            }
            Some(TypedList::Vec3(Arc::from(out)))
        },
        Value::Color(_) | Value::Vec4(_) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let (Value::Color(c) | Value::Vec4(c)) = item else {
                    return None;
                };
                out.push(*c);
            }
            Some(TypedList::Vec4(Arc::from(out)))
        },
        Value::Str(_) if allow_strings => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Value::Str(s) = item else {
                    return None;
                };
                out.push(Arc::from(s.as_str()));
            }
            Some(TypedList::Str(Arc::from(out)))
        },
        _ => None,
    }
}

/// Convert a runtime [`Value`] slice into a [`TypedList`] supporting all Dual-Rail VM list types.
#[inline]
pub(crate) fn list_to_typed_list(items: &[Value]) -> Option<TypedList> {
    list_to_typed_list_with_options(items, true)
}

/// Infer the [`HirTy`] of a runtime [`Value`] for Dual-Rail VM slots.
pub(crate) fn value_to_hir_ty(val: &Value) -> Option<HirTy> {
    match val {
        Value::Num(_) | Value::Duration(_) => Some(HirTy::Scalar),
        Value::Bool(_) => Some(HirTy::Bool),
        Value::Vec2(_) => Some(HirTy::Vec2),
        Value::Vec3(_) => Some(HirTy::Vec3),
        Value::Color(_) | Value::Vec4(_) => Some(HirTy::Vec4),
        Value::Str(_) => Some(HirTy::Str),
        Value::List(items) => list_to_typed_list(items).map(|l| l.ty()),
        _ => None,
    }
}

/// Convert a runtime [`Value`] into a [`HirConst`] with caller-selected rail capabilities.
pub(crate) fn value_to_hir_const_with_options(
    val: &Value,
    allow_strings: bool,
    allow_unit: bool,
) -> Option<HirConst> {
    match val {
        Value::Unit if allow_unit => Some(HirConst::Unit),
        Value::Num(n) | Value::Duration(n) => Some(HirConst::Scalar(*n)),
        Value::Bool(b) => Some(HirConst::Bool(*b)),
        Value::Vec2(v) => Some(HirConst::Vec2(*v)),
        Value::Vec3(v) => Some(HirConst::Vec3(*v)),
        Value::Color(c) | Value::Vec4(c) => Some(HirConst::Vec4(*c)),
        Value::Str(s) if allow_strings => Some(HirConst::Str(Arc::from(s.as_str()))),
        Value::List(items) => {
            list_to_typed_list_with_options(items, allow_strings).map(HirConst::List)
        },
        _ => None,
    }
}

/// Convert an AST [`TypeAnnotation`] into a [`HirTy`].
pub(crate) fn type_annotation_to_hir_ty(
    ann: &TypeAnnotation,
    allow_strings_and_unit: bool,
) -> Option<HirTy> {
    match ann {
        TypeAnnotation::Num | TypeAnnotation::Duration => Some(HirTy::Scalar),
        TypeAnnotation::Bool => Some(HirTy::Bool),
        TypeAnnotation::Vec2 => Some(HirTy::Vec2),
        TypeAnnotation::Vec3 => Some(HirTy::Vec3),
        TypeAnnotation::Vec4 | TypeAnnotation::Color => Some(HirTy::Vec4),
        TypeAnnotation::Str if allow_strings_and_unit => Some(HirTy::Str),
        TypeAnnotation::Unit if allow_strings_and_unit => Some(HirTy::Unit),
        _ => None,
    }
}
