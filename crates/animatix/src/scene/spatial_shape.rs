//! Shape payloads for [`super::SpatialPatch`] draws.

use kurbo::{Affine, Rect};

use super::{SpatialMaterial, SpatialMesh, SpatialTexture, SpatialWireframe};

/// Payload for an analytic sphere (orthographic or perspective) ray-cast per pixel on GPU.
#[derive(Clone, PartialEq)]
pub struct SpatialSphereData {
    /// Enclosing logical canvas bounding box (post-`world` 2D affine).
    pub canvas_rect: Rect,
    /// Affine inverse of `world`, mapping logical canvas `(X, Y)` to camera target-plane `pt`.
    pub canvas_to_camera: Affine,
    /// Affine 3x4 transform from camera-aligned `[-radius, radius]^3` into homogeneous `q`-space.
    pub q_rows: [[f64; 4]; 3],
    /// Radius in camera/world units.
    pub radius: f32,
    /// Unit lighting direction in camera coordinates `(right, down, eye)`.
    pub light: Option<[f32; 3]>,
    /// Surface material response.
    pub material: SpatialMaterial,
    /// Sphere center in Space3D world coordinates (camera-independent).
    pub world_center: [f64; 3],
    /// Sphere center in camera coordinates `[dot(right, o), dot(down, o), dot(eye, o)]`.
    pub camera_center: [f64; 3],
    /// Unit camera right vector in Space3D world space.
    pub camera_right: [f32; 3],
    /// Unit camera down vector in Space3D world space.
    pub camera_down: [f32; 3],
    /// Unit camera eye vector in Space3D world space.
    pub camera_eye: [f32; 3],
}

/// Payload for an analytic capped cylinder (orthographic or perspective) ray-cast per pixel on GPU.
#[derive(Clone, PartialEq)]
pub struct SpatialCylinderData {
    /// Enclosing logical canvas bounding box (post-`world` 2D affine).
    pub canvas_rect: Rect,
    /// Affine inverse of `world`, mapping logical canvas `(X, Y)` to camera target-plane `pt`.
    pub canvas_to_camera: Affine,
    /// Affine 3x4 transform from cylinder-local bounds into homogeneous `q`-space.
    pub q_rows: [[f64; 4]; 3],
    /// Cylinder radius in local/world units.
    pub radius: f32,
    /// Half of cylinder axial height (`height * 0.5`).
    pub half_height: f32,
    /// Unit lighting direction in camera coordinates `(right, down, eye)`.
    pub light: Option<[f32; 3]>,
    /// Surface material response.
    pub material: SpatialMaterial,
    /// Cylinder center (`pose.o`) in Space3D world coordinates.
    pub world_center: [f64; 3],
    /// Unit local axes `(pose.u, pose.v, pose.n)` in Space3D world coordinates.
    pub pose_axes: [[f64; 3]; 3],
    /// Camera basis `(right, down, eye)` projected into cylinder local coordinates.
    pub camera_in_local: [[f64; 3]; 3],
}

/// Payload for model-space triangle mesh geometry with affine transforms into canvas and world space.
#[derive(Clone, PartialEq)]
pub struct SpatialMeshData {
    /// Affine transform into canvas coordinates and camera depth.
    pub rows: [[f64; 4]; 3],
    /// Affine transform from model space into Space3D world coordinates (camera-independent).
    pub world_rows: [[f64; 4]; 3],
    /// Unit lighting direction in the shape's coordinate system.
    pub light: Option<[f32; 3]>,
    /// Unit camera view direction in the shape's model space.
    pub view_dir: [f32; 3],
    /// Surface material response.
    pub material: SpatialMaterial,
    /// Base-color image for the mesh's UVs, if supplied.
    pub texture: Option<SpatialTexture>,
    /// Optional anti-aliased quad-grid wireframe overlay for procedural surfaces.
    pub wireframe: Option<SpatialWireframe>,
    /// Shared immutable samples.
    pub data: std::sync::Arc<SpatialMesh>,
}

/// Shape-specific inputs for a spatial draw.
#[derive(Clone, PartialEq)]
pub enum SpatialShape {
    /// Planar, opaque face or arrow head.
    Face,
    /// Analytic sphere (orthographic or perspective) ray-cast per pixel on GPU.
    Sphere(Box<SpatialSphereData>),
    /// Analytic capped cylinder (orthographic or perspective) ray-cast per pixel on GPU.
    Cylinder(Box<SpatialCylinderData>),
    /// Round-ended line. The span is measured in stroke radii.
    Stroke {
        /// Projected length divided by the stroke radius.
        span: f32,
    },
    /// Dashed hidden-line stroke rendered only where occluded by opaque solids
    /// (`DepthCompare::Greater`, no depth write). Distances are in stroke radii.
    HiddenStroke {
        /// Projected length divided by the stroke radius.
        span: f32,
        /// Dash on-length divided by the stroke radius.
        dash_on: f32,
        /// Full dash period (`dash_on + dash_gap`) divided by the stroke radius.
        dash_period: f32,
        /// Starting dash phase along the polyline divided by the stroke radius.
        phase: f32,
    },
    /// Independent premultiplied artwork, tested against opaque geometry.
    Plane {
        /// Paint over opaque samples at equal depth when declared later.
        include_equal: bool,
        /// Optional affine UV mapping `[sx, sy, ox, oy]` computing
        /// `uv = clip_position.xy * [sx, sy] + [ox, oy]` for BSP-split sub-triangles.
        uv_map: Option<[f32; 4]>,
    },
    /// Model-space geometry, affine rows mapping to canvas X, Y and camera depth.
    Mesh(Box<SpatialMeshData>),
}

/// Homogeneous `q`-space 3x4 transform paired with local 3D `[min, max]` bounds.
pub type VolumetricQuadricBounds = ([[f64; 4]; 3], [[f64; 3]; 2]);

impl SpatialShape {
    /// Homogeneous `q`-space 3x4 transform and local 3D bounds `[min, max]` for
    /// volumetric shapes (`Mesh`, `Sphere`, `Cylinder`), enabling exact shared
    /// near-plane clipping and 3D half-space plane ordering.
    pub fn volumetric_q_bounds(&self) -> Option<VolumetricQuadricBounds> {
        match self {
            Self::Mesh(mesh) => Some((mesh.rows, mesh.data.bounds)),
            Self::Sphere(sphere) => {
                let r = f64::from(sphere.radius);
                Some((sphere.q_rows, [[-r, -r, -r], [r, r, r]]))
            },
            Self::Cylinder(cyl) => {
                let r = f64::from(cyl.radius);
                let hh = f64::from(cyl.half_height);
                Some((cyl.q_rows, [[-r, -r, -hh], [r, r, hh]]))
            },
            _ => None,
        }
    }
}
