//! Coordinate domains shared by the editor and timeline builder.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Domain {
    #[default]
    Canvas,
    Model,
    Surface,
}

pub const PLANE_MOUNTS: [&str; 7] = ["front", "back", "left", "right", "top", "bottom", "camera"];

pub const FACES: [&str; 6] = ["front", "back", "left", "right", "top", "bottom"];

/// Spatial properties that must be fixed on declaration rather than mutated on later keyframes.
pub const DECL_ONLY_SPATIAL_PROPS: [&str; 6] = [
    "mount",
    "double_sided",
    "shade",
    "clip_viewport",
    "lighting",
    "anchor_z",
];

/// Properties owned by a `SurfacePlot` height-field declaration.
pub const SURFACE_PLOT_PROPS: [&str; 4] = ["func", "x_domain", "y_domain", "resolution"];

/// Whether `name` is a spatial property fixed at declaration time.
pub fn is_decl_only_spatial_prop(name: &str) -> bool {
    DECL_ONLY_SPATIAL_PROPS.contains(&name)
}

/// Whether `name` is a `SurfacePlot` sampling/function property.
pub fn is_surface_plot_prop(name: &str) -> bool {
    SURFACE_PLOT_PROPS.contains(&name)
}

/// The placement and child-coordinate behavior declared by a primitive card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SpatialRole {
    #[default]
    Planar,
    Group,
    /// A 3D local coordinate hierarchy container with uniform `scale`.
    Group3D,
    Space,
    Plane,
    /// A named, non-visual point in the coordinate domain inherited from its parent.
    Anchor,
    Box,
    Sphere,
    Line,
    Arrow,
    Curve,
    Tube,
    HeightField,
    Cylinder,
    Mesh,
    Torus,
    Extrude,
    Lathe,
    Boolean,
    /// An unshadowed omnidirectional local light node inside Space3D.
    PointLight,
    /// An unshadowed cone spotlight node inside Space3D.
    SpotLight,
}

pub fn role_for_type(actor_type: &str) -> SpatialRole {
    crate::builtins::catalog_lookup(actor_type).map_or(SpatialRole::Planar, |info| info.spatial)
}

impl SpatialRole {
    /// A fixed child coordinate domain, or None when the actor inherits its host.
    pub const fn child_domain(self) -> Option<Domain> {
        match self {
            Self::Space | Self::Box | Self::Cylinder => Some(Domain::Model),
            Self::Plane | Self::Extrude | Self::Lathe => Some(Domain::Surface),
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
    /// Whether this actor is only a positional marker and cannot own children.
    pub const fn no_children(self) -> bool {
        matches!(self, Self::Anchor | Self::PointLight | Self::SpotLight)
    }
    /// Whether this 3D/spatial role enforces declaration-only spatial properties (`shade`, `mount`, `double_sided`, `clip_viewport`).
    pub const fn has_decl_only_spatial_props(self) -> bool {
        matches!(
            self,
            Self::Space
                | Self::Plane
                | Self::Sphere
                | Self::Box
                | Self::HeightField
                | Self::Cylinder
                | Self::Mesh
                | Self::Torus
                | Self::Extrude
                | Self::Lathe
                | Self::Boolean
        )
    }
    pub const fn model_only(self) -> bool {
        matches!(
            self,
            Self::Group3D
                | Self::Plane
                | Self::Box
                | Self::Sphere
                | Self::HeightField
                | Self::Cylinder
                | Self::Tube
                | Self::Mesh
                | Self::Torus
                | Self::Extrude
                | Self::Lathe
                | Self::PointLight
                | Self::SpotLight
        )
    }
    pub const fn model_stroke(self) -> bool {
        matches!(self, Self::Line | Self::Arrow | Self::Curve)
    }
    pub const fn leaf_in_model(self) -> bool {
        matches!(
            self,
            Self::Sphere
                | Self::HeightField
                | Self::Tube
                | Self::Torus
                | Self::PointLight
                | Self::SpotLight
        ) || self.model_stroke()
    }
}

impl Domain {
    pub fn children(self, actor: &str) -> Self {
        role_for_type(actor).child_domain().unwrap_or(self)
    }

    pub fn placement_error(self, actor: &str) -> Option<&'static str> {
        self.placement_error_for(role_for_type(actor))
    }

    pub(crate) fn placement_error_for(self, role: SpatialRole) -> Option<&'static str> {
        match (self, role) {
            (Self::Canvas, SpatialRole::Space) => None,
            (_, SpatialRole::Space) => Some("Place Space3D on the outer 2D canvas"),
            (Self::Model, SpatialRole::Planar) => {
                Some("Place 2D artwork inside a Plane or a solid's face slot")
            },
            (Self::Model, _) => None,
            (_, SpatialRole::Group3D) => Some("Group3D requires a Space3D parent"),
            (_, SpatialRole::PointLight) => Some("PointLight requires a Space3D parent"),
            (_, SpatialRole::SpotLight) => Some("SpotLight requires a Space3D parent"),
            (_, role) if role.model_only() => Some("This actor requires a Space3D parent"),
            _ => None,
        }
    }

    pub fn property_error(self, property: &str) -> Option<&'static str> {
        match (self, property) {
            (
                Self::Model,
                "at" | "position" | "offset" | "shift" | "anchor" | "above" | "below" | "left_of"
                | "right_of" | "rotation" | "transform" | "rotate_x" | "rotate_y" | "elevation",
            ) => Some("Use xyz and rotate_deg to place a model in Space3D"),
            (Self::Model, "scale") => Some(
                "Model-space actors are rigid bodies and cannot be scaled directly; animate geometry dimensions (radius, tube_radius, size, height), wrap in a Group or Group3D, or scale the enclosing Space3D instead",
            ),
            (Self::Model, "blend") => Some("Model-space blending is not implemented"),
            (Self::Canvas | Self::Surface, "hidden_stroke") => {
                Some("hidden_stroke is available only on Line, Arrow, or PlotCurve in Space3D")
            },
            (Self::Canvas | Self::Surface, "xyz" | "rotate_deg") => {
                Some("Use at on a 2D surface, or move its enclosing Plane with xyz")
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Domain;

    #[test]
    fn hidden_stroke_is_scoped_to_model_domain() {
        assert_eq!(Domain::Model.property_error("hidden_stroke"), None);
        assert!(Domain::Canvas.property_error("hidden_stroke").is_some());
        assert!(Domain::Surface.property_error("hidden_stroke").is_some());
        assert_eq!(Domain::Model.property_error("stroke"), None);
    }

    #[test]
    fn model_scale_has_specific_rigid_body_diagnostic() {
        let msg = Domain::Model
            .property_error("scale")
            .expect("scale should be rejected in Model domain");
        assert!(msg.contains("rigid bodies"), "unexpected message: {msg}");
        assert!(msg.contains("Space3D"), "unexpected message: {msg}");
    }
}
