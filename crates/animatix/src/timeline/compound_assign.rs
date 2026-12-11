//! Shared read-modify-write evaluation for compound assignments (`+=`, `-=`, `*=`).
//!
//! Build-time variable tracks, actor property writes, and spatial view fields all
//! read a base value and apply the same operator, so the supported type matrix
//! lives here instead of being duplicated per assignment target.

use crate::ast::AssignOp;
use crate::timeline::env::Value;
use crate::timeline::property_engine::PropertyValue;
use crate::timeline::property_registry::ValueType;

/// Apply `op` to `base` and `rhs`.
///
/// Add/Sub accept numbers, 2D/3D vectors, and durations; Mul accepts a numeric
/// right-hand side. Anything else is a diagnostic-worthy error, never a silent
/// write.
pub(crate) fn apply_compound_assign(
    op: AssignOp,
    base: &Value,
    rhs: &Value,
) -> Result<Value, String> {
    use AssignOp::{AddAssign, MulAssign, Set, SubAssign};
    match (op, base, rhs) {
        (Set, _, value) => Ok(value.clone()),
        (AddAssign, Value::Num(a), Value::Num(b)) => Ok(Value::Num(a + b)),
        (SubAssign, Value::Num(a), Value::Num(b)) => Ok(Value::Num(a - b)),
        (MulAssign, Value::Num(a), Value::Num(b)) => Ok(Value::Num(a * b)),
        (AddAssign, Value::Vec2(a), Value::Vec2(b)) => Ok(Value::Vec2([a[0] + b[0], a[1] + b[1]])),
        (SubAssign, Value::Vec2(a), Value::Vec2(b)) => Ok(Value::Vec2([a[0] - b[0], a[1] - b[1]])),
        (MulAssign, Value::Vec2(a), Value::Num(b)) => Ok(Value::Vec2([a[0] * b, a[1] * b])),
        (AddAssign, Value::Vec3(a), Value::Vec3(b)) => {
            Ok(Value::Vec3([a[0] + b[0], a[1] + b[1], a[2] + b[2]]))
        },
        (SubAssign, Value::Vec3(a), Value::Vec3(b)) => {
            Ok(Value::Vec3([a[0] - b[0], a[1] - b[1], a[2] - b[2]]))
        },
        (MulAssign, Value::Vec3(a), Value::Num(b)) => {
            Ok(Value::Vec3([a[0] * b, a[1] * b, a[2] * b]))
        },
        (AddAssign, Value::Duration(a), Value::Duration(b)) => Ok(Value::Duration(a + b)),
        (SubAssign, Value::Duration(a), Value::Duration(b)) => Ok(Value::Duration(a - b)),
        (MulAssign, Value::Duration(a), Value::Num(b)) => Ok(Value::Duration(a * b)),
        _ => Err(format!(
            "Compound assignment `{op}` is not supported between {} and {}",
            value_type_name(base),
            value_type_name(rhs)
        )),
    }
}

fn value_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "Null",
        Value::Num(_) => "Num",
        Value::Str(_) => "Str",
        Value::Bool(_) => "Bool",
        Value::Vec2(_) => "Vec2",
        Value::Vec3(_) => "Vec3",
        Value::Vec4(_) => "Vec4",
        Value::Color(_) => "Color",
        Value::List(_) => "List",
        Value::Object(..) => "Object",
        Value::Duration(_) => "Duration",
        Value::Unit => "Unit",
        Value::Easing(_) => "Easing",
        Value::ActorRef(_) => "Actor",
        Value::TimelinePlan(_) => "TimelinePlan",
        Value::NativeFn(_) => "Fn",
        Value::RegisteredFn { .. } => "Fn",
        Value::FluentResources(_) => "FluentResources",
        Value::Closure(..) => "Fn",
        Value::UserFn { .. } => "Fn",
        Value::PropRef { .. } => "PropRef",
    }
}

/// Convert a registry property value into the expression VM's `Value`.
///
/// Compound assignment reads the current property through this bridge, applies
/// the operator in `Value` space, then converts the result back for the write
/// path. Unsupported rich types map to `Null`, which fails the operator matrix
/// and reports a diagnostic instead of writing.
pub(crate) fn property_value_to_value(value: &PropertyValue) -> Value {
    match value {
        PropertyValue::F32(v) => Value::Num(f64::from(*v)),
        PropertyValue::U32(v) => Value::Num(f64::from(*v)),
        PropertyValue::Bool(v) => Value::Bool(*v),
        PropertyValue::Vec2(v) => Value::Vec2([f64::from(v[0]), f64::from(v[1])]),
        PropertyValue::Vec3(v) => Value::Vec3([f64::from(v[0]), f64::from(v[1]), f64::from(v[2])]),
        PropertyValue::Vec4(v) => Value::Vec4(v.map(f64::from)),
        PropertyValue::Color(v) => Value::Color(v.map(f64::from)),
        PropertyValue::String(v) | PropertyValue::Enum(v) => Value::Str(v.clone()),
        PropertyValue::PointList(_)
        | PropertyValue::F32List(_)
        | PropertyValue::Gradient(_)
        | PropertyValue::CommandList(_)
        | PropertyValue::StringList(_)
        | PropertyValue::Transform(_)
        | PropertyValue::Variant { .. } => Value::Null,
    }
}

/// Convert a compound-assignment result back into the property's declared type.
///
/// Returns `None` when the result cannot be represented by `value_type`; callers
/// emit a diagnostic rather than writing a mistyped value.
pub(crate) fn value_to_property_value(
    value_type: ValueType,
    value: &Value,
) -> Option<PropertyValue> {
    match (value_type, value) {
        (ValueType::F32, Value::Num(v)) => Some(PropertyValue::F32(*v as f32)),
        (ValueType::U32, Value::Num(v)) if *v >= 0.0 && v.is_finite() => {
            Some(PropertyValue::U32(*v as u32))
        },
        (ValueType::Bool, Value::Bool(v)) => Some(PropertyValue::Bool(*v)),
        (ValueType::Vec2, Value::Vec2(v)) => Some(PropertyValue::Vec2([v[0] as f32, v[1] as f32])),
        (ValueType::Vec3, Value::Vec3(v)) => {
            Some(PropertyValue::Vec3([v[0] as f32, v[1] as f32, v[2] as f32]))
        },
        (ValueType::Vec4, Value::Vec4(v)) => Some(PropertyValue::Vec4(v.map(|n| n as f32))),
        (ValueType::Color, Value::Color(v)) => Some(PropertyValue::Color(v.map(|n| n as f32))),
        (ValueType::String, Value::Str(v)) => Some(PropertyValue::String(v.clone())),
        (ValueType::Enum(_), Value::Str(v)) => Some(PropertyValue::Enum(v.clone())),
        _ => None,
    }
}
