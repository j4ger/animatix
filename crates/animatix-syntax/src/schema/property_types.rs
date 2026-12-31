use crate::typing::{Type, transform_type};

use animatix_core::property::{AuthoredTypeHint, PropertyValueKind};

/// The type-system view of one built-in property, derived from the shared
/// descriptor table. `AuthoredTypeHint::Default` derives a type from
/// `PropertyValueKind`. Explicit hints cover properties whose source
/// type is more specific or broader than that storage kind.
pub(crate) fn property_type_for_descriptor(
    desc: &animatix_core::property::PropertyDescriptor,
) -> Type {
    match desc.authored_type {
        AuthoredTypeHint::Default => match desc.value_kind {
            PropertyValueKind::F32 | PropertyValueKind::U32 => Type::Num,
            PropertyValueKind::Bool => Type::Bool,
            PropertyValueKind::Vec2 => Type::Vec2,
            PropertyValueKind::Vec4 => Type::Vec4,
            PropertyValueKind::String => Type::Str,
            PropertyValueKind::PointList | PropertyValueKind::Generic => Type::Any,
        },
        AuthoredTypeHint::Str => Type::Str,
        AuthoredTypeHint::Color => Type::Color,
        AuthoredTypeHint::NumOrAuto => {
            Type::Union(vec![Type::Num, Type::Enum(vec!["auto".to_owned()])])
        },
        AuthoredTypeHint::NumOrFillBaseline => Type::Union(vec![
            Type::Num,
            Type::Enum(
                animatix_core::property::FILL_TO_MODES.iter().map(|s| (*s).to_owned()).collect(),
            ),
        ]),
        AuthoredTypeHint::FontWeight => Type::Union(vec![
            Type::Num,
            Type::Enum(
                animatix_core::property::FONT_WEIGHTS.iter().map(|s| (*s).to_owned()).collect(),
            ),
        ]),
        AuthoredTypeHint::NumOrNumList => {
            Type::Union(vec![Type::Num, Type::List(Box::new(Type::Num))])
        },
        AuthoredTypeHint::NumOrVec2OrVec4 => Type::Union(vec![Type::Num, Type::Vec2, Type::Vec4]),
        AuthoredTypeHint::Vec2OrVec3 => Type::Union(vec![Type::Vec2, Type::Vec3]),
        AuthoredTypeHint::Vec2OrAuto => Type::Union(vec![
            Type::Vec2,
            Type::Enum(
                animatix_core::property::COLOR_DOMAIN_MODES
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect(),
            ),
        ]),
        AuthoredTypeHint::ColorListOrAuto => Type::Union(vec![
            Type::List(Box::new(Type::Color)),
            Type::Enum(vec!["auto".to_owned()]),
        ]),
        AuthoredTypeHint::Palette => Type::Union(vec![
            Type::Enum(
                animatix_core::property::COLOR_PALETTES
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect(),
            ),
            Type::List(Box::new(Type::Any)),
        ]),
        AuthoredTypeHint::BoolOrStr => Type::Union(vec![Type::Bool, Type::Str]),
        AuthoredTypeHint::Vec2List => Type::List(Box::new(Type::Vec2)),
        AuthoredTypeHint::NumList => Type::List(Box::new(Type::Num)),
        AuthoredTypeHint::StrList => Type::List(Box::new(Type::Str)),
        AuthoredTypeHint::DurationOrNumList => {
            Type::List(Box::new(Type::Union(vec![Type::Duration, Type::Num])))
        },
        AuthoredTypeHint::Role => Type::Enum(
            animatix_core::roles::ROLES.iter().map(|&(_, name)| name.to_owned()).collect(),
        ),
        AuthoredTypeHint::Enum(variants) => {
            Type::Enum(variants.iter().map(|s| (*s).to_owned()).collect())
        },
        AuthoredTypeHint::Transform => transform_type(),
        AuthoredTypeHint::Vec3 => Type::Vec3,
        AuthoredTypeHint::Vec4 => Type::Vec4,
        AuthoredTypeHint::Actor => Type::Actor("Actor".to_string()),
        AuthoredTypeHint::ActorOrStr => {
            Type::Union(vec![Type::Actor("Actor".to_string()), Type::Str])
        },
        AuthoredTypeHint::ActorList => Type::List(Box::new(Type::Actor("Actor".to_string()))),
        AuthoredTypeHint::Duration => Type::Duration,
        AuthoredTypeHint::CameraView => Type::Union(vec![
            Type::Enum(
                animatix_core::property::CAMERA_VIEWS.iter().map(|s| (*s).to_owned()).collect(),
            ),
            Type::Vec2,
            Type::Vec3,
        ]),
        AuthoredTypeHint::Any => Type::Any,
    }
}

#[cfg(test)]
pub(crate) fn raw_property_types() -> Vec<(&'static str, Type)> {
    animatix_core::property::PROPERTY_DESCRIPTORS
        .iter()
        .map(|desc| (desc.name, property_type_for_descriptor(desc)))
        .collect()
}
