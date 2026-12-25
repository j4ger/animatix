//! Device-independent projected geometry for the opaque depth pass.
use super::{Draw, Scene};
use kurbo::{Affine, Rect};

/// Smallest homogeneous weight retained by the perspective camera.
pub const SPATIAL_NEAR_W: f64 = 1. / 1024.;

/// Monotonically increasing process-local identifier for [`SpatialMesh`] instances.
pub fn next_spatial_mesh_id() -> u64 {
    static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Immutable sampled surface. Vertices remain in model coordinates across camera changes.
#[derive(Debug)]
pub struct SpatialMesh {
    /// Process-local stable identity (excluded from structural `PartialEq`).
    pub id: u64,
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
    /// Glossy dark wet asphalt with micro-aggregate speckle and puddle reflection.
    WetAsphalt = 10,
    /// Crisp architectural ceramic/slate tile grid with recessed grout seams.
    Tile = 11,
    /// Concentric animated water/surface ripples.
    Ripple = 12,
}

impl SpatialPattern {
    /// Parse a surface pattern name (`none`, `brushed`, `grain`, `grid`, `marble`, `wet_asphalt`, `tile`, `ripple`, ...).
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
            "wet_asphalt" => Some(Self::WetAsphalt),
            "tile" => Some(Self::Tile),
            "ripple" => Some(Self::Ripple),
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
            Self::WetAsphalt => "wet_asphalt",
            Self::Tile => "tile",
            Self::Ripple => "ripple",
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

/// Named lighting presets for [`SpatialLayer`] and `Space3D.lighting`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum SpatialLightingPreset {
    /// Legacy Animatix cool fill and neutral energy.
    #[default]
    Default = 0,
    /// Balanced softbox studio fill with crisp highlights and subtle AO.
    StudioPbr = 1,
    /// Cool high-contrast rim-lit showcase lighting.
    CyberRim = 2,
    /// Flat, low-specular drafting lighting with strong ambient bounce.
    MatteDraft = 3,
    /// Zero base directional/ambient light; illuminates solely via local PointLight/SpotLight and emissive.
    None = 4,
}

impl SpatialLightingPreset {
    /// All supported presets in discriminant order.
    pub const ALL: [Self; 5] = [
        Self::Default,
        Self::StudioPbr,
        Self::CyberRim,
        Self::MatteDraft,
        Self::None,
    ];

    /// Canonical DSL name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::StudioPbr => "studio_pbr",
            Self::CyberRim => "cyber_rim",
            Self::MatteDraft => "matte_draft",
            Self::None => "none",
        }
    }

    /// Parse a preset name (or short alias) from DSL text.
    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "default" => Some(Self::Default),
            "studio_pbr" | "studio" => Some(Self::StudioPbr),
            "cyber_rim" | "cyber" => Some(Self::CyberRim),
            "matte_draft" | "matte" => Some(Self::MatteDraft),
            "none" | "dark" => Some(Self::None),
            _ => None,
        }
    }

    /// Zero-based table index matching the `repr(u8)` discriminant.
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Packed GPU/CPU lighting profile parameters for this preset.
    pub const fn profile(self) -> LightingProfile {
        match self {
            Self::Default => LightingProfile {
                fill_color_strength: [0.10, 0.16, 0.28, 1.0],
                energy: [0.20, 0.06, 1.0, 1.0],
                rim_color_boost: [0.68, 0.84, 1.0, 1.0],
                shadow_ao: [1.0, 1.0, 0.0, 0.0],
            },
            Self::StudioPbr => LightingProfile {
                fill_color_strength: [0.28, 0.44, 0.78, 1.05],
                energy: [0.17, 0.06, 1.18, 1.55],
                rim_color_boost: [0.90, 0.95, 1.0, 0.85],
                shadow_ao: [0.90, 1.35, 0.20, 1.0],
            },
            Self::CyberRim => LightingProfile {
                fill_color_strength: [0.10, 0.20, 0.58, 0.95],
                energy: [0.07, 0.03, 1.18, 1.85],
                rim_color_boost: [0.08, 0.88, 1.0, 1.80],
                shadow_ao: [1.0, 0.85, 0.28, 2.0],
            },
            Self::MatteDraft => LightingProfile {
                fill_color_strength: [0.58, 0.56, 0.52, 1.0],
                energy: [0.50, 0.20, 0.82, 0.0],
                rim_color_boost: [0.96, 0.94, 0.90, 0.0],
                shadow_ao: [0.42, 2.20, 0.08, 3.0],
            },
            Self::None => LightingProfile {
                fill_color_strength: [0.0, 0.0, 0.0, 0.0],
                energy: [0.0, 0.0, 0.0, 1.45],
                rim_color_boost: [0.0, 0.0, 0.0, 0.0],
                shadow_ao: [0.0, 1.0, 0.0, 4.0],
            },
        }
    }

    /// Fallback key-light direction when `Space3D.light_dir` is omitted.
    pub const fn default_light_dir(self) -> Option<[f32; 3]> {
        match self {
            Self::Default | Self::None => None,
            Self::StudioPbr => Some([-0.48, 0.72, 0.50]),
            Self::CyberRim => Some([-0.58, 0.58, 0.57]),
            Self::MatteDraft => Some([-0.28, 0.88, 0.39]),
        }
    }

    /// Fallback `(metallic, roughness, rim)` for children that omit those properties.
    pub const fn default_child_material(self) -> Option<(f32, f32, f32)> {
        match self {
            Self::Default | Self::None => None,
            Self::StudioPbr => Some((0.0, 0.28, 0.08)),
            Self::CyberRim => Some((0.0, 0.26, 0.72)),
            Self::MatteDraft => Some((0.0, 1.0, 0.0)),
        }
    }
}

