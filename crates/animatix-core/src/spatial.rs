//! Coordinate domains shared by the editor and timeline builder.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Domain {
    #[default]
    Canvas,
    Model,
    Surface,
}

pub const PLANE_MOUNTS: [&str; 7] = ["front", "back", "left", "right", "top", "bottom", "camera"];

pub const FACES: [&str; 6] = ["front", "back", "left", "right", "top", "bottom"];

/// The placement and child-coordinate behavior declared by a primitive card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpatialRole {
    #[default]
    Planar,
    Group,
    Space,
    Plane,
    Box,
    Sphere,
    Line,
    Arrow,
    Curve,
    HeightField,
    Cylinder,
    Mesh,
}

pub fn role_for_type(actor_type: &str) -> SpatialRole {
    crate::builtins::catalog_lookup(actor_type).map_or(SpatialRole::Planar, |info| info.spatial)
}

impl SpatialRole {
    /// A fixed child coordinate domain, or None when the actor inherits its host.
    pub const fn child_domain(self) -> Option<Domain> {
        match self {
            Self::Space | Self::Box | Self::Cylinder => Some(Domain::Model),
            Self::Plane => Some(Domain::Surface),
            _ => None,
        }
    }
    pub const fn face_slots(self) -> &'static [&'static str] {
        match self {
            Self::Box => &FACES,
            Self::Cylinder => &["top", "bottom"],
            _ => &[],
        }
    }
    pub const fn model_only(self) -> bool {
        matches!(
            self,
            Self::Plane
                | Self::Box
                | Self::Sphere
                | Self::HeightField
                | Self::Cylinder
                | Self::Mesh
        )
    }
    pub const fn model_stroke(self) -> bool {
        matches!(self, Self::Line | Self::Arrow | Self::Curve)
    }
    pub const fn leaf_in_model(self) -> bool {
        matches!(self, Self::Sphere | Self::HeightField | Self::Mesh) || self.model_stroke()
    }
}

impl Domain {
    pub fn children(self, actor: &str) -> Self {
        role_for_type(actor).child_domain().unwrap_or(self)
    }

    pub fn placement_error(self, actor: &str) -> Option<&'static str> {
        let role = role_for_type(actor);
        match (self, role) {
            (Self::Canvas, SpatialRole::Space) => None,
            (_, SpatialRole::Space) => Some("Place Space3D on the outer 2D canvas"),
            (Self::Model, SpatialRole::Planar) => {
                Some("Place 2D artwork inside a Plane or a solid's face slot")
            },
            (Self::Model, _) => None,
            (_, role) if role.model_only() => Some("This actor requires a Space3D parent"),
            _ => None,
        }
    }

    pub fn property_error(self, property: &str) -> Option<&'static str> {
        match (self, property) {
            (
                Self::Model,
                "at" | "position" | "offset" | "shift" | "anchor" | "rotation" | "transform"
                | "scale" | "rotate_x" | "rotate_y" | "elevation",
            ) => Some("Use xyz and rotate_deg to place a model in Space3D"),
            (Self::Canvas | Self::Surface, "xyz" | "rotate_deg") => {
                Some("Use at on a 2D surface, or move its enclosing Plane with xyz")
            },
            _ => None,
        }
    }
}
