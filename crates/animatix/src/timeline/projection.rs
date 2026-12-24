//! Local model coordinates owned by spatial entities, sampled at the requested time.
use super::{
    Diagnostic, DiagnosticCode, DiagnosticPhase, Easing, EntityId, Environment, Interpolate,
    PropertyTrack, Timeline, Value,
};
use crate::ast::{Expr, Property};
use animatix_core::spatial::{Domain, SpatialRole, role_for_type};
use std::borrow::Cow;
mod assignment;
mod authoring;
pub(super) use authoring::{face_size, face_slots, register};
mod contact;
mod math;
mod model;
mod plot;
mod procedural;
mod queries;
pub use queries::{SpatialActorBox, SpatialRenderPathInfo};
mod render;
pub(super) use render::SpatialRasterCache;
mod sample;
use sample::{ModelSample, ModelTrack};
mod sampler;
mod surface;
mod timeline;
mod tube;
mod view;
use kurbo::Affine;
use math::{Camera, Pose, V3, add, sub};
use view::{ISO, view_value};

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
enum Kind {
    Space,
    Group,
    Box,
    Sphere,
    Plane,
    Line,
    Arrow,
    Curve,
    HeightField,
    Cylinder,
    Tube,
    Anchor,
    Mesh,
    Torus,
    Extrude,
    Lathe,
    Boolean,
}

