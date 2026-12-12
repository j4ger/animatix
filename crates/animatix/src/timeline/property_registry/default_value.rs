//! Static property default values.
//!
//! Keeping ordinary defaults as data avoids generating one closure body per
//! registry row; only genuinely capability-dependent defaults use
//! [`DefaultValue::Dynamic`].

use crate::timeline::ActorCaps;
use crate::timeline::property_engine::PropertyValue;

/// A property's static default value.
///
/// Keeping ordinary defaults as data avoids generating one closure body per
/// registry row. Only genuinely capability-dependent defaults use
/// [`DefaultValue::Dynamic`].
#[derive(Clone, Copy, Debug)]
pub enum DefaultValue {
    /// A single-precision scalar.
    F32(f32),
    /// An unsigned integer.
    U32(u32),
    /// A boolean flag.
    Bool(bool),
    /// A static string.
    Str(&'static str),
    /// A two-component vector.
    Vec2([f32; 2]),
    /// A three-component vector.
    Vec3([f32; 3]),
    /// A four-component vector.
    Vec4([f32; 4]),
    /// An RGBA color.
    Color([f32; 4]),
    /// An empty gradient.
    Gradient,
    /// An empty point list.
    PointList,
    /// An empty scalar list.
    F32List,
    /// An empty drawing-command string.
    CommandList,
    /// A two-dimensional affine transform.
    Transform([f32; 6]),
    /// A static enum value.
    Enum(&'static str),
    /// A default that depends on the receiving actor's capabilities.
    Dynamic(fn(&ActorCaps) -> PropertyValue),
}

impl DefaultValue {
    /// Materialize this default for one actor.
    pub fn resolve(self, caps: &ActorCaps) -> PropertyValue {
        match self {
            Self::F32(value) => PropertyValue::F32(value),
            Self::U32(value) => PropertyValue::U32(value),
            Self::Bool(value) => PropertyValue::Bool(value),
            Self::Str(value) => PropertyValue::String(value.to_string()),
            Self::Vec2(value) => PropertyValue::Vec2(value),
            Self::Vec3(value) => PropertyValue::Vec3(value),
            Self::Vec4(value) => PropertyValue::Vec4(value),
            Self::Color(value) => PropertyValue::Color(value),
            Self::Gradient => PropertyValue::Gradient(Default::default()),
            Self::PointList => PropertyValue::PointList(Vec::new()),
            Self::F32List => PropertyValue::F32List(Vec::new()),
            Self::CommandList => PropertyValue::CommandList(String::new()),
            Self::Transform(value) => PropertyValue::Transform(value),
            Self::Enum(value) => PropertyValue::Enum(value.to_string()),
            Self::Dynamic(default) => default(caps),
        }
    }
}