/// GPU/CPU shared 64-byte lighting parameter block derived from [`SpatialLightingPreset`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightingProfile {
    /// `[r, g, b, strength]` for cool/warm fill bounce light.
    pub fill_color_strength: [f32; 4],
    /// `[ambient_dielectric, ambient_metallic, key_strength, spec_scale]`.
    pub energy: [f32; 4],
    /// `[r, g, b, boost]` for Fresnel grazing rim light.
    pub rim_color_boost: [f32; 4],
    /// `[shadow_strength, pcf_radius_scale, hemi_ao_strength, use_profile_linear]`.
    pub shadow_ao: [f32; 4],
}

impl LightingProfile {
    /// Flatten into 16 `f32` values matching the GPU uniform layout.
    pub const fn to_f32_array(self) -> [f32; 16] {
        [
            self.fill_color_strength[0],
            self.fill_color_strength[1],
            self.fill_color_strength[2],
            self.fill_color_strength[3],
            self.energy[0],
            self.energy[1],
            self.energy[2],
            self.energy[3],
            self.rim_color_boost[0],
            self.rim_color_boost[1],
            self.rim_color_boost[2],
            self.rim_color_boost[3],
            self.shadow_ao[0],
            self.shadow_ao[1],
            self.shadow_ao[2],
            self.shadow_ao[3],
        ]
    }
}

/// Unshadowed local point light or cone spotlight in Space3D world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialPointLight {
    /// World-space `[x, y, z]` position.
    pub position: [f32; 3],
    /// Smooth falloff radius in world-space units (`<= 0` disables the light).
    pub radius: f32,
    /// Straight sRGB `[r, g, b]` color.
    pub color: [f32; 3],
    /// Intensity multiplier (`<= 0` disables the light).
    pub intensity: f32,
    /// Normalized world-space aim direction for spotlights.
    pub direction: [f32; 3],
    /// Cosine of outer cone half-angle (`<= -1.0` for omnidirectional point light).
    pub cos_outer: f32,
    /// Cosine of inner cone half-angle (`<= -1.0` for omnidirectional point light).
    pub cos_inner: f32,
}

impl Default for SpatialPointLight {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            radius: 0.0,
            color: [1.0; 3],
            intensity: 0.0,
            direction: [0.0, 0.0, -1.0],
            cos_outer: -2.0,
            cos_inner: -2.0,
        }
    }
}

impl SpatialPointLight {
    /// Returns true when this light has positive finite radius and intensity.
    #[inline]
    pub fn is_active(self) -> bool {
        self.intensity > 0.0
            && self.radius > 0.0
            && self.intensity.is_finite()
            && self.radius.is_finite()
    }
}

/// Optional depth-of-field post-pass configuration for a `Space3D` layer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpatialDof {
    /// Max bokeh blur radius in pixels (`<= 0` disables DoF with zero GPU overhead).
    pub blur: f32,
    /// Focus depth in Space3D model units (camera distance in perspective, signed depth offset in ortho;
    /// `<= 0` in perspective defaults to the `look_at` plane).
    pub focus: f32,
    /// Half-width of the sharp in-focus band around `focus` in model units.
    pub range: f32,
}

