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
        if std::ptr::eq(self, other) {
            return true;
        }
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

/// Surface material response for 3D solids.
/// Default (`metallic: 0.0, roughness: 1.0, rim: 0.0`) preserves pure matte Lambertian shading.
/// Procedural 3D surface pattern mode for solids.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum SpatialPattern {
    /// Smooth surface with no procedural texture.
    #[default]
    None = 0,
    /// Fine machined brushed-metal grooves.
    Brushed = 1,
    /// Subtle cast-mineral / volcanic micro-grain.
    Grain = 2,
    /// Engraved celestial latitude/longitude grid lines.
    Grid = 3,
    /// Flowing 3D mineral marble veining.
    Marble = 4,
    /// Comet-tail longitudinal fade and head flare along curve UV.
    Trail = 5,
    /// Precision astrolabe dashed graduation ticks along curve UV.
    Dashed = 6,
    /// Low-key orbital rail with bright harmonic energy pulse nodes.
    Pulse = 7,
    /// Boiling stellar photosphere with convective granulation and limb darkening.
    Star = 8,
    /// Charred volcanic crust fractured by incandescent magma fissures.
    Magma = 9,
}

impl SpatialPattern {
    /// Parse a surface pattern name (`none`, `brushed`, `grain`, `grid`, `marble`).
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "" | "none" => Some(Self::None),
            "brushed" => Some(Self::Brushed),
            "grain" => Some(Self::Grain),
            "grid" => Some(Self::Grid),
            "marble" => Some(Self::Marble),
            "trail" => Some(Self::Trail),
            "dashed" => Some(Self::Dashed),
            "pulse" => Some(Self::Pulse),
            "star" => Some(Self::Star),
            "magma" => Some(Self::Magma),
            _ => None,
        }
    }

    /// Canonical name for this procedural surface pattern.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Brushed => "brushed",
            Self::Grain => "grain",
            Self::Grid => "grid",
            Self::Marble => "marble",
            Self::Trail => "trail",
            Self::Dashed => "dashed",
            Self::Pulse => "pulse",
            Self::Star => "star",
            Self::Magma => "magma",
        }
    }
}

/// Surface material response for 3D solids.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialMaterial {
    /// Metallic reflectance factor in `0..=1`.
    pub metallic: f32,
    /// Surface microfacet roughness in `0..=1` (1.0 is pure matte).
    pub roughness: f32,
    /// Fresnel grazing-angle rim light intensity in `0..=2`.
    pub rim: f32,
    /// Self-illumination strength in `0..=3`, independent of external light.
    pub emissive: f32,
    /// Optional 3D procedural surface texture / micro-bump pattern.
    pub pattern: SpatialPattern,
    /// Animatable phase offset for flowing procedural patterns.
    pub pattern_phase: f32,
}

impl Default for SpatialMaterial {
    fn default() -> Self {
        Self {
            metallic: 0.0,
            roughness: 1.0,
            rim: 0.0,
            emissive: 0.0,
            pattern: SpatialPattern::None,
            pattern_phase: 0.0,
        }
    }
}

impl SpatialMaterial {
    /// Returns true when default pure-Lambertian shading applies.
    pub fn is_legacy_diffuse(self) -> bool {
        self.metallic <= 0.0
            && self.roughness >= 0.999
            && self.rim <= 0.0
            && self.emissive <= 0.0
            && self.pattern == SpatialPattern::None
    }

