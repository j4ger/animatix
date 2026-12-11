//! Device-independent projected geometry for the opaque depth pass.
use super::{Draw, Scene};
use kurbo::{Affine, Rect};

/// Smallest homogeneous weight retained by the perspective camera.
pub const SPATIAL_NEAR_W: f64 = 1. / 1024.;

/// Immutable sampled surface. Vertices remain in model coordinates across camera changes.
#[derive(Debug)]
pub struct SpatialMesh {
    /// Positions in model space.
    pub vertices: Vec<[f64; 3]>,
    /// Signed winding defines the illuminated side.
    pub triangles: Vec<[usize; 3]>,
    /// Model-space bounds of the sampled vertices.
    pub bounds: [[f64; 3]; 2],
    /// Stable origin for packing model vertices into f32 GPU buffers.
    pub buffer_origin: [f64; 3],
    /// An unchanged prefix of the triangle stream that a renderer can retain.
    pub prefix: Option<SpatialMeshPrefix>,
    /// Optional base-color texture coordinates, aligned with the vertices.
    pub uv: Option<Vec<[f32; 2]>>,
    /// Optional per-vertex unit normals in model space, aligned with the vertices.
    /// When `None`, each triangle shades with its flat face normal.
    pub normals: Option<Vec<[f32; 3]>>,
    /// Illuminate both front and back sides of open surfaces.
    pub two_sided: bool,
}

impl PartialEq for SpatialMesh {
    fn eq(&self, other: &Self) -> bool {
        self.bounds == other.bounds
            && self.buffer_origin == other.buffer_origin
            && self.triangles == other.triangles
            && self.vertices == other.vertices
            && self.uv == other.uv
            && self.normals == other.normals
            && self.two_sided == other.two_sided
    }
}

/// Identical leading triangles in an independently cached mesh.
#[derive(Debug, PartialEq)]
pub struct SpatialMeshPrefix {
    /// Stable mesh containing the leading triangles, with no prefix of its own.
    pub data: std::sync::Arc<SpatialMesh>,
    /// Number of leading triangles to draw from the stable mesh.
    pub triangle_count: usize,
}

/// Sampling within the base level of a mesh texture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpatialTextureFilter {
    /// Sample a single texel.
    Nearest,
    /// Blend adjacent texels.
    #[default]
    Linear,
}

/// An opaque mesh base-color image and its UV sampler.
#[derive(Clone, Debug, PartialEq)]
pub struct SpatialTexture {
    /// Source RGBA image. The mesh samples only the RGB channels.
    pub image: peniko::ImageData,
    /// Horizontal and vertical texture addressing.
    pub wrap: [peniko::Extend; 2],
    /// Minification and magnification filters, respectively.
    pub filter: [SpatialTextureFilter; 2],
}

/// Shape-specific inputs for a spatial draw.
#[derive(Clone, PartialEq)]
pub enum SpatialShape {
    /// Planar, opaque face or arrow head.
    Face,
    /// Analytic sphere with optional camera-space lighting.
    Sphere {
        /// Radius in camera-space units.
        radius: f32,
        /// Unit lighting direction in the shape’s coordinate system.
        light: Option<[f32; 3]>,
    },
    /// Round-ended line. The span is measured in stroke radii.
    Stroke {
        /// Projected length divided by the stroke radius.
        span: f32,
    },
    /// Independent premultiplied artwork, tested against opaque geometry.
    Plane {
        /// Paint over opaque samples at equal depth when declared later.
        include_equal: bool,
    },
    /// Model-space geometry, affine rows mapping to canvas X, Y and camera depth.
    Mesh {
        /// Affine transform into canvas coordinates and camera depth.
        rows: [[f64; 4]; 3],
        /// Unit lighting direction in the shape’s coordinate system.
        light: Option<[f32; 3]>,
        /// Base-color image for the mesh's UVs, if supplied.
        texture: Option<SpatialTexture>,
        /// Shared immutable samples.
        data: std::sync::Arc<SpatialMesh>,
    },
}

/// One draw of a depth-tested model. Its bounds are in
/// canvas coordinates with increasing Z towards the viewer, in TL, TR, BL, BR order.
#[derive(Clone, PartialEq)]
pub struct SpatialPatch {
    /// Vertices in triangle strip order. With perspective, X and Y are
    /// homogeneous canvas numerators and Z is camera depth.
    pub corners: [[f64; 3]; 4],
    /// Straight surface color, already shaded for flat faces.
    pub color: [f32; 4],
    /// Geometry and shading used by this draw.
    pub shape: SpatialShape,
    /// Section half-spaces `dot(normal, point) + offset >= 0` in this
    /// patch's actor-local model coordinates. Mesh vertex positions use their
    /// source model coordinates; quad patches use `clip_positions`.
    pub section_planes: Vec<[f64; 4]>,
    /// Actor-local model coordinates for the four projected quad corners.
    /// Used to test section half-spaces without depending on the view or
    /// raster viewport. Mesh patches test their source vertices directly.
    pub clip_positions: [[f64; 3]; 4],
    /// Mounted paint composited over the face color.
    pub artwork: Option<FaceArtwork>,
    /// Use alpha blending and test depth without writing it. The flag gives
    /// the comparison to use at equal depth with opaque geometry.
    pub translucent: Option<bool>,
}

/// Face-local artwork in its own pixel grid. Camera motion reuses the texture.
#[derive(Clone, PartialEq)]
pub struct FaceArtwork {
    /// Vector paints expressed in face-local coordinates.
    pub scene: Scene,
    /// Logical rectangle covered by the texture.
    pub bounds: Rect,
    /// Requested pixel dimensions before geometry supersampling.
    pub size: [u32; 2],
}

/// Cropped, depth-tested space at the requested sampling density.
#[derive(Clone, PartialEq)]
pub struct SpatialLayer {
    /// Logical rectangle covered by the texture.
    pub bounds: Rect,
    /// Requested pixel dimensions before geometry supersampling.
    pub size: [u32; 2],
    /// Explicit sampling-density multiplier relative to the destination raster.
    pub quality: f64,
    /// Reciprocal camera distance. Zero is orthographic. The homogeneous
    /// weight of a vertex at camera depth z is 1 - z * inverse_distance.
    pub inverse_distance: f64,
    /// Primitives in author order for equal depth.
    pub patches: Vec<SpatialPatch>,
}

impl Scene {
    pub(crate) fn face_local_ink(&self, inverse: Affine) -> Option<Self> {
        let mut scene = Scene::new();
        scene.append(self, Some(inverse));
        // Strip round-off in inverse(camera) * camera. Keep changes many
        // orders of magnitude smaller than one texel outside the cache key.
        for draw in std::sync::Arc::make_mut(&mut scene.draws) {
            let transform = match draw {
                Draw::Fill { transform, .. }
                | Draw::FillRect { transform, .. }
                | Draw::Stroke { transform, .. }
                | Draw::Push { transform, .. }
                | Draw::BlurredRect { transform, .. } => transform,
                Draw::StrokeRect(stroke_rect) => &mut stroke_rect.transform,
                Draw::Glyphs(run) => &mut run.transform,
                Draw::Pop => continue,
                _ => return None,
            };
            *transform = Affine::new(transform.as_coeffs().map(|v| (v * 1e9).round() / 1e9));
        }
        Some(scene)
    }
}