impl SpatialDof {
    /// Returns true when depth-of-field blur is enabled.
    #[inline]
    pub fn is_active(self) -> bool {
        self.blur.is_finite() && self.blur > 0.0
    }
}

/// Lightweight atmospheric fog packed into the shared 256-byte local-lights/fog GPU uniform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialFog {
    /// Straight sRGB `[r, g, b, a]` fog tint.
    pub color: [f32; 4],
    /// Exponential-squared density (`> 0` enables exp2 fog when `far <= near`).
    pub density: f32,
    /// Linear fog start distance in camera-relative world units.
    pub near: f32,
    /// Linear fog end distance (`> near` enables linear fog).
    pub far: f32,
}

impl Default for SpatialFog {
    fn default() -> Self {
        Self {
            color: [0.0; 4],
            density: 0.0,
            near: 0.0,
            far: 0.0,
        }
    }
}

impl SpatialFog {
    /// Returns true when linear (`far > near`) or exponential-squared (`density > 0`) fog is active.
    #[inline]
    pub fn is_active(self) -> bool {
        (self.far.is_finite() && self.near.is_finite() && self.far > self.near)
            || (self.density.is_finite() && self.density > 0.0)
    }

    /// Mode discriminant matching WGSL `fog_range_mode.z`: `0 = off`, `1 = linear`, `2 = exp2`.
    #[inline]
    pub fn mode(self) -> f32 {
        if self.far.is_finite() && self.near.is_finite() && self.far > self.near {
            1.0
        } else if self.density.is_finite() && self.density > 0.0 {
            2.0
        } else {
            0.0
        }
    }
}

/// GPU/CPU shared 256-byte uniform packing up to 4 unshadowed local lights + atmospheric fog.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpatialPointLightsUniform {
    /// `[x, y, z, inv_radius_sq]` per light (`w == 0` disables).
    pub pos_radius: [[f32; 4]; 4],
    /// `[lin_r, lin_g, lin_b, intensity]` per light (`w == 0` disables).
    pub color_power: [[f32; 4]; 4],
    /// `[dir_x, dir_y, dir_z, cos_outer]` per light (`cos_outer <= -1` = omni).
    pub spot_dir_outer: [[f32; 4]; 4],
    /// `[cos_inner_0, cos_inner_1, cos_inner_2, cos_inner_3]`.
    pub spot_inner: [f32; 4],
    /// `[lin_r, lin_g, lin_b, density]`.
    pub fog_color_density: [f32; 4],
    /// `[near, far, mode (0=off,1=linear,2=exp2), ref_z]`.
    pub fog_range_mode: [f32; 4],
    /// `[clip_near, inv_clip_scale, clip_bias, inverse_distance]`.
    pub fog_depth_decode: [f32; 4],
}

impl SpatialPointLightsUniform {
    /// Pack up to four world-space lights with fog disabled.
    pub fn from_lights(lights: [SpatialPointLight; 4]) -> Self {
        Self::from_lights_and_fog(lights, SpatialFog::default(), [0.0; 4], 0.0)
    }

    /// Pack up to four world-space lights plus atmospheric fog and clip-depth decode parameters.
    pub fn from_lights_and_fog(
        lights: [SpatialPointLight; 4],
        fog: SpatialFog,
        depth_decode: [f32; 4],
        ref_z: f32,
    ) -> Self {
        let mut out = Self::default();
        for (i, light) in lights.into_iter().enumerate() {
            if light.is_active() {
                let inv_r_sq = 1.0 / (light.radius * light.radius);
                let lin = light.color.map(|c| c.clamp(0.0, 1.0).powf(2.2));
                let dlen = dot3(light.direction, light.direction).sqrt();
                let dir = if dlen.is_finite() && dlen > 1e-6 {
                    [
                        light.direction[0] / dlen,
                        light.direction[1] / dlen,
                        light.direction[2] / dlen,
                    ]
                } else {
                    [0.0, 0.0, -1.0]
                };
                out.pos_radius[i] = [
                    light.position[0],
                    light.position[1],
                    light.position[2],
                    inv_r_sq,
                ];
                out.color_power[i] = [lin[0], lin[1], lin[2], light.intensity];
                out.spot_dir_outer[i] = [dir[0], dir[1], dir[2], light.cos_outer];
                out.spot_inner[i] = light.cos_inner;
            } else {
                out.spot_dir_outer[i] = [0.0, 0.0, -1.0, -2.0];
                out.spot_inner[i] = -2.0;
            }
        }
        let fog_mode = fog.mode();
        if fog_mode > 0.5 {
            let lin = [
                fog.color[0].clamp(0.0, 1.0).powf(2.2),
                fog.color[1].clamp(0.0, 1.0).powf(2.2),
                fog.color[2].clamp(0.0, 1.0).powf(2.2),
            ];
            out.fog_color_density = [lin[0], lin[1], lin[2], fog.density.max(0.0)];
            out.fog_range_mode = [fog.near, fog.far, fog_mode, ref_z];
            out.fog_depth_decode = depth_decode;
        }
        out
    }

