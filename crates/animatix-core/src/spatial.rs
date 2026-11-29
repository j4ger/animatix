//! Coordinate domains shared by the editor and timeline builder.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Domain {
    #[default]
    Canvas,
    Model,
    Surface,
}

pub const FACES: [&str; 6] = ["front", "back", "left", "right", "top", "bottom"];

impl Domain {
    pub fn children(self, actor: &str) -> Self {
        match actor {
            "Space3D" | "Box3D" => Self::Model,
            "Plane" => Self::Surface,
            _ => self,
        }
    }

    pub fn placement_error(self, actor: &str) -> Option<&'static str> {
        match (self, actor) {
            (Self::Canvas, "Space3D") => None,
            (_, "Space3D") => Some("Place Space3D on the outer 2D canvas"),
            (Self::Model, "Group" | "Box3D" | "Plane" | "Sphere") => None,
            (Self::Model, _) => Some("Place 2D artwork inside a Plane or a Box3D face slot"),
            (_, "Box3D" | "Plane" | "Sphere") => Some("This actor requires a Space3D parent"),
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