impl Kind {
    fn has_faces(self) -> bool {
        matches!(self, Self::Box | Self::Cylinder)
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct ProjectedGeometry {
    kind: Kind,
    xyz: PropertyTrack<[f32; 3]>,
    angles: PropertyTrack<[f32; 3]>,
    dimensions: PropertyTrack<[f32; 3]>,
    radius: PropertyTrack<f32>,
    azimuth_deg: PropertyTrack<f32>,
    pitch_deg: PropertyTrack<f32>,
    mount: String,
    double_sided: bool,
    flat: bool,
    #[cfg_attr(feature = "serde", serde(default))]
    light: Option<Box<PropertyTrack<[f32; 3]>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    lighting: u8,
    #[cfg_attr(feature = "serde", serde(default))]
    section: Option<Box<SectionTracks>>,
    #[cfg_attr(feature = "serde", serde(default))]
    path: Option<plot::ModelPath>,
    #[cfg_attr(feature = "serde", serde(default))]
    surface: Option<Box<surface::SurfacePlot>>,
    #[cfg_attr(feature = "serde", serde(default))]
    tube: Option<Box<tube::Tube>>,
    #[cfg_attr(feature = "serde", serde(default))]
    height: Option<Box<PropertyTrack<f32>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    top_radius: Option<Box<PropertyTrack<f32>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    tube_radius: Option<Box<PropertyTrack<f32>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    segments: Option<Box<PropertyTrack<f32>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    depth: Option<Box<PropertyTrack<f32>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    bevel: Option<Box<PropertyTrack<f32>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    sweep_deg: Option<Box<PropertyTrack<f32>>>,
    #[cfg_attr(feature = "serde", serde(skip))]
    mesh: Option<Box<model::MeshInstance>>,
    // Retain the original angle track so existing serialized spaces load unchanged.
    #[cfg_attr(feature = "serde", serde(default))]
    inverse_distance: Option<Box<PropertyTrack<f32>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    look_at: Option<Box<PropertyTrack<[f32; 3]>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    viewport_size: Option<Box<PropertyTrack<[f32; 2]>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    clip_viewport: bool,
    #[cfg_attr(feature = "serde", serde(default))]
    shadows: Option<Box<PropertyTrack<bool>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    shadow_bias: Option<Box<PropertyTrack<f32>>>,
    #[cfg_attr(feature = "serde", serde(default))]
    point_lights: Option<Box<[PointLightTracks; 2]>>,
    #[cfg_attr(feature = "serde", serde(default))]
    material: Option<Box<MaterialTracks>>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
struct PointLightTracks {
    position: PropertyTrack<[f32; 3]>,
    color: PropertyTrack<[f32; 3]>,
    radius: PropertyTrack<f32>,
    intensity: PropertyTrack<f32>,
}

impl PointLightTracks {
    fn new() -> Self {
        Self {
            position: track([0.0; 3]),
            color: track([1.0; 3]),
            radius: track(0.0),
            intensity: track(0.0),
        }
    }

    fn evaluate(&self, t: u64) -> crate::scene::SpatialPointLight {
        crate::scene::SpatialPointLight {
            position: self.position.evaluate(t),
            color: self.color.evaluate(t),
            radius: self.radius.evaluate(t).max(0.0),
            intensity: self.intensity.evaluate(t).max(0.0),
        }
    }

    fn animated(&self) -> bool {
        self.position.keyframes.len() > 1
            || self.color.keyframes.len() > 1
            || self.radius.keyframes.len() > 1
            || self.intensity.keyframes.len() > 1
    }

    fn freeze(&mut self, t: u64) {
        self.position = track(self.position.evaluate(t));
        self.color = track(self.color.evaluate(t));
        self.radius = track(self.radius.evaluate(t));
        self.intensity = track(self.intensity.evaluate(t));
    }

    fn latest(&self) -> Option<u64> {
        [
            self.position.last_keyframe_time(),
            self.color.last_keyframe_time(),
            self.radius.last_keyframe_time(),
            self.intensity.last_keyframe_time(),
        ]
        .into_iter()
        .flatten()
        .max()
    }
}

const DEFAULT_SHADOW_BIAS: f32 = 0.0015;
const LEGACY_LIGHT_DIR: [f64; 3] = [-0.45, 0.6, 0.85];
pub(super) const AUTH_METALLIC: u8 = 1 << 0;
pub(super) const AUTH_ROUGHNESS: u8 = 1 << 1;
pub(super) const AUTH_RIM: u8 = 1 << 2;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
struct MaterialTracks {
    metallic: PropertyTrack<f32>,
    roughness: PropertyTrack<f32>,
    rim: PropertyTrack<f32>,
    #[cfg_attr(feature = "serde", serde(default = "default_zero_track"))]
    emissive: PropertyTrack<f32>,
    #[cfg_attr(feature = "serde", serde(default))]
    pattern: u8,
    #[cfg_attr(feature = "serde", serde(default))]
    pattern_keys: Vec<(u64, u8)>,
    #[cfg_attr(feature = "serde", serde(default = "default_zero_track"))]
    pattern_phase: PropertyTrack<f32>,
    #[cfg_attr(feature = "serde", serde(default = "default_zero_track"))]
    taper: PropertyTrack<f32>,
    #[cfg_attr(feature = "serde", serde(default))]
    authored: u8,
}

#[cfg(feature = "serde")]
fn default_zero_track() -> PropertyTrack<f32> {
    track(0.0)
}

impl MaterialTracks {
    fn new() -> Self {
        Self {
            metallic: track(0.0),
            roughness: track(1.0),
            rim: track(0.0),
            emissive: track(0.0),
            pattern: 0,
            pattern_keys: Vec::new(),
            pattern_phase: track(0.0),
            taper: track(0.0),
            authored: 0,
        }
    }

    fn spatial_pattern_at(&self, time: u64) -> crate::scene::SpatialPattern {
        let code = self
            .pattern_keys
            .iter()
            .rev()
            .find(|(k, _)| *k <= time)
            .map(|(_, p)| *p)
            .unwrap_or(self.pattern);
        match code {
            1 => crate::scene::SpatialPattern::Brushed,
            2 => crate::scene::SpatialPattern::Grain,
            3 => crate::scene::SpatialPattern::Grid,
            4 => crate::scene::SpatialPattern::Marble,
            5 => crate::scene::SpatialPattern::Trail,
            6 => crate::scene::SpatialPattern::Dashed,
            7 => crate::scene::SpatialPattern::Pulse,
            8 => crate::scene::SpatialPattern::Star,
            9 => crate::scene::SpatialPattern::Magma,
            _ => crate::scene::SpatialPattern::None,
        }
    }

    fn animated(&self) -> bool {
        self.metallic.keyframes.len() > 1
            || self.roughness.keyframes.len() > 1
            || self.rim.keyframes.len() > 1
            || self.emissive.keyframes.len() > 1
            || self.pattern_phase.keyframes.len() > 1
            || self.taper.keyframes.len() > 1
            || self.pattern_keys.len() > 1
            || self.pattern_keys.first().is_some_and(|(t, _)| *t > 0)
    }

    fn freeze(&mut self, t: u64) {
        self.metallic = track(self.metallic.evaluate(t));
        self.roughness = track(self.roughness.evaluate(t));
        self.rim = track(self.rim.evaluate(t));
        self.emissive = track(self.emissive.evaluate(t));
        self.pattern_phase = track(self.pattern_phase.evaluate(t));
        self.taper = track(self.taper.evaluate(t));
        self.pattern = self.spatial_pattern_at(t) as u8;
        self.pattern_keys.clear();
        // Preserve `self.authored` so preset material inheritance remains accurate after freeze.
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
struct SectionTracks {
    normal: PropertyTrack<[f32; 3]>,
    offset: PropertyTrack<f32>,
}

impl Interpolate for [f32; 3] {
    fn interpolate(&self, b: &Self, t: f32) -> Self {
        std::array::from_fn(|i| self[i] + (b[i] - self[i]) * t)
    }
}
fn track<T: Interpolate>(v: T) -> PropertyTrack<T> {
    PropertyTrack::new(v)
}
fn write<T: Interpolate>(track: &mut PropertyTrack<T>, v: T, start: u64, end: u64, easing: Easing) {
    let seed = if start < end {
        start
    } else {
        start.saturating_sub(1)
    };
    let initial = track.evaluate(seed);
    track.split_off_after(seed);
    if seed != end && !track.keyframes.contains_key(&seed) {
        if track.keyframes.is_empty() && seed > 0 {
            track.add_keyframe(0, track.default_value.clone(), Easing::Linear);
        }
        track.add_keyframe(seed, initial, Easing::Linear);
    }
    track.add_keyframe(end, v, easing);
}
fn write_stepped<T: Interpolate>(track: &mut PropertyTrack<T>, v: T, start: u64, end: u64) {
    let seed = if start < end {
        start
    } else {
        start.saturating_sub(1)
    };
    let initial = track.evaluate(seed);
    track.split_off_after(seed);
    if end > 0 {
        if track.keyframes.is_empty() && seed > 0 {
            track.add_keyframe(0, track.default_value.clone(), Easing::Linear);
        }
        let hold_at = end.saturating_sub(1);
        if !track.keyframes.contains_key(&hold_at) {
            track.add_keyframe(hold_at, initial, Easing::Linear);
        }
    }
    track.add_keyframe(end, v, Easing::Linear);
}
fn error(label: &str, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(DiagnosticCode::InvalidPropertyValue, DiagnosticPhase::Build, message.into())
        .with_subject(label)
}
fn spatial_key(n: &str) -> bool {
    matches!(
        n,
        "xyz"
            | "rotate_deg"
            | "view"
            | "view.azimuth_deg"
            | "view.pitch_deg"
            | "view.distance"
            | "mount"
            | "double_sided"
            | "shade"
            | "metallic"
            | "roughness"
            | "rim"
            | "emissive"
            | "surface_pattern"
            | "pattern_phase"
            | "taper"
            | "light_dir"
            | "lighting"
            | "shadows"
            | "shadow_bias"
            | "point_light_1_pos"
            | "point_light_1_color"
            | "point_light_1_radius"
            | "point_light_1_intensity"
            | "point_light_2_pos"
            | "point_light_2_color"
            | "point_light_2_radius"
            | "point_light_2_intensity"
            | "look_at"
            | "clip_viewport"
            | "radius"
            | "top_radius"
            | "tube_radius"
            | "segments"
            | "depth"
            | "bevel"
            | "sweep_deg"
            | "section_normal"
            | "section_offset"
    )
}
pub(super) fn ordinary_props<'a>(
    ty: &str,
    p: &'a [Property],
    spatial: bool,
) -> Cow<'a, [Property]> {
    if spatial {
        let plot = role_for_type(ty);
        Cow::Owned(
            p.iter()
                .filter(|p| {
                    !(spatial_key(&p.name)
                        || matches!(plot, SpatialRole::Box | SpatialRole::Space)
                            && p.name == "size"
                        || plot == SpatialRole::Cylinder && p.name == "height"
                        || plot == SpatialRole::Mesh && model::declaration_property(&p.name)
                        || plot::model_path_property(plot, &p.name)
                        || plot == SpatialRole::HeightField
                            && animatix_core::spatial::is_surface_plot_prop(&p.name))
                })
                .cloned()
                .collect(),
        )
    } else {
        Cow::Borrowed(p)
    }
}
fn positive_length(v: f64) -> bool {
    (v as f32).is_finite() && (v as f32) > 0.
}

fn finite_f32(v: f64) -> bool {
    (v as f32).is_finite()
}

fn valid_radius(kind: Kind, radius: f64) -> bool {
    matches!(kind, Kind::Sphere | Kind::Cylinder | Kind::Tube | Kind::Torus)
        && positive_length(radius)
        && (kind != Kind::Cylinder || positive_length(2. * radius))
}

fn owns_dimension(kind: Kind, name: &str) -> bool {
    matches!((kind, name), (Kind::Box | Kind::Space, "size") | (Kind::Cylinder, "height"))
}

fn cylinder_extent(pose: Pose, radius: f64, half_height: f64, v: V3) -> f64 {
    radius * math::dot(v, pose.u).hypot(math::dot(v, pose.v))
        + half_height * math::dot(v, pose.n).abs()
}

impl ProjectedGeometry {
    pub(super) fn has_faces(&self) -> bool {
        self.kind.has_faces()
    }

    pub(super) fn face_dimensions(&self, t: u64) -> Option<[f64; 3]> {
        match self.kind {
            Kind::Box => Some(self.dimensions.evaluate(t).map(f64::from)),
            Kind::Cylinder => {
                let d = 2. * f64::from(self.radius.evaluate(t));
                Some([d, d, f64::from(self.height.as_ref()?.evaluate(t))])
            },
            _ => None,
        }
    }

    pub(super) fn taper_at(
        &self,
        t: u64,
        overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    ) -> f64 {
        if let Some(Value::Num(v)) = overrides.and_then(|m| m.get("taper"))
            && v.is_finite()
        {
            return v.clamp(0.0, 1.0);
        }
        self.material
            .as_ref()
            .map_or(0.0, |m| f64::from(m.taper.evaluate(t).clamp(0.0, 1.0)))
    }

    pub(super) fn is_space(&self) -> bool {
        self.kind == Kind::Space
    }

    pub(super) fn has_model_sampler(&self) -> bool {
        matches!(self.kind, Kind::Curve | Kind::HeightField | Kind::Tube)
    }
    pub(super) fn animated(&self) -> bool {
        if self.path.as_ref().is_some_and(|path| path.animated())
            || self.surface.as_ref().is_some_and(|surface| surface.animated())
            || self.tube.as_ref().is_some_and(|tube| tube.animated())
        {
            return true;
        }
        self.xyz.keyframes.len() > 1
            || self.angles.keyframes.len() > 1
            || self.dimensions.keyframes.len() > 1
            || self.radius.keyframes.len() > 1
            || self.height.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.top_radius.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.tube_radius.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.segments.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.depth.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.bevel.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.sweep_deg.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.azimuth_deg.keyframes.len() > 1
            || self.pitch_deg.keyframes.len() > 1
            || self.inverse_distance.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.look_at.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.viewport_size.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.light.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.shadows.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.shadow_bias.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self
                .point_lights
                .as_ref()
                .is_some_and(|lights| lights[0].animated() || lights[1].animated())
            || self.section.as_ref().is_some_and(|section| {
                section.offset.keyframes.len() > 1 || section.normal.keyframes.len() > 1
            })
            || self.material.as_ref().is_some_and(|m| m.animated())
    }
    pub(super) fn freeze(&mut self, t: u64) {
        if let Some(path) = &mut self.path {
            path.freeze(t);
        }
        if let Some(surface) = &mut self.surface {
            surface.freeze(t);
        }
        if let Some(tube) = &mut self.tube {
            tube.freeze(t);
        }
        self.xyz = track(self.xyz.evaluate(t));
        self.angles = track(self.angles.evaluate(t));
        self.dimensions = track(self.dimensions.evaluate(t));
        self.radius = track(self.radius.evaluate(t));
        if let Some(height) = &mut self.height {
            **height = track(height.evaluate(t));
        }
        if let Some(top_radius) = &mut self.top_radius {
            **top_radius = track(top_radius.evaluate(t));
        }
        if let Some(tube_radius) = &mut self.tube_radius {
            **tube_radius = track(tube_radius.evaluate(t));
        }
        if let Some(segments) = &mut self.segments {
            **segments = track(segments.evaluate(t));
        }
        if let Some(depth) = &mut self.depth {
            **depth = track(depth.evaluate(t));
        }
        if let Some(bevel) = &mut self.bevel {
            **bevel = track(bevel.evaluate(t));
        }
        if let Some(sweep_deg) = &mut self.sweep_deg {
            **sweep_deg = track(sweep_deg.evaluate(t));
        }
        self.azimuth_deg = track(self.azimuth_deg.evaluate(t));
        self.pitch_deg = track(self.pitch_deg.evaluate(t));
        if let Some(distance) = &mut self.inverse_distance {
            **distance = track(distance.evaluate(t));
        }
        if let Some(look_at) = &mut self.look_at {
            **look_at = track(look_at.evaluate(t));
        }
        if let Some(viewport_size) = &mut self.viewport_size {
            **viewport_size = track(viewport_size.evaluate(t));
        }
        if let Some(light) = &mut self.light {
            **light = track(light.evaluate(t));
        }
        if let Some(shadows) = &mut self.shadows {
            **shadows = track(shadows.evaluate(t));
        }
        if let Some(shadow_bias) = &mut self.shadow_bias {
            **shadow_bias = track(shadow_bias.evaluate(t));
        }
        if let Some(point_lights) = &mut self.point_lights {
            point_lights[0].freeze(t);
            point_lights[1].freeze(t);
        }
        if let Some(section) = &mut self.section {
            section.normal = track(section.normal.evaluate(t));
            section.offset = track(section.offset.evaluate(t));
        }
        if let Some(material) = &mut self.material {
            material.freeze(t);
        }
    }
    pub(super) fn lighting_preset(&self) -> crate::scene::SpatialLightingPreset {
        match self.lighting {
            1 => crate::scene::SpatialLightingPreset::StudioPbr,
            2 => crate::scene::SpatialLightingPreset::CyberRim,
            3 => crate::scene::SpatialLightingPreset::MatteDraft,
            _ => crate::scene::SpatialLightingPreset::Default,
        }
    }
    fn fallback_light_dir(&self) -> [f32; 3] {
        let raw = self
            .lighting_preset()
            .default_light_dir()
            .map_or(LEGACY_LIGHT_DIR, |d| d.map(f64::from));
        math::unit(raw).map(|v| v as f32)
    }
    fn track(&self, n: &str) -> Option<ModelTrack<'_>> {
        match n {
            "xyz" if self.kind != Kind::Space => Some(ModelTrack::Vec3(&self.xyz)),
            "rotate_deg" if self.kind != Kind::Space => Some(ModelTrack::Vec3(&self.angles)),
            "size" if self.kind == Kind::Box => Some(ModelTrack::Vec3(&self.dimensions)),
            "size" if self.kind == Kind::Space => {
                self.viewport_size.as_deref().map(ModelTrack::Vec2)
            },
            "view" if self.kind == Kind::Space => Some(ModelTrack::View(
                &self.azimuth_deg,
                &self.pitch_deg,
                self.inverse_distance.as_deref(),
            )),
            "view.azimuth_deg" if self.kind == Kind::Space => {
                Some(ModelTrack::Scalar(&self.azimuth_deg))
            },
            "view.pitch_deg" if self.kind == Kind::Space => {
                Some(ModelTrack::Scalar(&self.pitch_deg))
            },
            "view.distance" if self.kind == Kind::Space => {
                Some(ModelTrack::ViewDistance(self.inverse_distance.as_deref()))
            },
            "look_at" if self.kind == Kind::Space => self.look_at.as_deref().map(ModelTrack::Vec3),
            "light_dir" if self.kind == Kind::Space => self.light.as_deref().map(ModelTrack::Vec3),
            "shadows" if self.kind == Kind::Space => self.shadows.as_deref().map(ModelTrack::Bool),
            "shadow_bias" if self.kind == Kind::Space => {
                self.shadow_bias.as_deref().map(ModelTrack::Scalar)
            },
            "point_light_1_pos" if self.kind == Kind::Space => {
                Some(ModelTrack::Vec3(&self.point_lights.as_ref()?[0].position))
            },
            "point_light_1_color" if self.kind == Kind::Space => {
                Some(ModelTrack::Vec3(&self.point_lights.as_ref()?[0].color))
            },
            "point_light_1_radius" if self.kind == Kind::Space => {
                Some(ModelTrack::Scalar(&self.point_lights.as_ref()?[0].radius))
            },
            "point_light_1_intensity" if self.kind == Kind::Space => {
                Some(ModelTrack::Scalar(&self.point_lights.as_ref()?[0].intensity))
            },
            "point_light_2_pos" if self.kind == Kind::Space => {
                Some(ModelTrack::Vec3(&self.point_lights.as_ref()?[1].position))
            },
            "point_light_2_color" if self.kind == Kind::Space => {
                Some(ModelTrack::Vec3(&self.point_lights.as_ref()?[1].color))
            },
            "point_light_2_radius" if self.kind == Kind::Space => {
                Some(ModelTrack::Scalar(&self.point_lights.as_ref()?[1].radius))
            },
            "point_light_2_intensity" if self.kind == Kind::Space => {
                Some(ModelTrack::Scalar(&self.point_lights.as_ref()?[1].intensity))
            },
            "section_normal" if matches!(self.kind, Kind::Space | Kind::Group) => {
                Some(ModelTrack::Vec3(&self.section.as_ref()?.normal))
            },
            "section_offset" if matches!(self.kind, Kind::Space | Kind::Group) => {
                Some(ModelTrack::Scalar(&self.section.as_ref()?.offset))
            },
            "radius"
                if matches!(
                    self.kind,
                    Kind::Sphere | Kind::Cylinder | Kind::Tube | Kind::Torus
                ) =>
            {
                Some(ModelTrack::Scalar(&self.radius))
            },
            "top_radius" if self.kind == Kind::Cylinder => {
                self.top_radius.as_deref().map(ModelTrack::Scalar)
            },
            "tube_radius" if self.kind == Kind::Torus => {
                self.tube_radius.as_deref().map(ModelTrack::Scalar)
            },
            "segments" if matches!(self.kind, Kind::Torus | Kind::Lathe) => {
                self.segments.as_deref().map(ModelTrack::Scalar)
            },
            "depth" if self.kind == Kind::Extrude => self.depth.as_deref().map(ModelTrack::Scalar),
            "bevel" if self.kind == Kind::Extrude => self.bevel.as_deref().map(ModelTrack::Scalar),
            "sweep_deg" if self.kind == Kind::Lathe => {
                self.sweep_deg.as_deref().map(ModelTrack::Scalar)
            },
            "metallic" if is_shaded_solid(self.kind) => {
                Some(ModelTrack::Scalar(&self.material.as_ref()?.metallic))
            },
            "roughness" if is_shaded_solid(self.kind) => {
                Some(ModelTrack::Scalar(&self.material.as_ref()?.roughness))
            },
            "rim" if is_shaded_solid(self.kind) => {
                Some(ModelTrack::Scalar(&self.material.as_ref()?.rim))
            },
            "emissive" if is_shaded_solid(self.kind) => {
                Some(ModelTrack::Scalar(&self.material.as_ref()?.emissive))
            },
            "height" => self.height.as_deref().map(ModelTrack::Scalar),
            "from" | "to" => self.path.as_ref()?.endpoint(n).map(ModelTrack::Vec3),
            _ => None,
        }
    }
    pub(super) fn read(&self, n: &str, t: u64) -> Option<Value> {
        if let Some(track) = self.track(n) {
            return Some(track.read(t));
        }
        Some(match (n, self.kind) {
            ("look_at", Kind::Space) => Value::Vec3([0.; 3]),
            ("light_dir", Kind::Space) => Value::Vec3(self.fallback_light_dir().map(f64::from)),
            ("lighting", Kind::Space) => Value::Str(self.lighting_preset().as_str().into()),
            ("clip_viewport", Kind::Space) => Value::Bool(self.clip_viewport),
            ("shadows", Kind::Space) => Value::Bool(true),
            ("shadow_bias", Kind::Space) => Value::Num(f64::from(DEFAULT_SHADOW_BIAS)),
            ("point_light_1_pos" | "point_light_2_pos", Kind::Space) => Value::Vec3([0.0; 3]),
            ("point_light_1_color" | "point_light_2_color", Kind::Space) => {
                Value::Color([1.0, 1.0, 1.0, 1.0])
            },
            (
                "point_light_1_radius"
                | "point_light_2_radius"
                | "point_light_1_intensity"
                | "point_light_2_intensity",
                Kind::Space,
            ) => Value::Num(0.0),
            ("shade", k) if is_shaded_solid(k) => {
                Value::Str((if self.flat { "flat" } else { "matte" }).into())
            },
            ("metallic" | "rim" | "emissive" | "pattern_phase", k) if is_shaded_solid(k) => {
                Value::Num(0.0)
            },
            ("roughness", k) if is_shaded_solid(k) => Value::Num(1.0),
            ("taper", Kind::Tube) => Value::Num(0.0),
            ("top_radius", Kind::Cylinder) => Value::Num(self.radius.evaluate(t) as f64),
            ("surface_pattern", k) if is_shaded_solid(k) => Value::Str(
                self.material
                    .as_ref()
                    .map_or("none", |m| m.spatial_pattern_at(t).as_str())
                    .into(),
            ),
            ("double_sided", Kind::Plane) => Value::Bool(self.double_sided),
            ("mount", Kind::Plane) => Value::Str(self.mount.clone()),
            _ => return None,
        })
    }
    pub(super) fn easing(&self, n: &str, t: u64) -> Option<Easing> {
        self.track(n)?.easing(t)
    }
    pub(super) fn times(&self, n: &str) -> Option<Vec<u64>> {
        self.track(n).map(|t| t.times())
    }
    pub(super) fn is_animating(&self, n: &str, t: u64) -> bool {
        self.track(n).is_some_and(|track| track.animating(t))
    }
    pub(super) fn latest(&self) -> Option<u64> {
        [
            self.xyz.last_keyframe_time(),
            self.angles.last_keyframe_time(),
            self.azimuth_deg.last_keyframe_time(),
            self.pitch_deg.last_keyframe_time(),
            self.inverse_distance.as_ref().and_then(|t| t.last_keyframe_time()),
            self.look_at.as_ref().and_then(|t| t.last_keyframe_time()),
            self.viewport_size.as_ref().and_then(|t| t.last_keyframe_time()),
            self.light.as_ref().and_then(|t| t.last_keyframe_time()),
            self.shadows.as_ref().and_then(|t| t.last_keyframe_time()),
            self.shadow_bias.as_ref().and_then(|t| t.last_keyframe_time()),
            self.point_lights.as_ref().and_then(|l| l[0].latest()),
            self.point_lights.as_ref().and_then(|l| l[1].latest()),
            self.section.as_ref().and_then(|section| section.normal.last_keyframe_time()),
            self.section.as_ref().and_then(|section| section.offset.last_keyframe_time()),
            self.radius.last_keyframe_time(),
            self.height.as_ref().and_then(|t| t.last_keyframe_time()),
            self.top_radius.as_ref().and_then(|t| t.last_keyframe_time()),
            self.tube_radius.as_ref().and_then(|t| t.last_keyframe_time()),
            self.segments.as_ref().and_then(|t| t.last_keyframe_time()),
            self.depth.as_ref().and_then(|t| t.last_keyframe_time()),
            self.bevel.as_ref().and_then(|t| t.last_keyframe_time()),
            self.sweep_deg.as_ref().and_then(|t| t.last_keyframe_time()),
            self.dimensions.last_keyframe_time(),
            self.material.as_ref().and_then(|m| m.metallic.last_keyframe_time()),
            self.material.as_ref().and_then(|m| m.roughness.last_keyframe_time()),
            self.material.as_ref().and_then(|m| m.rim.last_keyframe_time()),
            self.material.as_ref().and_then(|m| m.emissive.last_keyframe_time()),
            self.material.as_ref().and_then(|m| m.pattern_phase.last_keyframe_time()),
            self.material.as_ref().and_then(|m| m.taper.last_keyframe_time()),
            self.material.as_ref().and_then(|m| m.pattern_keys.last().map(|(k, _)| *k)),
        ]
        .into_iter()
        .flatten()
        .max()
    }
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            path: None,
            surface: None,
            tube: None,
            xyz: track([0.; 3]),
            angles: track([0.; 3]),
            dimensions: track([1.; 3]),
            radius: track(if kind == Kind::Torus { 60. } else { 1. }),
            height: (kind == Kind::Cylinder).then(|| Box::new(track(1.))),
            top_radius: None,
            tube_radius: (kind == Kind::Torus).then(|| Box::new(track(18.))),
            segments: matches!(kind, Kind::Torus | Kind::Lathe).then(|| Box::new(track(48.))),
            depth: (kind == Kind::Extrude).then(|| Box::new(track(40.))),
            bevel: (kind == Kind::Extrude).then(|| Box::new(track(0.))),
            sweep_deg: (kind == Kind::Lathe).then(|| Box::new(track(360.))),
            mesh: None,
            azimuth_deg: track(ISO[0]),
            pitch_deg: track(ISO[1]),
            inverse_distance: None,
            look_at: None,
            viewport_size: None,
            clip_viewport: false,
            shadows: None,
            shadow_bias: None,
            point_lights: None,
            mount: "top".into(),
            double_sided: true,
            flat: false,
            light: None,
            lighting: 0,
            section: None,
            material: None,
        }
    }
    fn set(&mut self, n: &str, v: Value, start: u64, end: u64, e: Easing) -> Result<(), String> {
        let prop = ProjectionProp::parse(self.kind, n, &v)
            .map_err(|err| err.into_set_error(n, self.kind))?;
        match prop {
            ProjectionProp::Xyz(a) => write(&mut self.xyz, a.map(|v| v as f32), start, end, e),
            ProjectionProp::RotateDeg(a) => {
                write(&mut self.angles, a.map(|v| v as f32), start, end, e);
            },
            ProjectionProp::BoxSize(v) => write(&mut self.dimensions, v, start, end, e),
            ProjectionProp::ViewportSize(a) => {
                let v = a.map(|x| x as f32);
                if let Some(size) = self.viewport_size.as_mut() {
                    write(size, v, start, end, e);
                } else {
                    let mut size = track(v);
                    if end > 0 {
                        write(&mut size, v, start, end, e);
                    }
                    self.viewport_size = Some(Box::new(size));
                }
            },
            ProjectionProp::Radius(r) => write(&mut self.radius, r, start, end, e),
            ProjectionProp::Height(h) => {
                let height = self.height.get_or_insert_with(|| Box::new(track(1.)));
                write(height.as_mut(), h, start, end, e);
            },
            ProjectionProp::TopRadius(r) => {
                let top_radius = self
                    .top_radius
                    .get_or_insert_with(|| Box::new(track(self.radius.evaluate(start))));
                write(top_radius.as_mut(), r, start, end, e);
            },
            ProjectionProp::TubeRadius(r) => {
                let tube_radius = self.tube_radius.get_or_insert_with(|| Box::new(track(18.)));
                write(tube_radius.as_mut(), r, start, end, e);
            },
            ProjectionProp::Segments(s) => {
                let segments = self.segments.get_or_insert_with(|| Box::new(track(48.)));
                write(segments.as_mut(), s, start, end, e);
            },
            ProjectionProp::Depth(d) => {
                let depth = self.depth.get_or_insert_with(|| Box::new(track(40.)));
                write(depth.as_mut(), d, start, end, e);
            },
            ProjectionProp::Bevel(b) => {
                let bevel = self.bevel.get_or_insert_with(|| Box::new(track(0.)));
                write(bevel.as_mut(), b, start, end, e);
            },
            ProjectionProp::SweepDeg(deg) => {
                let sweep_deg = self.sweep_deg.get_or_insert_with(|| Box::new(track(360.)));
                write(sweep_deg.as_mut(), deg, start, end, e);
            },
            ProjectionProp::View {
                mut view,
                inverse,
                preset,
            } => {
                if preset {
                    let prev = self.azimuth_deg.evaluate(start);
                    let d = (view[0] - prev).rem_euclid(360.);
                    view[0] = prev + if d > 180. { d - 360. } else { d };
                }
                write(&mut self.azimuth_deg, view[0], start, end, e);
                write(&mut self.pitch_deg, view[1], start, end, e);
                if inverse > 0. || self.inverse_distance.is_some() {
                    let distance = self.inverse_distance.get_or_insert_with(|| Box::new(track(0.)));
                    write(distance, inverse, start, end, e);
                }
            },
            ProjectionProp::ViewAzimuthDeg(a) => write(&mut self.azimuth_deg, a, start, end, e),
            ProjectionProp::ViewPitchDeg(p) => write(&mut self.pitch_deg, p, start, end, e),
            ProjectionProp::ViewDistance(inverse) => {
                let distance = self.inverse_distance.get_or_insert_with(|| Box::new(track(0.)));
                write(distance, inverse, start, end, e);
            },
            ProjectionProp::LookAt(a) => {
                let look_at = self.look_at.get_or_insert_with(|| Box::new(track([0.; 3])));
                write(look_at, a.map(|x| x as f32), start, end, e);
            },
            ProjectionProp::LightDir(dir) => {
                let fallback = self.fallback_light_dir();
                let light = self.light.get_or_insert_with(|| Box::new(track(fallback)));
                write(light, dir.map(|v| v as f32), start, end, e);
            },
            ProjectionProp::Lighting(preset) => {
                self.lighting = preset as u8;
            },
            ProjectionProp::SectionNormal(normal) => {
                let unit_normal = normal.map(|v| v as f32);
                if let Some(section) = self.section.as_mut() {
                    write(&mut section.normal, unit_normal, start, end, e);
                } else {
                    let mut normal = track(unit_normal);
                    if end > 0 {
                        write(&mut normal, unit_normal, start, end, e);
                    }
                    self.section = Some(Box::new(SectionTracks {
                        normal,
                        offset: track(0.),
                    }));
                }
            },
            ProjectionProp::SectionOffset(offset) => {
                let section =
                    self.section.as_mut().ok_or("section_offset requires section_normal")?;
                write(&mut section.offset, offset, start, end, e);
            },
            ProjectionProp::Metallic(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                mat.authored |= AUTH_METALLIC;
                write(&mut mat.metallic, v, start, end, e);
            },
            ProjectionProp::Roughness(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                mat.authored |= AUTH_ROUGHNESS;
                write(&mut mat.roughness, v, start, end, e);
            },
            ProjectionProp::Rim(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                mat.authored |= AUTH_RIM;
                write(&mut mat.rim, v, start, end, e);
            },
            ProjectionProp::Emissive(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                write(&mut mat.emissive, v, start, end, e);
            },
            ProjectionProp::PatternPhase(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                write(&mut mat.pattern_phase, v, start, end, e);
            },
            ProjectionProp::Taper(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                write(&mut mat.taper, v, start, end, e);
            },
            ProjectionProp::SurfacePattern(pat) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                if start == 0 && mat.pattern_keys.is_empty() {
                    mat.pattern = pat as u8;
                }
                if let Some(existing) = mat.pattern_keys.iter_mut().find(|(k, _)| *k == start) {
                    existing.1 = pat as u8;
                } else {
                    mat.pattern_keys.push((start, pat as u8));
                    mat.pattern_keys.sort_by_key(|(k, _)| *k);
                }
            },
            ProjectionProp::Mount(s) => self.mount = s.to_string(),
            ProjectionProp::DoubleSided(b) => self.double_sided = b,
            ProjectionProp::ClipViewport(b) => self.clip_viewport = b,
            ProjectionProp::Shadows(b) => {
                let shadows = self.shadows.get_or_insert_with(|| Box::new(track(true)));
                write_stepped(shadows, b, start, end);
            },
            ProjectionProp::ShadowBias(b) => {
                let bias =
                    self.shadow_bias.get_or_insert_with(|| Box::new(track(DEFAULT_SHADOW_BIAS)));
                write(bias, b, start, end, e);
            },
            ProjectionProp::PointLightPos(idx, p) => {
                let lights = self.point_lights.get_or_insert_with(|| {
                    Box::new([PointLightTracks::new(), PointLightTracks::new()])
                });
                write(&mut lights[idx].position, p, start, end, e);
            },
            ProjectionProp::PointLightColor(idx, c) => {
                let lights = self.point_lights.get_or_insert_with(|| {
                    Box::new([PointLightTracks::new(), PointLightTracks::new()])
                });
                write(&mut lights[idx].color, c, start, end, e);
            },
            ProjectionProp::PointLightRadius(idx, r) => {
                let lights = self.point_lights.get_or_insert_with(|| {
                    Box::new([PointLightTracks::new(), PointLightTracks::new()])
                });
                write(&mut lights[idx].radius, r, start, end, e);
            },
            ProjectionProp::PointLightIntensity(idx, i) => {
                let lights = self.point_lights.get_or_insert_with(|| {
                    Box::new([PointLightTracks::new(), PointLightTracks::new()])
                });
                write(&mut lights[idx].intensity, i, start, end, e);
            },
            ProjectionProp::FlatShade(f) => self.flat = f,
        }
        Ok(())
    }
}