    /// Flatten into 64 `f32` values matching the 256-byte `@group(1) @binding(4)` WGSL layout.
    pub fn to_f32_array(self) -> [f32; 64] {
        let mut out = [0.0_f32; 64];
        for i in 0..4 {
            out[i * 4..i * 4 + 4].copy_from_slice(&self.pos_radius[i]);
            out[16 + i * 4..16 + i * 4 + 4].copy_from_slice(&self.color_power[i]);
            out[32 + i * 4..32 + i * 4 + 4].copy_from_slice(&self.spot_dir_outer[i]);
        }
        out[48..52].copy_from_slice(&self.spot_inner);
        out[52..56].copy_from_slice(&self.fog_color_density);
        out[56..60].copy_from_slice(&self.fog_range_mode);
        out[60..64].copy_from_slice(&self.fog_depth_decode);
        out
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

    /// Evaluates the surface material shading model for an RGB base color using the default profile.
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
        self.shade_rgb_with_profile(
            base,
            normal,
            light,
            view_dir,
            two_sided,
            1.0,
            SpatialLightingPreset::Default.profile(),
        )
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
        self.shade_rgb_with_profile(
            base,
            normal,
            light,
            view_dir,
            two_sided,
            shadow,
            SpatialLightingPreset::Default.profile(),
        )
    }

