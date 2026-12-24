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
    ///
    /// Mirrors `spatial_legacy_diffuse`, `spatial_rim_tint`, `spatial_pbr_linear`
    /// (with `refl_y_sign = 1.0` for model/world-space +Y up), and `spatial_tonemap_srgb`
    /// in `crates/animatix-render/src/raster_gpu/spatial_pbr.wgsl`, followed by 8-bit floor
    /// quantization matching the GPU fragment output.
    pub fn shade_rgb(
        self,
        base: [f32; 3],
        normal: [f32; 3],
        light: [f32; 3],
        view_dir: [f32; 3],
        two_sided: bool,
    ) -> [f32; 3] {
        self.shade_rgb_with_shadow(base, normal, light, view_dir, two_sided, 1.0)
    }

    /// Evaluates the surface material shading model with a directional shadow factor in `0..=1`.
    pub fn shade_rgb_with_shadow(
        self,
        base: [f32; 3],
        normal: [f32; 3],
        light: [f32; 3],
        view_dir: [f32; 3],
        two_sided: bool,
        shadow: f32,
    ) -> [f32; 3] {
        let shadow = shadow.clamp(0.0, 1.0);
        let nlen = dot3(normal, normal).sqrt();
        if nlen <= 1e-6 {
            return base;
        }
        let n = [normal[0] / nlen, normal[1] / nlen, normal[2] / nlen];
        let ndl = dot3(n, light);
        let lit = if two_sided { ndl.abs() } else { ndl.max(0.0) };
        if self.is_legacy_diffuse() {
            // Mirrors `spatial_legacy_diffuse` in `spatial_pbr.wgsl`.
            let shade = (0.4 + 0.6 * lit * shadow).powf(1.0 / 2.2);
            return base.map(|c| (c * shade * 255.0).floor() / 255.0);
        }

        let base_lin = base.map(|c| c.clamp(0.0, 1.0).powf(2.2));
        let v = normalize3_clamped(view_dir);
        let ndv_raw = dot3(n, v);
        let ndv = if two_sided {
            ndv_raw.abs()
        } else {
            ndv_raw.max(0.0)
        };

        // Cool studio fill light opposite the key light (`refl_y_sign = 1.0`).
        let fill_dir = normalize3_clamped([-light[0] * 0.85, 0.42, 0.58]);
        let ndf = dot3(n, fill_dir);
        let fill_lit = if two_sided { ndf.abs() } else { ndf.max(0.0) };

        let h = normalize3_clamped([light[0] + v[0], light[1] + v[1], light[2] + v[2]]);
        let ndh_raw = dot3(n, h);
        let ndh = if two_sided {
            ndh_raw.abs()
        } else {
            ndh_raw.max(0.0)
        };

        let m = self.metallic.clamp(0.0, 1.0);
        let r = self.roughness.clamp(0.04, 1.0);
        let smoothness = 1.0 - r;
        let smooth2 = smoothness * smoothness;

        // Schlick Fresnel and roughness-energy specular lobe (`spatial_pbr_linear`).
        let one_minus_ndh = (1.0 - ndh).clamp(0.0, 1.0);
        let om2 = one_minus_ndh * one_minus_ndh;
        let schlick = om2 * om2 * one_minus_ndh;
        let shininess = mix(mix(6.0, 48.0, smooth2), mix(16.0, 240.0, smooth2), m);
        let spec_gate = smoothstep(0.0, 0.12, lit);
        let spec_energy = mix(0.32, 1.85, m) * smooth2;
        let direct_lit = lit * shadow;
        let spec_lobe = ndh.powf(shininess) * spec_energy * spec_gate * shadow;

        let diff_weight = mix(0.20 + 0.78 * direct_lit, 0.06 + 0.28 * direct_lit, m);
        let fill_scale = fill_lit * mix(0.32, 0.14, m);
        let fill_bounce = [0.10 * fill_scale, 0.16 * fill_scale, 0.28 * fill_scale];

        let env_scale = m * (0.20 + 0.65 * smoothness);
        let env_sky = if env_scale > 0.001 {
            let refl_y = (2.0 * ndv * n[1] - v[1]).clamp(-1.0, 1.0);
            let oh = 1.0 - refl_y.abs();
            let horizon = oh * oh * oh;
            let env_t = smoothstep(-0.3, 0.85, refl_y);
            [
                mix(0.04, 0.65, env_t) + 0.20 * horizon,
                mix(0.06, 0.75, env_t) + 0.24 * horizon,
                mix(0.12, 0.92, env_t) + 0.34 * horizon,
            ]
        } else {
            [0.0; 3]
        };

        let rim = self.rim.clamp(0.0, 2.0);
        let one_minus_ndv = (1.0 - ndv).clamp(0.0, 1.0);
        let fresnel = one_minus_ndv * one_minus_ndv * one_minus_ndv * rim;
        let rim_base = [0.68_f32, 0.84, 1.0];
        let emissive_scale = self.emissive.clamp(0.0, 3.0) * 1.25;

        std::array::from_fn(|i| {
            let f0 = mix(0.04, base_lin[i] * 0.88 + 0.12, m);
            let spec_fresnel = f0 + (1.0 - f0) * schlick;
            // Mirrors `spatial_rim_tint(base_lin, 0.45)` in `spatial_pbr.wgsl`.
            let rim_tint = mix(rim_base[i], (base_lin[i] * 1.4 + 0.18).min(1.0), 0.45);
            let linear = base_lin[i] * diff_weight
                + base_lin[i] * fill_bounce[i]
                + spec_fresnel * spec_lobe
                + base_lin[i] * env_sky[i] * env_scale
                + rim_tint * fresnel
                + base_lin[i] * emissive_scale;
            // Mirrors `spatial_tonemap_srgb` in `spatial_pbr.wgsl`.
            let mapped = (linear / (1.0 + 0.22 * linear.max(0.0))).clamp(0.0, 1.0);
            let gamma = mapped.powf(1.0 / 2.2);
            (gamma * 255.0).floor() / 255.0
        })
    }
}