fn is_shaded_solid(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Sphere
            | Kind::Box
            | Kind::Cylinder
            | Kind::HeightField
            | Kind::Tube
            | Kind::Mesh
            | Kind::Torus
            | Kind::Extrude
            | Kind::Lathe
            | Kind::Boolean
    )
}

#[derive(Clone, Copy)]
enum ProjectionProp<'a> {
    Xyz([f64; 3]),
    RotateDeg([f64; 3]),
    BoxSize([f32; 3]),
    ViewportSize([f64; 2]),
    Radius(f32),
    Height(f32),
    TopRadius(f32),
    TubeRadius(f32),
    Segments(f32),
    Depth(f32),
    Bevel(f32),
    SweepDeg(f32),
    View {
        view: [f32; 2],
        inverse: f32,
        preset: bool,
    },
    ViewAzimuthDeg(f32),
    ViewPitchDeg(f32),
    ViewDistance(f32),
    LookAt([f64; 3]),
    LightDir(V3),
    Lighting(crate::scene::SpatialLightingPreset),
    SectionNormal(V3),
    SectionOffset(f32),
    Metallic(f32),
    Roughness(f32),
    Rim(f32),
    Emissive(f32),
    PatternPhase(f32),
    Taper(f32),
    SurfacePattern(crate::scene::SpatialPattern),
    Mount(&'a str),
    DoubleSided(bool),
    ClipViewport(bool),
    Shadows(bool),
    ShadowBias(f32),
    PointLightPos(usize, [f32; 3]),
    PointLightColor(usize, [f32; 3]),
    PointLightRadius(usize, f32),
    PointLightIntensity(usize, f32),
    FlatShade(bool),
}

