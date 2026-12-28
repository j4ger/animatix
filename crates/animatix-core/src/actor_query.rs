//! Authoring rules shared by runtime entities and source-only tools.

use crate::builtins::{CATALOG, callable::TimelineBuiltin};
use crate::caps::{ActorCaps, ChildProcessingKind};
use crate::property::{PROPERTY_DESCRIPTORS, PropertyDescriptor, PropertyFlags};
use crate::spatial::{Domain, SpatialRole, role_for_type};

/// Whether the available facts are sufficient to allow or reject an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Allowed,
    Denied(Restriction),
    Unknown,
}

impl Support {
    pub const fn is_denied(self) -> bool {
        matches!(self, Self::Denied(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restriction {
    Spatial(&'static str),
    MissingSlot,
    OccupiedSlot,
    MissingMember,
    AccessMode,
    ActorRequired(&'static str),
}

impl Restriction {
    pub const fn message(self) -> &'static str {
        match self {
            Self::Spatial(message) => message,
            Self::MissingSlot => "This actor does not provide that child slot",
            Self::OccupiedSlot => "That child slot is already filled",
            Self::MissingMember => "This member is unavailable on this actor",
            Self::AccessMode => "This property does not support this access mode",
            Self::ActorRequired(name) => name,
        }
    }
}

/// Where a prospective child is authored. A root slot can use an unknown domain
/// while editing a reusable component.
#[derive(Clone, Copy, Debug)]
pub struct Slot {
    pub owner: Option<SpatialRole>,
    pub child_processing: Option<ChildProcessingKind>,
    pub domain: Option<Domain>,
    pub name: Option<SlotName>,
    pub occupied: bool,
    pub effects: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotName {
    Default,
    Face(&'static str),
    Clip,
}

impl Slot {
    pub const fn root(domain: Option<Domain>) -> Self {
        Self {
            owner: None,
            child_processing: None,
            domain,
            name: Some(SlotName::Default),
            occupied: false,
            effects: Some(false),
        }
    }

    /// Domain supplied to content of this slot. An unknown owner or domain can
    /// yield None during editing. Invalid slots are reported by `accepts`.
    pub fn content_domain(self) -> Option<Domain> {
        if !self.exists() {
            return None;
        }
        match (self.owner, self.name) {
            (Some(_), Some(SlotName::Face(_))) => Some(Domain::Surface),
            (_, Some(SlotName::Clip)) => self.domain,
            (_, Some(SlotName::Default)) => {
                self.owner.and_then(SpatialRole::child_domain).or(self.domain)
            },
            _ => None,
        }
    }

    pub fn accepts(self, actor_type: &str) -> Support {
        if self.occupied {
            return Support::Denied(Restriction::OccupiedSlot);
        }
        if !self.exists() {
            return Support::Denied(Restriction::MissingSlot);
        }
        if let Some(primitive) = crate::builtins::catalog_lookup(actor_type) {
            return self.content_domain().map_or(Support::Unknown, |domain| {
                domain
                    .placement_error_for(primitive.spatial)
                    .map_or(Support::Allowed, |message| {
                        Support::Denied(Restriction::Spatial(message))
                    })
            });
        }
        if crate::builtins::is_effect(actor_type) {
            return self.accepts_effect();
        }
        Support::Unknown
    }

    /// Check whether this slot hosts an effect stage.
    pub fn accepts_effect(self) -> Support {
        match (self.name, self.effects) {
            (Some(SlotName::Default), Some(true)) => Support::Allowed,
            (Some(SlotName::Default), None) => Support::Unknown,
            _ => {
                Support::Denied(Restriction::ActorRequired("Effect stages require a Filter scope"))
            },
        }
    }

    pub fn exists(self) -> bool {
        match (self.owner, self.name) {
            (_, None) => false,
            (_, Some(SlotName::Clip)) => self.child_processing == Some(ChildProcessingKind::Mask),
            (Some(role), Some(SlotName::Face(face))) => role.face_slots().contains(&face),
            (None, Some(SlotName::Face(_))) => false,
            (Some(role), Some(SlotName::Default)) => {
                !role.no_children()
                    && role.face_slots().is_empty()
                    && !(self.domain == Some(Domain::Model) && role.leaf_in_model())
            },
            (None, Some(SlotName::Default)) => true,
        }
    }

    pub fn insertable_types(self) -> impl Iterator<Item = &'static str> {
        CATALOG.iter().filter_map(move |primitive| {
            let ty = primitive.static_type_name()?;
            (self.accepts(ty) == Support::Allowed).then_some(ty)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
    Declare,
    BuildRead,
    FrameRead,
    KeyframeWrite,
    FrameWrite,
}

#[derive(Clone, Copy, Debug)]
pub enum Operation<'a> {
    Property(&'a str, Access),
    Action(TimelineBuiltin),
}

#[derive(Clone, Copy, Debug)]
pub struct Actor<'a> {
    pub ty: &'a str,
    pub domain: Option<Domain>,
    pub caps: Option<ActorCaps>,
}

impl<'a> Actor<'a> {
    pub fn builtin(ty: &'a str, domain: Option<Domain>) -> Self {
        let canonical = crate::builtins::canonical_actor_type(ty);
        Self {
            ty: canonical,
            domain,
            caps: crate::builtins::caps_for_type(canonical),
        }
    }

    fn allows_model_group_scale(self, property_name: &str) -> bool {
        if property_name != "scale" {
            return false;
        }
        match crate::spatial::role_for_type(self.ty) {
            crate::spatial::SpatialRole::Group3D => true,
            crate::spatial::SpatialRole::Group => self.domain == Some(Domain::Model),
            _ => false,
        }
    }

    pub fn supports(self, operation: Operation<'_>) -> Support {
        match operation {
            Operation::Property(name, access) => {
                let canonical = crate::builtins::canonical_property_alias(self.ty, name);
                let group_scale = self.allows_model_group_scale(canonical);
                if !group_scale
                    && let Some(message) =
                        self.domain.and_then(|domain| domain.property_error(canonical))
                {
                    return Support::Denied(Restriction::Spatial(message));
                }
                let Some(property) = crate::property::descriptor(canonical) else {
                    return Support::Unknown;
                };
                self.property_support(property, access)
            },
            Operation::Action(action) => self.action_support(action),
        }
    }

    pub fn actions(self) -> impl Iterator<Item = TimelineBuiltin> + 'a {
        TimelineBuiltin::ALL
            .into_iter()
            .filter(move |action| self.supports(Operation::Action(*action)) == Support::Allowed)
    }

    pub fn properties(self, access: Access) -> impl Iterator<Item = &'static PropertyDescriptor> {
        PROPERTY_DESCRIPTORS.iter().filter(move |property| {
            let group_scale = self.allows_model_group_scale(property.name);
            (group_scale
                || self.domain.is_none_or(|domain| domain.property_error(property.name).is_none()))
                && self.property_support(property, access) == Support::Allowed
        })
    }

    fn property_support(self, property: &PropertyDescriptor, access: Access) -> Support {
        let Some(caps) = self.caps else {
            return Support::Unknown;
        };
        if !property.applies_to(&caps, self.ty) {
            return Support::Denied(Restriction::MissingMember);
        }
        if matches!(
            crate::spatial::role_for_type(self.ty),
            crate::spatial::SpatialRole::Group | crate::spatial::SpatialRole::Group3D
        ) && matches!(
            property.name,
            "section_normal" | "section_offset" | "section_cap_color" | "section_hatch"
        ) {
            match self.domain {
                Some(Domain::Model) => {},
                Some(_) => {
                    return Support::Denied(Restriction::Spatial(
                        "A section requires Space3D or a model-space Group",
                    ));
                },
                None => return Support::Unknown,
            }
        }
        if self.domain.is_none()
            && !(crate::spatial::role_for_type(self.ty) == crate::spatial::SpatialRole::Group3D
                && property.name == "scale")
            && [Domain::Canvas, Domain::Model]
                .iter()
                .any(|domain| domain.property_error(property.name).is_some())
        {
            return Support::Unknown;
        }
        let supported = match access {
            Access::Declare => true,
            Access::KeyframeWrite
                if (caps.spatial == SpatialRole::Mesh || caps.snapshot_host)
                    && property.name == "source" =>
            {
                false
            },
            Access::KeyframeWrite => {
                property.flags.contains(PropertyFlags::ASSIGNABLE)
                    || (caps.spatial == SpatialRole::Cylinder && property.name == "height")
                    || (matches!(
                        caps.spatial,
                        SpatialRole::HeightField | SpatialRole::Curve | SpatialRole::Tube
                    ) && property.name == "func")
            },
            Access::FrameWrite => frame_override(self.ty, caps, self.domain, property),
            Access::BuildRead | Access::FrameRead => {
                property.flags.contains(PropertyFlags::INJECTABLE) && property.name != "anchor"
            },
        };
        if supported {
            Support::Allowed
        } else {
            Support::Denied(Restriction::AccessMode)
        }
    }

    fn action_support(self, action: TimelineBuiltin) -> Support {
        use TimelineBuiltin::*;
        if role_for_type(self.ty) == SpatialRole::Anchor
            && !matches!(action, Move | Shift | Persist | Remove)
        {
            return Support::Denied(Restriction::Spatial(
                "Anchor is a point and does not support this action.",
            ));
        }
        match action {
            Move | Shift | Rotate | Scale | Shake | Pulse | Bounce | SettleIn | PopIn | GrowIn
            | ShrinkOut => match self.domain {
                Some(Domain::Model) => Support::Denied(Restriction::Spatial(
                    "2D motion and transform effects cannot change model-space pose; use xyz or rotate_deg.",
                )),
                Some(_) => Support::Allowed,
                None => Support::Unknown,
            },
            Capture if self.caps.is_some_and(|c| c.snapshot_host) => Support::Allowed,
            Capture if self.caps.is_some() => {
                Support::Denied(Restriction::ActorRequired("capture requires a Snapshot"))
            },
            Burst | EmitPulse => {
                if self.caps.is_some_and(|c| c.is_particle_emitter()) {
                    Support::Allowed
                } else if self.caps.is_some() {
                    Support::Denied(Restriction::ActorRequired(
                        "This operation requires an Emitter",
                    ))
                } else {
                    Support::Unknown
                }
            },
            FadeIn | FadeOut | Persist | Remove => {
                if self.caps.is_some() {
                    Support::Allowed
                } else {
                    Support::Unknown
                }
            },
            // Other actions can depend on render content, layout or multiple
            // targets. Their execution-time checks supply those facts.
            _ => Support::Unknown,
        }
    }
}

/// Whether a concrete property has a frame consumer for overrides.
pub fn frame_override(
    ty: &str,
    caps: ActorCaps,
    domain: Option<Domain>,
    property: &PropertyDescriptor,
) -> bool {
    let model = domain == Some(Domain::Model);
    match (role_for_type(ty), property.name) {
        (SpatialRole::Curve | SpatialRole::Tube | SpatialRole::HeightField, "func") if model => {
            true
        },
        (SpatialRole::Curve, "kind" | "domain" | "t_domain" | "tolerance" | "max_depth")
            if model =>
        {
            false
        },
        (SpatialRole::Tube, "domain" | "t_domain") if model => false,
        (SpatialRole::HeightField, "x_domain" | "y_domain" | "resolution") if model => false,
        (SpatialRole::Line | SpatialRole::Arrow, "from" | "to") if model => true,
        (SpatialRole::Cylinder, "height") if model => true,
        _ => {
            property.flags.contains(PropertyFlags::ANIMATED)
                && !property.flags.contains(PropertyFlags::NO_FRAME_OVERRIDE)
                && !(caps.child_processing == ChildProcessingKind::Backdrop
                    && property.name == "corner_radius")
                && !(caps.legend_host && matches!(property.name, "font_size" | "text_max_width"))
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelPropertyType {
    Vec3,
    CurveFunction,
    SurfaceFunction,
}

pub fn model_property_type(actor_type: &str, property: &str) -> Option<ModelPropertyType> {
    match (role_for_type(actor_type), property) {
        (SpatialRole::Line | SpatialRole::Arrow, "from" | "to") => Some(ModelPropertyType::Vec3),
        (SpatialRole::Curve, "func") => Some(ModelPropertyType::CurveFunction),
        (SpatialRole::Tube, "func") => Some(ModelPropertyType::CurveFunction),
        (SpatialRole::HeightField, "func") => Some(ModelPropertyType::SurfaceFunction),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_depends_on_the_authored_slot() {
        let canvas = Slot::root(Some(Domain::Canvas));
        let model = Slot {
            owner: Some(SpatialRole::Space),
            ..canvas
        };
        let cap = Slot {
            owner: Some(SpatialRole::Cylinder),
            child_processing: None,
            domain: Some(Domain::Model),
            name: Some(SlotName::Face("top")),
            occupied: false,
            effects: Some(false),
        };
        assert!(canvas.insertable_types().any(|name| name == "Text"));
        assert!(canvas.accepts("Cylinder").is_denied());
        assert!(model.insertable_types().any(|name| name == "Cylinder"));
        assert!(model.accepts("Text").is_denied());
        assert_eq!(cap.content_domain(), Some(Domain::Surface));
        assert_eq!(cap.accepts("Text"), Support::Allowed);
        assert!(cap.accepts("Cylinder").is_denied());
        assert_eq!(
            Slot {
                occupied: true,
                ..cap
            }
            .accepts("Text"),
            Support::Denied(Restriction::OccupiedSlot)
        );
        assert!(
            Slot {
                name: Some(SlotName::Default),
                ..cap
            }
            .accepts("Group")
            .is_denied()
        );
    }

    #[test]
    fn mesh3d_exposes_model_space_annotation_and_group_children() {
        let mesh = Slot {
            owner: Some(SpatialRole::Mesh),
            child_processing: None,
            domain: Some(Domain::Model),
            name: Some(SlotName::Default),
            occupied: false,
            effects: Some(false),
        };
        assert_eq!(mesh.accepts("Anchor"), Support::Allowed);
        assert_eq!(mesh.accepts("Group"), Support::Allowed);
        assert_eq!(mesh.accepts("Plane"), Support::Allowed);
        assert_eq!(mesh.accepts("Mesh3D"), Support::Allowed);
        assert_eq!(mesh.accepts("Sphere"), Support::Allowed);
        assert!(mesh.accepts("Text").is_denied());
    }

    #[test]
    fn placement_access_and_method_have_independent_rules() {
        let model = Actor::builtin("Group", Some(Domain::Model));
        let opacity = Operation::Property("opacity", Access::KeyframeWrite);
        assert_eq!(model.supports(opacity), Support::Allowed);
        assert_eq!(model.supports(Operation::Action(TimelineBuiltin::FadeOut)), Support::Allowed);
        assert!(model.supports(Operation::Action(TimelineBuiltin::Scale)).is_denied());
        assert!(model.properties(Access::Declare).any(|property| property.name == "xyz"));
        assert!(!model.properties(Access::Declare).any(|property| property.name == "at"));
        let emitter = Actor::builtin("Emitter", Some(Domain::Canvas));
        for access in [
            Access::Declare,
            Access::BuildRead,
            Access::FrameRead,
            Access::KeyframeWrite,
        ] {
            assert_eq!(emitter.supports(Operation::Property("rate", access)), Support::Allowed);
        }
        assert!(emitter.supports(Operation::Property("rate", Access::FrameWrite)).is_denied());
        assert_eq!(
            Actor::builtin("Group", None).supports(Operation::Property("xyz", Access::Declare)),
            Support::Unknown
        );
    }

    #[test]
    fn anchor_only_offers_typed_placement_and_center_geometry() {
        let canvas = Actor::builtin("Anchor", Some(Domain::Canvas));
        let model = Actor::builtin("Anchor", Some(Domain::Model));
        let surface = Actor::builtin("Anchor", Some(Domain::Surface));
        assert_eq!(canvas.supports(Operation::Property("at", Access::Declare)), Support::Allowed);
        assert!(canvas.supports(Operation::Property("xyz", Access::Declare)).is_denied());
        assert_eq!(model.supports(Operation::Property("xyz", Access::Declare)), Support::Allowed);
        assert!(model.supports(Operation::Property("at", Access::Declare)).is_denied());
        assert_eq!(surface.supports(Operation::Property("at", Access::Declare)), Support::Allowed);
        for property in ["opacity", "color", "size", "scale", "rotation", "offset"] {
            assert!(
                canvas.supports(Operation::Property(property, Access::Declare)).is_denied(),
                "Anchor must not advertise {property}"
            );
        }
        assert!(canvas.supports(Operation::Action(TimelineBuiltin::FadeIn)).is_denied());
        assert_eq!(canvas.supports(Operation::Action(TimelineBuiltin::Move)), Support::Allowed);
        assert!(
            !Slot {
                owner: Some(SpatialRole::Anchor),
                ..Slot::root(Some(Domain::Canvas))
            }
            .exists()
        );
        let caps = canvas.caps.expect("built-in caps");
        assert!(!caps.has_visual_content);
        assert!(!caps.is_container);
    }

    #[test]
    fn property_enumeration_matches_single_member_queries() {
        for primitive in CATALOG {
            let Some(ty) = primitive.static_type_name() else {
                continue;
            };
            for domain in [
                Some(Domain::Canvas),
                Some(Domain::Model),
                Some(Domain::Surface),
                None,
            ] {
                let actor = Actor::builtin(ty, domain);
                for access in [
                    Access::Declare,
                    Access::BuildRead,
                    Access::FrameRead,
                    Access::KeyframeWrite,
                    Access::FrameWrite,
                ] {
                    let names: Vec<_> =
                        actor.properties(access).map(|property| property.name).collect();
                    for property in PROPERTY_DESCRIPTORS {
                        assert_eq!(
                            names.contains(&property.name),
                            actor.supports(Operation::Property(property.name, access))
                                == Support::Allowed,
                            "{ty}.{0} in {domain:?} for {access:?}",
                            property.name,
                        );
                    }
                }
            }
        }
    }
}