    /// Evaluates the surface material shading model for an RGB base color.
    pub fn shade_rgb(
        self,
        base: [f32; 3],
        normal: [f32; 3],
        light: [f32; 3],
        view_dir: [f32; 3],
        two_sided: bool,
    ) -> [f32; 3] {
        let nlen = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        if nlen <= 1e-6 {
            return base;
        }
        let n = [normal[0] / nlen, normal[1] / nlen, normal[2] / nlen];
        let ndl = n[0] * light[0] + n[1] * light[1] + n[2] * light[2];
        let lit = if two_sided { ndl.abs() } else { ndl.max(0.0) };
        if self.is_legacy_diffuse() {
            let shade = (0.4 + 0.6 * lit).powf(1.0 / 2.2);
            return [
                (base[0] * shade * 255.0).floor() / 255.0,
                (base[1] * shade * 255.0).floor() / 255.0,
                (base[2] * shade * 255.0).floor() / 255.0,
            ];
        }
        let vlen =
            (view_dir[0] * view_dir[0] + view_dir[1] * view_dir[1] + view_dir[2] * view_dir[2])
                .sqrt()
                .max(1e-6);
        let v = [view_dir[0] / vlen, view_dir[1] / vlen, view_dir[2] / vlen];
        let ndv_raw = n[0] * v[0] + n[1] * v[1] + n[2] * v[2];
        let ndv = if two_sided {
            ndv_raw.abs()
        } else {
            ndv_raw.max(0.0)
        };
        let h_raw = [light[0] + v[0], light[1] + v[1], light[2] + v[2]];
        let hlen = (h_raw[0] * h_raw[0] + h_raw[1] * h_raw[1] + h_raw[2] * h_raw[2])
            .sqrt()
            .max(1e-6);
        let h = [h_raw[0] / hlen, h_raw[1] / hlen, h_raw[2] / hlen];
        let ndh_raw = n[0] * h[0] + n[1] * h[1] + n[2] * h[2];
        let ndh = if two_sided {
            ndh_raw.abs()
        } else {
            ndh_raw.max(0.0)
        };

        let base_lin = base.map(|c| c.clamp(0.0, 1.0).powf(2.2));
        let metallic = self.metallic.clamp(0.0, 1.0);
        let roughness = self.roughness.clamp(0.04, 1.0);
        let rim = self.rim.clamp(0.0, 2.0);
        let smoothness = 1.0 - roughness;
        let shininess = 8.0 + (220.0 - 8.0) * smoothness * smoothness;
        let sg = (lit / 0.12).clamp(0.0, 1.0);
        let spec_gate = sg * sg * (3.0 - 2.0 * sg);
        let spec_lobe = ndh.powf(shininess) * (0.06 + 1.59 * smoothness) * spec_gate;

        let refl_y = (2.0 * ndv * n[1] - v[1]).clamp(-1.0, 1.0);
        let horizon = (1.0 - refl_y.abs()).powf(3.0);
        let st = ((refl_y + 0.3) / 1.15).clamp(0.0, 1.0);
        let env_t = st * st * (3.0 - 2.0 * st);
        let env_sky = [
            0.04 + (0.62 - 0.04) * env_t + 0.18 * horizon,
            0.06 + (0.72 - 0.06) * env_t + 0.22 * horizon,
            0.11 + (0.88 - 0.11) * env_t + 0.30 * horizon,
        ];

        let diff_weight = (0.22 + 0.78 * lit) * (1.0 - metallic) + (0.06 + 0.28 * lit) * metallic;
        let fresnel = (1.0 - ndv).clamp(0.0, 1.0).powf(3.0) * rim;
        let spec_scale = 0.55 * (1.0 - metallic) + 1.45 * metallic;
        let env_scale = metallic * (0.18 + 0.58 * smoothness);
        let rim_base = [0.65_f32, 0.82_f32, 1.0_f32];

        let mut out = [0.0f32; 3];
        for i in 0..3 {
            let spec_tint = (1.0 - metallic) + metallic * (base_lin[i] * 0.82 + 0.18);
            let rim_tint = 0.55 * rim_base[i] + 0.45 * (base_lin[i] * 1.4 + 0.18).min(1.0);
            let linear = base_lin[i] * diff_weight
                + spec_tint * spec_lobe * spec_scale
                + base_lin[i] * env_sky[i] * env_scale
                + rim_tint * fresnel
                + base_lin[i] * self.emissive.clamp(0.0, 3.0) * 1.35;
            let mapped = (linear / (1.0 + 0.22 * linear.max(0.0))).clamp(0.0, 1.0);
            let gamma = mapped.powf(1.0 / 2.2);
            out[i] = (gamma * 255.0).floor() / 255.0;
        }
        out
    }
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
        /// Surface material response.
        material: SpatialMaterial,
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
        /// Unit camera view direction in the shape's model space.
        view_dir: [f32; 3],
        /// Surface material response.
        material: SpatialMaterial,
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