    /// Evaluates the surface material shading model with a directional shadow factor and [`LightingProfile`].
    #[allow(clippy::too_many_arguments)]
    pub fn shade_rgb_with_profile(
        self,
        base: [f32; 3],
        normal: [f32; 3],
        light: [f32; 3],
        view_dir: [f32; 3],
        two_sided: bool,
        shadow: f32,
        profile: LightingProfile,
    ) -> [f32; 3] {
        let shadow = shadow.clamp(0.0, 1.0);
        let nlen = dot3(normal, normal).sqrt();
        if nlen <= 1e-6 {
            return base;
        }
        let n = [normal[0] / nlen, normal[1] / nlen, normal[2] / nlen];
        let ndl = dot3(n, light);
        let lit = if two_sided { ndl.abs() } else { ndl.max(0.0) };
        let shadow_strength = profile.shadow_ao[0];
        let hemi_ao_strength = profile.shadow_ao[2];
        let ao = 1.0 - hemi_ao_strength * (-n[1]).max(0.0);
        let eff_shadow = mix(1.0, shadow, shadow_strength);
        let key_strength = profile.energy[2];
        if self.is_legacy_diffuse() && profile.shadow_ao[3] < 0.5 {
            // Mirrors `spatial_legacy_diffuse` in `spatial_pbr.wgsl`.
            let shade = (0.4 + 0.6 * lit * eff_shadow * key_strength).powf(1.0 / 2.2);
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

        let mode = profile.shadow_ao[3];
        let (key_color, sky_tint, ground_tint) = if mode < 0.5 {
            ([1.0_f32; 3], [1.0_f32; 3], [1.0_f32; 3])
        } else if mode < 1.5 {
            ([1.08, 1.01, 0.92], [0.95, 0.99, 1.08], [0.76, 0.70, 0.64])
        } else if mode < 2.5 {
            ([0.88, 0.95, 1.08], [0.65, 0.82, 1.10], [0.35, 0.40, 0.60])
        } else if mode < 3.5 {
            ([1.03, 1.00, 0.96], [1.05, 1.04, 1.00], [0.90, 0.87, 0.83])
        } else {
            ([0.0_f32; 3], [0.0_f32; 3], [0.0_f32; 3])
        };

        // Cool/warm studio fill light opposite the key light (`refl_y_sign = 1.0`).
        let fill_dir = if mode < 0.5 {
            normalize3_clamped([-light[0] * 0.85, 0.42, 0.58])
        } else {
            normalize3_clamped([-light[0] * 0.92, 0.38, 0.48])
        };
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
        let shininess = if mode < 0.5 {
            mix(mix(6.0, 48.0, smooth2), mix(16.0, 240.0, smooth2), m)
        } else {
            mix(mix(6.0, 56.0, smooth2), mix(16.0, 240.0, smooth2), m)
        };
        let spec_gate = smoothstep(0.0, 0.12, lit);
        let spec_energy = mix(0.32, 1.85, m) * smooth2;
        let direct_lit = lit * eff_shadow * key_strength;
        let spec_scale = profile.energy[3];
        let spec_lobe = ndh.powf(shininess) * spec_energy * spec_gate * eff_shadow * spec_scale;

        let amb_scalar = mix(profile.energy[0], profile.energy[1], m) * ao;
        let hemi_t = (n[1] * 0.5 + 0.5).clamp(0.0, 1.0);
        let direct_weight = mix(0.78, 0.28, m) * direct_lit;
        let fill_strength = profile.fill_color_strength[3];
        let fill_mix = if mode < 0.5 {
            mix(0.32, 0.14, m)
        } else {
            mix(0.55, 0.20, m)
        };
        let fill_scale = fill_lit * fill_mix * fill_strength * ao;
        let fill_bounce = [
            profile.fill_color_strength[0] * fill_scale,
            profile.fill_color_strength[1] * fill_scale,
            profile.fill_color_strength[2] * fill_scale,
        ];

        let env_scale = m * (0.20 + 0.65 * smoothness);
        let env_sky = if env_scale > 0.001 {
            let refl_y = (2.0 * ndv * n[1] - v[1]).clamp(-1.0, 1.0);
            let oh = 1.0 - refl_y.abs();
            let horizon = oh * oh * oh;
            let env_t = smoothstep(-0.3, 0.85, refl_y);
            [
                mix(ground_tint[0] * 0.18, sky_tint[0] * 0.78, env_t)
                    + sky_tint[0] * (0.08 * horizon),
                mix(ground_tint[1] * 0.18, sky_tint[1] * 0.78, env_t)
                    + sky_tint[1] * (0.08 * horizon),
                mix(ground_tint[2] * 0.18, sky_tint[2] * 0.78, env_t)
                    + sky_tint[2] * (0.08 * horizon),
            ]
        } else {
            [0.0; 3]
        };

        let rim = self.rim.clamp(0.0, 2.0);
        let one_minus_ndv = (1.0 - ndv).clamp(0.0, 1.0);
        let (fresnel, rim_mix) = if mode < 0.5 {
            let omv2 = one_minus_ndv * one_minus_ndv;
            let up_mask = smoothstep(-0.15, 0.55, n[1]);
            let ndl_rim = if two_sided { ndl.abs() } else { ndl };
            let light_mask = smoothstep(-0.35, 0.50, ndl_rim);
            let rim_mask = up_mask * light_mask * mix(0.20, 1.0, eff_shadow);
            (omv2 * omv2 * rim * profile.rim_color_boost[3] * rim_mask, 0.45_f32)
        } else if mode < 2.5 {
            let rim_dir = normalize3_clamped([-light[0] * 0.90, 0.62, -0.25]);
            let ndr = dot3(n, rim_dir);
            let rim_nd = if two_sided { ndr.abs() } else { ndr.max(0.0) };
            let up_mask = smoothstep(0.0, 0.35, n[1]);
            let key_sign = if light[0] >= 0.0 { 1.0 } else { -1.0 };
            let side_mask = smoothstep(0.12, 0.48, -n[0] * key_sign);
            let rim_dir_mask = smoothstep(0.15, 0.70, rim_nd) * side_mask;
            let rim_exp = if mode > 1.5 { 2.8 } else { 3.2 };
            let edge = one_minus_ndv.powf(rim_exp) * smoothstep(0.58, 0.88, one_minus_ndv);
            let rmix = if mode > 1.5 { 0.12 } else { 0.45 };
            (edge * rim * profile.rim_color_boost[3] * up_mask * rim_dir_mask, rmix)
        } else {
            (0.0, 0.45)
        };
        let rim_base = [
            profile.rim_color_boost[0].clamp(0.0, 1.0).powf(2.2),
            profile.rim_color_boost[1].clamp(0.0, 1.0).powf(2.2),
            profile.rim_color_boost[2].clamp(0.0, 1.0).powf(2.2),
        ];
        let emissive_scale = self.emissive.clamp(0.0, 3.0) * 1.25;

        std::array::from_fn(|i| {
            let f0 = mix(0.04, base_lin[i] * 0.88 + 0.12, m);
            let spec_fresnel = f0 + (1.0 - f0) * schlick;
            let amb_rgb = mix(ground_tint[i], sky_tint[i], hemi_t) * amb_scalar;
            // Mirrors `spatial_rim_tint(base_lin, rim_mix)` in `spatial_pbr.wgsl`.
            let rim_tint = mix(rim_base[i], (base_lin[i] * 1.15).min(1.0), rim_mix);
            let linear = base_lin[i] * (amb_rgb + key_color[i] * direct_weight)
                + base_lin[i] * fill_bounce[i]
                + spec_fresnel * spec_lobe * key_color[i]
                + base_lin[i] * env_sky[i] * env_scale
                + rim_tint * fresnel
                + base_lin[i] * emissive_scale;
            // Mirrors `spatial_tonemap_srgb` in `spatial_pbr.wgsl`.
            let mapped = (linear / (1.0 + 0.22 * linear.max(0.0))).clamp(0.0, 1.0);
            let gamma = mapped.powf(1.0 / 2.2);
            (gamma * 255.0).floor() / 255.0
        })
    }

    /// Lightweight Schlick Fresnel edge opacity boost for translucent, smooth, non-metallic glass.
    ///
    /// Mirrors `spatial_glass_alpha` in `spatial_pbr.wgsl`.
    pub fn glass_edge_alpha(
        self,
        base_a: f32,
        normal: [f32; 3],
        view_dir: [f32; 3],
        two_sided: bool,
    ) -> f32 {
        if base_a >= 0.99 || self.roughness >= 0.35 || self.metallic >= 0.1 {
            return base_a;
        }
        let nlen = dot3(normal, normal).sqrt();
        let vlen = dot3(view_dir, view_dir).sqrt();
        if nlen <= 1e-6 || vlen <= 1e-6 {
            return base_a;
        }
        let n = [normal[0] / nlen, normal[1] / nlen, normal[2] / nlen];
        let v = [view_dir[0] / vlen, view_dir[1] / vlen, view_dir[2] / vlen];
        let ndv_raw = dot3(n, v);
        let ndv = if two_sided {
            ndv_raw.abs()
        } else {
            ndv_raw.max(0.0)
        };
        let omv = (1.0 - ndv).clamp(0.0, 1.0);
        let omv2 = omv * omv;
        let fresnel = 0.04 + 0.96 * (omv2 * omv2 * omv);
        (base_a + fresnel * (1.0 - base_a) * 0.65).clamp(0.0, 1.0)
    }

    /// Evaluates up to four unshadowed local point/spot lights in linear RGB space.
    ///
    /// Mirrors `spatial_eval_point_lights` in `spatial_pbr.wgsl`. Returns `[0.0; 3]`
    /// with zero overhead when all lights have `intensity <= 0.0` or `radius <= 0.0`.
    pub fn eval_point_lights_linear(
        self,
        base_lin: [f32; 3],
        world_pos: [f32; 3],
        world_normal: [f32; 3],
        world_view_dir: [f32; 3],
        two_sided: bool,
        profile: LightingProfile,
        lights: SpatialPointLightsUniform,
    ) -> [f32; 3] {
        if lights.color_power.iter().all(|cp| cp[3] <= 0.0) {
            return [0.0; 3];
        }
        let nlen = dot3(world_normal, world_normal).sqrt();
        if nlen <= 1e-6 {
            return [0.0; 3];
        }
        let n = [
            world_normal[0] / nlen,
            world_normal[1] / nlen,
            world_normal[2] / nlen,
        ];
        let v = normalize3_clamped(world_view_dir);
        let m = self.metallic.clamp(0.0, 1.0);
        let r = self.roughness.clamp(0.04, 1.0);
        let smoothness = 1.0 - r;
        let smooth2 = smoothness * smoothness;
        let mode = profile.shadow_ao[3];
        let shininess = if mode < 0.5 {
            mix(mix(6.0, 48.0, smooth2), mix(16.0, 240.0, smooth2), m)
        } else {
            mix(mix(6.0, 56.0, smooth2), mix(16.0, 240.0, smooth2), m)
        };
        let spec_energy = mix(0.32, 1.85, m) * smooth2 * profile.energy[3];
        let diff_scale = mix(0.78, 0.28, m);

        let mut total = [0.0_f32; 3];
        for idx in 0..4 {
            let pr = lights.pos_radius[idx];
            let cp = lights.color_power[idx];
            if cp[3] <= 0.0 || pr[3] <= 0.0 {
                continue;
            }
            let to_l = [
                pr[0] - world_pos[0],
                pr[1] - world_pos[1],
                pr[2] - world_pos[2],
            ];
            let dist_sq = dot3(to_l, to_l);
            let w = (1.0 - dist_sq * pr[3]).clamp(0.0, 1.0);
            if w <= 0.0 {
                continue;
            }
            let inv_d = 1.0 / dist_sq.sqrt().max(1e-6);
            let l = [to_l[0] * inv_d, to_l[1] * inv_d, to_l[2] * inv_d];
            let spot_dir = lights.spot_dir_outer[idx];
            let cos_outer = spot_dir[3];
            let mut spot = 1.0_f32;
            if cos_outer > -1.0 {
                let cos_inner = lights.spot_inner[idx].max(cos_outer + 1e-4);
                let to_frag = [-l[0], -l[1], -l[2]];
                let cos_theta = dot3(to_frag, [spot_dir[0], spot_dir[1], spot_dir[2]]);
                spot = smoothstep(cos_outer, cos_inner, cos_theta);
                if spot <= 0.0 {
                    continue;
                }
            }
            let atten = ((w * w) / (1.0 + dist_sq * pr[3] * 2.0)) * cp[3] * spot;
            let ndl = dot3(n, l);
            let lit = if two_sided { ndl.abs() } else { ndl.max(0.0) };
            let h = normalize3_clamped([l[0] + v[0], l[1] + v[1], l[2] + v[2]]);
            let ndh_raw = dot3(n, h);
            let ndh = if two_sided {
                ndh_raw.abs()
            } else {
                ndh_raw.max(0.0)
            };
            let omh = (1.0 - ndh).clamp(0.0, 1.0);
            let omh2 = omh * omh;
            let schlick = omh2 * omh2 * omh;
            let spec_gate = smoothstep(0.0, 0.12, lit);
            let spec_lobe = ndh.powf(shininess) * spec_energy * spec_gate;
            let diff_w = diff_scale * lit;
            for i in 0..3 {
                let lc = cp[i] * atten;
                let f0 = mix(0.04, base_lin[i] * 0.88 + 0.12, m);
                let spec_fresnel = f0 + (1.0 - f0) * schlick;
                total[i] += base_lin[i] * (lc * diff_w) + spec_fresnel * (spec_lobe * lc);
            }
        }
        total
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
    /// Named lighting preset applied to all shaded surfaces in this space.
    pub lighting: SpatialLightingPreset,
    /// Up to four optional unshadowed local point/spot lights in Space3D world space.
    pub point_lights: [SpatialPointLight; 4],
    /// Optional lightweight atmospheric fog packed with local lights.
    pub fog: SpatialFog,
    /// Optional depth-of-field post-pass configuration.
    pub dof: SpatialDof,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_lights_uniform_is_256_bytes_and_packs_active_lights_and_fog() {
        assert_eq!(std::mem::size_of::<SpatialPointLightsUniform>(), 256);
        assert_eq!(std::mem::size_of::<LightingProfile>(), 64);

        let inactive = SpatialPointLight::default();
        let active = SpatialPointLight {
            position: [1.0, 2.0, 3.0],
            radius: 10.0,
            color: [1.0, 0.5, 0.0],
            intensity: 2.5,
            direction: [0.0, -3.0, -4.0],
            cos_outer: 0.7,
            cos_inner: 0.9,
        };
        let fog = SpatialFog {
            color: [0.2, 0.4, 0.8, 1.0],
            density: 0.05,
            near: 100.0,
            far: 500.0,
        };
        let packed = SpatialPointLightsUniform::from_lights_and_fog(
            [active, inactive, inactive, inactive],
            fog,
            [10.0, 0.5, 0.05, 0.001],
            1000.0,
        );
        assert_eq!(packed.pos_radius[0], [1.0, 2.0, 3.0, 0.01]);
        assert!((packed.color_power[0][0] - 1.0).abs() < 1e-6);
        assert!(packed.color_power[0][1] < 0.5 && packed.color_power[0][1] > 0.0);
        assert_eq!(packed.color_power[0][2], 0.0);
        assert_eq!(packed.color_power[0][3], 2.5);
        assert!((packed.spot_dir_outer[0][1] + 0.6).abs() < 1e-5);
        assert!((packed.spot_dir_outer[0][2] + 0.8).abs() < 1e-5);
        assert_eq!(packed.spot_dir_outer[0][3], 0.7);
        assert_eq!(packed.spot_inner[0], 0.9);
        assert_eq!(packed.pos_radius[1], [0.0; 4]);
        assert_eq!(packed.color_power[1], [0.0; 4]);
        assert_eq!(packed.spot_dir_outer[1][3], -2.0);
        assert_eq!(packed.fog_range_mode, [100.0, 500.0, 1.0, 1000.0]);
        assert_eq!(packed.fog_depth_decode, [10.0, 0.5, 0.05, 0.001]);
    }

    #[test]
    fn glass_edge_alpha_boosts_only_translucent_smooth_dielectrics() {
        let glass = SpatialMaterial {
            metallic: 0.0,
            roughness: 0.1,
            ..Default::default()
        };
        let center_a = glass.glass_edge_alpha(0.3, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], false);
        let edge_a = glass.glass_edge_alpha(0.3, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], false);
        assert!(edge_a > center_a + 0.35);
        assert_eq!(glass.glass_edge_alpha(1.0, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], false), 1.0);