#[derive(Clone, Copy)]
enum PropError {
    Both(&'static str),
    Apply(&'static str),
    Split {
        set: &'static str,
        apply: &'static str,
    },
    SetOnly(&'static str),
    IgnoreApply,
}

impl PropError {
    fn into_set_error(self, key: &str, kind: Kind) -> String {
        match self {
            Self::Both(msg) | Self::Split { set: msg, .. } | Self::SetOnly(msg) => msg.into(),
            Self::Apply(_) | Self::IgnoreApply => {
                format!("invalid {key} for {kind:?} in this coordinate space")
            },
        }
    }

    fn into_apply_result(self) -> Result<(), &'static str> {
        match self {
            Self::Both(msg) | Self::Apply(msg) | Self::Split { apply: msg, .. } => Err(msg),
            Self::SetOnly(_) | Self::IgnoreApply => Ok(()),
        }
    }
}

impl<'a> ProjectionProp<'a> {
    fn parse(kind: Kind, key: &str, value: &'a Value) -> Result<Self, PropError> {
        const INVALID_OVERRIDE: PropError = PropError::Apply("invalid spatial override");
        match key {
            "xyz" => match value {
                Value::Vec3(a) if kind != Kind::Space && a.iter().all(|x| finite_f32(*x)) => {
                    Ok(Self::Xyz(*a))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            "rotate_deg" => match value {
                Value::Vec3(a) if kind != Kind::Space && a.iter().all(|x| finite_f32(*x)) => {
                    Ok(Self::RotateDeg(*a))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            "size" => match (kind, value) {
                (Kind::Box, Value::Vec3(a)) if a.iter().all(|v| positive_length(*v)) => {
                    Ok(Self::BoxSize(a.map(|v| v as f32)))
                },
                (Kind::Box, _) => Err(PropError::Apply("expected positive finite box dimensions")),
                (Kind::Space, Value::Vec2(a)) if a.iter().all(|v| positive_length(*v)) => {
                    Ok(Self::ViewportSize(*a))
                },
                (Kind::Space, _) => {
                    Err(PropError::Apply("expected positive finite Space3D viewport size"))
                },
                (_, Value::Vec3(a)) if a.iter().all(|v| positive_length(*v)) => {
                    Err(PropError::SetOnly("size requires a box"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "radius" => match value {
                Value::Num(r) if valid_radius(kind, *r) => Ok(Self::Radius(*r as f32)),
                _ => Err(INVALID_OVERRIDE),
            },
            "height" => match (kind, value) {
                (Kind::Cylinder, Value::Num(h)) if positive_length(*h) => {
                    Ok(Self::Height(*h as f32))
                },
                (Kind::Cylinder, _) => Err(PropError::Apply("expected positive finite height")),
                _ => Err(PropError::IgnoreApply),
            },
            "top_radius" | "tube_radius" | "segments" | "depth" | "bevel" | "sweep_deg" => {
                Self::parse_procedural(kind, key, value)
            },
            "view" if kind == Kind::Space => {
                let (view, inverse) = view_value(value).map_err(PropError::Both)?;
                Ok(Self::View {
                    view,
                    inverse,
                    preset: matches!(value, Value::Str(_)),
                })
            },
            "view.azimuth_deg" if kind == Kind::Space => match value {
                Value::Num(a) if finite_f32(*a) => Ok(Self::ViewAzimuthDeg(*a as f32)),
                _ => Err(PropError::Both("azimuth_deg must be a finite number")),
            },
            "view.pitch_deg" if kind == Kind::Space => match value {
                Value::Num(p) if finite_f32(*p) && p.abs() <= 90. => {
                    Ok(Self::ViewPitchDeg(*p as f32))
                },
                _ => Err(PropError::Both("pitch_deg must be a finite number within -90..90")),
            },
            "view.distance" if kind == Kind::Space => match value {
                Value::Num(d) => view::inverse_distance(*d)
                    .map(Self::ViewDistance)
                    .ok_or(PropError::Both("perspective distance must be positive and finite")),
                _ => Err(PropError::Both("perspective distance must be positive and finite")),
            },
            "view" | "view.azimuth_deg" | "view.pitch_deg" | "view.distance" => {
                Err(INVALID_OVERRIDE)
            },
            "look_at" => match value {
                Value::Vec3(a) if kind == Kind::Space && a.iter().all(|v| finite_f32(*v)) => {
                    Ok(Self::LookAt(*a))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            "light_dir" => match value {
                Value::Vec3(a)
                    if kind == Kind::Space
                        && math::dot(*a, *a).is_finite()
                        && math::dot(*a, *a) > 0. =>
                {
                    Ok(Self::LightDir(math::unit(*a)))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            "lighting" => match value {
                Value::Str(s) if kind == Kind::Space => {
                    crate::scene::SpatialLightingPreset::from_str_opt(s)
                        .map(Self::Lighting)
                        .ok_or(PropError::Split {
                            set: "lighting must be one of default, studio_pbr, cyber_rim, or matte_draft",
                            apply: "invalid spatial override",
                        })
                },
                _ => Err(PropError::IgnoreApply),
            },
            "section_normal" => match value {
                Value::Vec3(a)
                    if matches!(kind, Kind::Space | Kind::Group)
                        && a.iter().all(|n| n.is_finite())
                        && a.iter().any(|component| *component != 0.) =>
                {
                    // Scaling first keeps the normalization valid across the full
                    // finite input range, including very small direction vectors.
                    let largest = a.iter().fold(0_f64, |m, n| m.max(n.abs()));
                    Ok(Self::SectionNormal(math::unit(a.map(|n| n / largest))))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            "section_offset" => match value {
                Value::Num(offset)
                    if matches!(kind, Kind::Space | Kind::Group) && finite_f32(*offset) =>
                {
                    Ok(Self::SectionOffset(*offset as f32))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            "metallic" | "roughness" | "rim" | "emissive" | "pattern_phase" | "taper" => {
                match value {
                    Value::Num(val)
                        if (key != "taper" || kind == Kind::Tube)
                            && is_shaded_solid(kind)
                            && finite_f32(*val) =>
                    {
                        let v = *val as f32;
                        Ok(match key {
                            "metallic" => Self::Metallic(v.clamp(0.0, 1.0)),
                            "roughness" => Self::Roughness(v.clamp(0.0, 1.0)),
                            "rim" => Self::Rim(v.clamp(0.0, 2.0)),
                            "emissive" => Self::Emissive(v.clamp(0.0, 3.0)),
                            "pattern_phase" => Self::PatternPhase(v),
                            "taper" => Self::Taper(v.clamp(0.0, 1.0)),
                            _ => unreachable!(),
                        })
                    },
                    _ => Err(PropError::IgnoreApply),
                }
            },
            "surface_pattern" => match value {
                Value::Str(s) if is_shaded_solid(kind) => crate::scene::SpatialPattern::parse(s)
                    .map(Self::SurfacePattern)
                    .ok_or(PropError::Split {
                        set: "surface_pattern must be one of none, brushed, grain, grid, marble, trail, dashed, pulse, star, or magma",
                        apply: "invalid spatial override",
                    }),
                _ => Err(PropError::IgnoreApply),
            },
            "mount" => match value {
                Value::Str(s)
                    if kind == Kind::Plane && (s == "camera" || Pose::face(s).is_some()) =>
                {
                    Ok(Self::Mount(s))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "double_sided" => match value {
                Value::Bool(b) if kind == Kind::Plane => Ok(Self::DoubleSided(*b)),
                _ => Err(PropError::IgnoreApply),
            },
            "clip_viewport" => match value {
                Value::Bool(b) if kind == Kind::Space => Ok(Self::ClipViewport(*b)),
                _ => Err(PropError::IgnoreApply),
            },
            "shadows" => match value {
                Value::Bool(b) if kind == Kind::Space => Ok(Self::Shadows(*b)),
                _ => Err(PropError::IgnoreApply),
            },
            "shadow_bias" => match value {
                Value::Num(b) if kind == Kind::Space && finite_f32(*b) && *b >= 0. => {
                    Ok(Self::ShadowBias((*b as f32).clamp(0.0, 0.05)))
                },
                _ if kind == Kind::Space => Err(PropError::Both(
                    "shadow_bias must be a finite non-negative number",
                )),
                _ => Err(PropError::IgnoreApply),
            },
            "point_light_1_pos" | "point_light_2_pos" => {
                let idx = usize::from(key == "point_light_2_pos");
                match value {
                    Value::Vec3(a) if kind == Kind::Space && a.iter().all(|v| finite_f32(*v)) => {
                        Ok(Self::PointLightPos(idx, a.map(|v| v as f32)))
                    },
                    _ if kind == Kind::Space => {
                        Err(PropError::Both("point light position must be a finite Vec3"))
                    },
                    _ => Err(PropError::IgnoreApply),
                }
            },
            "point_light_1_color" | "point_light_2_color" => {
                let idx = usize::from(key == "point_light_2_color");
                match value {
                    Value::Color(c) if kind == Kind::Space && c.iter().all(|v| v.is_finite()) => {
                        Ok(Self::PointLightColor(idx, [c[0] as f32, c[1] as f32, c[2] as f32]))
                    },
                    Value::Vec3(a) if kind == Kind::Space && a.iter().all(|v| finite_f32(*v)) => {
                        Ok(Self::PointLightColor(idx, a.map(|v| v as f32)))
                    },
                    _ if kind == Kind::Space => {
                        Err(PropError::Both("point light color must be a valid Color"))
                    },
                    _ => Err(PropError::IgnoreApply),
                }
            },
            "point_light_1_radius" | "point_light_2_radius" => {
                let idx = usize::from(key == "point_light_2_radius");
                match value {
                    Value::Num(r) if kind == Kind::Space && finite_f32(*r) && *r >= 0. => {
                        Ok(Self::PointLightRadius(idx, *r as f32))
                    },
                    _ if kind == Kind::Space => Err(PropError::Both(
                        "point light radius must be a finite non-negative number",
                    )),
                    _ => Err(PropError::IgnoreApply),
                }
            },
            "point_light_1_intensity" | "point_light_2_intensity" => {
                let idx = usize::from(key == "point_light_2_intensity");
                match value {
                    Value::Num(i) if kind == Kind::Space && finite_f32(*i) && *i >= 0. => {
                        Ok(Self::PointLightIntensity(idx, *i as f32))
                    },
                    _ if kind == Kind::Space => Err(PropError::Both(
                        "point light intensity must be a finite non-negative number",
                    )),
                    _ => Err(PropError::IgnoreApply),
                }
            },
            "shade" => match value {
                Value::Str(s)
                    if is_shaded_solid(kind) && matches!(s.as_str(), "flat" | "matte") =>
                {
                    Ok(Self::FlatShade(s == "flat"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            _ => Err(PropError::IgnoreApply),
        }
    }

    fn parse_procedural(kind: Kind, key: &str, value: &'a Value) -> Result<Self, PropError> {
        match key {
            "top_radius" => match (kind, value) {
                (Kind::Cylinder, Value::Num(r))
                    if finite_f32(*r) && finite_f32(2. * *r) && (*r as f32) >= 0. =>
                {
                    Ok(Self::TopRadius(*r as f32))
                },
                (Kind::Cylinder, _) => {
                    Err(PropError::Apply("expected finite non-negative top_radius"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "tube_radius" => match (kind, value) {
                (Kind::Torus, Value::Num(r)) if positive_length(*r) => {
                    Ok(Self::TubeRadius(*r as f32))
                },
                (Kind::Torus, _) => Err(PropError::Apply("expected positive finite tube_radius")),
                _ => Err(PropError::IgnoreApply),
            },
            "segments" => match (kind, value) {
                (Kind::Torus | Kind::Lathe, Value::Num(s)) if finite_f32(*s) && *s >= 3. => {
                    Ok(Self::Segments((*s as f32).clamp(3., 256.)))
                },
                (Kind::Torus | Kind::Lathe, _) => {
                    Err(PropError::Apply("expected finite segments >= 3"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "depth" => match (kind, value) {
                (Kind::Extrude, Value::Num(d)) if positive_length(*d) => Ok(Self::Depth(*d as f32)),
                (Kind::Extrude, _) => Err(PropError::Apply("expected positive finite depth")),
                _ => Err(PropError::IgnoreApply),
            },
            "bevel" => match (kind, value) {
                (Kind::Extrude, Value::Num(b)) if finite_f32(*b) && (*b as f32) >= 0. => {
                    Ok(Self::Bevel(*b as f32))
                },
                (Kind::Extrude, _) => Err(PropError::Apply("expected finite non-negative bevel")),
                _ => Err(PropError::IgnoreApply),
            },
            "sweep_deg" => match (kind, value) {
                (Kind::Lathe, Value::Num(deg)) if finite_f32(*deg) && *deg > 0. && *deg <= 360. => {
                    Ok(Self::SweepDeg(*deg as f32))
                },
                (Kind::Lathe, _) => Err(PropError::Apply("expected finite sweep_deg in (0, 360]")),
                _ => Err(PropError::IgnoreApply),
            },
            _ => Err(PropError::IgnoreApply),
        }
    }
}