/// Linear interpolation matching WGSL `mix(a, b, t)`.
#[inline]
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Hermite smoothstep matching WGSL `smoothstep(edge0, edge1, x)`.
#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn normalize3_clamped(v: [f32; 3]) -> [f32; 3] {
    let len = dot3(v, v).sqrt().max(1e-6);
    [v[0] / len, v[1] / len, v[2] / len]
}

/// Anti-aliased quad-grid wireframe overlay for procedural 3D surfaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialWireframe {
    /// Straight RGBA stroke color (alpha already scaled by actor opacity).
    pub color: [f32; 4],
    /// Stroke width in spatial layer framebuffer pixels.
    pub width_px: f32,
    /// Number of quad intervals (`resolution - 1`) across the `[0, 1]` UV domain.
    pub cells: f32,
}

/// Shape-specific inputs for a spatial draw.
#[derive(Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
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
        /// Sphere center in Space3D world coordinates (camera-independent).
        world_center: [f64; 3],
        /// Unit camera right vector in Space3D world space.
        camera_right: [f32; 3],
        /// Unit camera down vector in Space3D world space.
        camera_down: [f32; 3],
    },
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
    Mesh {
        /// Affine transform into canvas coordinates and camera depth.
        rows: [[f64; 4]; 3],
        /// Affine transform from model space into Space3D world coordinates (camera-independent).
        world_rows: [[f64; 4]; 3],
        /// Unit lighting direction in the shape’s coordinate system.
        light: Option<[f32; 3]>,
        /// Unit camera view direction in the shape's model space.
        view_dir: [f32; 3],
        /// Surface material response.
        material: SpatialMaterial,
        /// Base-color image for the mesh's UVs, if supplied.
        texture: Option<SpatialTexture>,
        /// Optional anti-aliased quad-grid wireframe overlay for procedural surfaces.
        wireframe: Option<SpatialWireframe>,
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
    /// World-space shadow geometry and shadowed surface color for planar faces (`Box3D`).
    pub face_shadow: Option<SpatialFaceShadow>,
}

/// World-space shadow geometry and shadowed surface color for a planar face (`Box3D`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialFaceShadow {
    /// Four quad corners in Space3D world space (TL, TR, BL, BR).
    pub world_corners: [[f64; 3]; 4],
    /// Outward unit face normal in Space3D world space.
    pub world_normal: [f32; 3],
    /// Straight surface RGB when fully in shadow (zero direct key light).
    /// `None` for unlit (`shade: "flat"`) faces that cast shadows without receiving them.
    pub shadow_rgb: Option<[f32; 3]>,
}

/// Directional shadow-map settings for a [`SpatialLayer`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialShadowConfig {
    /// Unit directional light vector in Space3D world space (pointing toward the light).
    pub light_dir: [f32; 3],
    /// Depth bias in light-space `[0, 1]` depth units to prevent shadow acne.
    pub bias: f32,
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
    /// Directional shadow-map configuration for this space, when enabled.
    pub shadows: Option<SpatialShadowConfig>,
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
                Draw::Glyphs(run) => &mut std::sync::Arc::make_mut(run).transform,
                Draw::Pop => continue,
                _ => return None,
            };
            *transform = Affine::new(transform.as_coeffs().map(|v| (v * 1e9).round() / 1e9));
        }
        Some(scene)
    }
}