        let rough = SpatialMaterial {
            roughness: 0.8,
            ..glass
        };
        assert_eq!(rough.glass_edge_alpha(0.3, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], false), 0.3);

        let metal = SpatialMaterial {
            metallic: 0.5,
            ..glass
        };
        assert_eq!(metal.glass_edge_alpha(0.3, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], false), 0.3);
    }

    #[test]
    fn point_lights_attenuate_smoothly_and_zero_out_when_disabled() {
        let mat = SpatialMaterial {
            metallic: 0.0,
            roughness: 0.4,
            ..Default::default()
        };
        let profile = SpatialLightingPreset::StudioPbr.profile();
        let zero = SpatialPointLightsUniform::default();
        assert_eq!(
            mat.eval_point_lights_linear(
                [0.5; 3],
                [0.0; 3],
                [0.0, 0.0, 1.0],
                [0.0, 0.0, 1.0],
                false,
                profile,
                zero,
            ),
            [0.0; 3]
        );

        let light = SpatialPointLight {
            position: [0.0, 0.0, 2.0],
            radius: 5.0,
            color: [1.0, 0.6, 0.2],
            intensity: 2.0,
            ..Default::default()
        };
        let packed = SpatialPointLightsUniform::from_lights([
            light,
            SpatialPointLight::default(),
            SpatialPointLight::default(),
            SpatialPointLight::default(),
        ]);
        let near = mat.eval_point_lights_linear(
            [0.5; 3],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            false,
            profile,
            packed,
        );
        let far = mat.eval_point_lights_linear(
            [0.5; 3],
            [0.0, 0.0, -4.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            false,
            profile,
            packed,
        );
        assert!(near[0] > near[1] && near[1] > near[2] && near[2] > 0.0);
        assert_eq!(far, [0.0; 3]);
    }

    #[test]
    fn spotlight_cone_attenuates_inside_penumbra_and_outside_outer() {
        let mat = SpatialMaterial {
            metallic: 0.0,
            roughness: 0.5,
            ..Default::default()
        };
        let profile = SpatialLightingPreset::StudioPbr.profile();
        let outer = 45.0_f32.to_radians().cos();
        let inner = 20.0_f32.to_radians().cos();
        let spot = SpatialPointLight {
            position: [0.0, 0.0, 4.0],
            radius: 20.0,
            color: [1.0, 1.0, 1.0],
            intensity: 2.0,
            direction: [0.0, 0.0, -1.0],
            cos_outer: outer,
            cos_inner: inner,
        };
        let packed = SpatialPointLightsUniform::from_lights([
            spot,
            SpatialPointLight::default(),
            SpatialPointLight::default(),
            SpatialPointLight::default(),
        ]);
        let center = mat.eval_point_lights_linear(
            [0.5; 3],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            false,
            profile,
            packed,
        );
        // ~32 degrees off-axis (inside penumbra between 20 and 45 deg)
        let penumbra = mat.eval_point_lights_linear(
            [0.5; 3],
            [2.5, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            false,
            profile,
            packed,
        );
        // > 60 degrees off-axis (outside 45 deg outer cone)
        let outside = mat.eval_point_lights_linear(
            [0.5; 3],
            [8.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            false,
            profile,
            packed,
        );
        assert!(center[0] > penumbra[0] && penumbra[0] > 0.0);
        assert_eq!(outside, [0.0; 3]);
    }
}
