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
mod kind_data;
use kind_data::{KindData, PlaneData, SpaceData};
mod lighting;
mod props;
use props::ProjectionProp;
mod math;
mod model;
mod mutation;
mod plot;
mod procedural;
mod queries;
pub use queries::{SpatialActorBox, SpatialRenderPathInfo};
mod render;
mod sweep_loft;
#[cfg(test)]
mod sweep_loft_tests;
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
use view::view_value;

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
    Sweep,
    Loft,
    Boolean,
    Light,
}

impl Kind {
    const fn has_faces(self) -> bool {
        matches!(self, Self::Box | Self::Cylinder | Self::Extrude)
    }

    const fn has_radius(self) -> bool {
        matches!(self, Self::Sphere | Self::Cylinder | Self::Tube | Self::Torus | Self::Light)
    }

    const fn has_model_sampler(self) -> bool {
        matches!(self, Self::Curve | Self::HeightField | Self::Tube)
    }

    const fn supports_anchor_z(self) -> bool {
        matches!(
            self,
            Self::Box
                | Self::Cylinder
                | Self::Sphere
                | Self::Torus
                | Self::Extrude
                | Self::Lathe
                | Self::Sweep
                | Self::Loft
                | Self::Mesh
        )
    }

    const fn is_shaded_solid(self) -> bool {
        matches!(
            self,
            Self::Sphere
                | Self::Box
                | Self::Cylinder
                | Self::HeightField
                | Self::Tube
                | Self::Mesh
                | Self::Torus
                | Self::Extrude
                | Self::Lathe
                | Self::Sweep
                | Self::Loft
                | Self::Boolean
        )
    }

    fn owns_dimension(self, name: &str) -> bool {
        matches!(
            (self, name),
            (Self::Box | Self::Space, "size") | (Self::Cylinder, "height") | (Self::Group, "scale")
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) enum AnchorZ {
    #[default]
    Center,
    Bottom,
    Top,
    Front,
    Back,
    Left,
    Right,
}

impl AnchorZ {
    pub(super) fn parse(s: &str) -> Option<Self> {
        match s {
            "center" => Some(Self::Center),
            "bottom" => Some(Self::Bottom),
            "top" => Some(Self::Top),
            "front" => Some(Self::Front),
            "back" => Some(Self::Back),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Center => "center",
            Self::Bottom => "bottom",
            Self::Top => "top",
            Self::Front => "front",
            Self::Back => "back",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

#[cfg(feature = "serde")]
fn default_zero_vec3_track() -> PropertyTrack<[f32; 3]> {
    PropertyTrack::new([0.0, 0.0, 0.0])
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct ProjectedGeometry {
    xyz: PropertyTrack<[f32; 3]>,
    #[cfg_attr(feature = "serde", serde(default = "default_zero_vec3_track"))]
    offset: PropertyTrack<[f32; 3]>,
    angles: PropertyTrack<[f32; 3]>,
    #[cfg_attr(feature = "serde", serde(default))]
    material: Option<Box<MaterialTracks>>,
    #[cfg_attr(feature = "serde", serde(default))]
    anchor_z: AnchorZ,
    /// Optional component/Group named `Anchor` child port used for `anchor: <port>`.
    #[cfg_attr(feature = "serde", serde(default))]
    anchor_port: Option<String>,
    /// Optional target actor port/face reference used by `at: target.port` / `at: target.faces.<face>`.
    #[cfg_attr(feature = "serde", serde(default))]
    at_target_label: Option<String>,
    /// Optional orientation inheritance flag for 3D `at: target.port` / face placement.
    /// `None` means default (`true` when `at` targets a port/face, `false` otherwise).
    #[cfg_attr(feature = "serde", serde(default))]
    orient: Option<bool>,
    flat: bool,
    data: KindData,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct SpaceSource {
    pub(crate) source_label: String,
    pub(crate) hide_labels: Vec<String>,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) owner_space: Option<EntityId>,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) source_target: Option<EntityId>,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) hide_ids: Vec<EntityId>,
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
    pattern_speed: PropertyTrack<f32>,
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
            pattern_speed: track(0.0),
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
            10 => crate::scene::SpatialPattern::WetAsphalt,
            11 => crate::scene::SpatialPattern::Tile,
            12 => crate::scene::SpatialPattern::Ripple,
            _ => crate::scene::SpatialPattern::None,
        }
    }

    fn has_nonzero_pattern_speed(&self) -> bool {
        let slice = self.pattern_speed.keyframes.as_slice();
        if slice.is_empty() {
            self.pattern_speed.default_value.abs() > 1e-6
        } else {
            slice.iter().any(|k| k.payload.0.abs() > 1e-6)
        }
    }

    fn animated(&self) -> bool {
        self.metallic.keyframes.len() > 1
            || self.roughness.keyframes.len() > 1
            || self.rim.keyframes.len() > 1
            || self.emissive.keyframes.len() > 1
            || self.pattern_phase.keyframes.len() > 1
            || self.pattern_speed.keyframes.len() > 1
            || self.has_nonzero_pattern_speed()
            || self.taper.keyframes.len() > 1
            || self.pattern_keys.len() > 1
            || self.pattern_keys.first().is_some_and(|(t, _)| *t > 0)
    }

    fn freeze(&mut self, t: u64) {
        self.metallic = track(self.metallic.evaluate(t));
        self.roughness = track(self.roughness.evaluate(t));
        self.rim = track(self.rim.evaluate(t));
        self.emissive = track(self.emissive.evaluate(t));
        let eff_phase = self.pattern_phase.evaluate(t) + self.pattern_speed.integrate_seconds(t);
        self.pattern_phase = track(eff_phase);
        self.pattern_speed = track(0.0);
        self.taper = track(self.taper.evaluate(t));
        self.pattern = self.spatial_pattern_at(t) as u8;
        self.pattern_keys.clear();
        // Preserve `self.authored` so preset material inheritance remains accurate after freeze.
    }

    fn latest(&self) -> Option<u64> {
        [
            self.metallic.last_keyframe_time(),
            self.roughness.last_keyframe_time(),
            self.rim.last_keyframe_time(),
            self.emissive.last_keyframe_time(),
            self.pattern_phase.last_keyframe_time(),
            self.pattern_speed.last_keyframe_time(),
            self.taper.last_keyframe_time(),
            self.pattern_keys.last().map(|(k, _)| *k),
        ]
        .into_iter()
        .flatten()
        .max()
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
struct SectionTracks {
    normal: PropertyTrack<[f32; 3]>,
    offset: PropertyTrack<f32>,
    cap_color: PropertyTrack<[f32; 4]>,
    hatch: PropertyTrack<bool>,
}

impl SectionTracks {
    fn animated(&self) -> bool {
        self.offset.keyframes.len() > 1
            || self.normal.keyframes.len() > 1
            || self.cap_color.keyframes.len() > 1
            || self.hatch.keyframes.len() > 1
    }

    fn freeze(&mut self, t: u64) {
        self.normal = track(self.normal.evaluate(t));
        self.offset = track(self.offset.evaluate(t));
        self.cap_color = track(self.cap_color.evaluate(t));
        self.hatch = track(self.hatch.evaluate(t));
    }

    fn latest(&self) -> Option<u64> {
        [
            self.normal.last_keyframe_time(),
            self.offset.last_keyframe_time(),
            self.cap_color.last_keyframe_time(),
            self.hatch.last_keyframe_time(),
        ]
        .into_iter()
        .flatten()
        .max()
    }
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
        "at" | "offset"
            | "orient"
            | "rotate"
            | "view"
            | "view.azimuth"
            | "view.pitch"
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
            | "pattern_speed"
            | "taper"
            | "light_dir"
            | "lighting"
            | "shadows"
            | "visible"
            | "shadow_bias"
            | "look_at"
            | "clip_viewport"
            | "radius"
            | "top_radius"
            | "tube_radius"
            | "segments"
            | "depth"
            | "bevel"
            | "sweep"
            | "section_normal"
            | "section_offset"
            | "section_cap_color"
            | "section_hatch"
            | "anchor"
            | "intensity"
            | "spot_dir"
            | "cone"
            | "penumbra"
            | "fog_color"
            | "fog_density"
            | "fog_near"
            | "fog_far"
            | "dof_blur"
            | "dof_focus"
            | "dof_range"
            | "silhouette_stroke"
            | "silhouette_width"
            | "crease"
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
                    !((spatial_key(&p.name)
                        && !(plot == SpatialRole::Space
                            && matches!(p.name.as_str(), "at" | "anchor" | "offset" | "orient")))
                        || matches!(plot, SpatialRole::Box | SpatialRole::Space)
                            && p.name == "size"
                        || plot == SpatialRole::Group && p.name == "scale"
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
fn track_ever_positive(t: &PropertyTrack<f32>) -> bool {
    if t.keyframes.is_empty() {
        t.evaluate(0) > 0.0
    } else {
        t.keyframes.values().any(|&(v, _)| v > 0.0)
    }
}

fn positive_length(v: f64) -> bool {
    (v as f32).is_finite() && (v as f32) > 0.
}

fn finite_f32(v: f64) -> bool {
    (v as f32).is_finite()
}

fn valid_radius(kind: Kind, radius: f64) -> bool {
    kind.has_radius()
        && positive_length(radius)
        && (kind != Kind::Cylinder || positive_length(2. * radius))
}

fn cylinder_extent(pose: Pose, radius: f64, half_height: f64, v: V3) -> f64 {
    radius * math::dot(v, pose.u).hypot(math::dot(v, pose.v))
        + half_height * math::dot(v, pose.n).abs()
}

impl ProjectedGeometry {
    const fn kind(&self) -> Kind {
        self.data.kind()
    }

    fn space(&self) -> Option<&SpaceData> {
        match &self.data {
            KindData::Space(s) => Some(s),
            _ => None,
        }
    }

    fn space_mut(&mut self) -> Option<&mut SpaceData> {
        match &mut self.data {
            KindData::Space(s) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn space_source(&self) -> Option<&SpaceSource> {
        self.space().and_then(|s| s.space_source.as_ref())
    }

    pub(crate) fn space_source_mut(&mut self) -> Option<&mut SpaceSource> {
        self.space_mut().and_then(|s| s.space_source.as_mut())
    }

    pub(crate) fn set_space_source(&mut self, source: SpaceSource) {
        if let Some(space) = self.space_mut() {
            space.space_source = Some(source);
        }
    }

    fn section(&self) -> Option<&SectionTracks> {
        match &self.data {
            KindData::Space(s) => s.section.as_ref(),
            KindData::Group(g) => g.section.as_ref(),
            _ => None,
        }
    }

    fn section_slot_mut(&mut self) -> Option<&mut Option<SectionTracks>> {
        match &mut self.data {
            KindData::Space(s) => Some(&mut s.section),
            KindData::Group(g) => Some(&mut g.section),
            _ => None,
        }
    }

    fn path(&self) -> Option<&plot::ModelPath> {
        match &self.data {
            KindData::Line(p) | KindData::Arrow(p) | KindData::Curve(p) => p.as_deref(),
            _ => None,
        }
    }

    fn path_mut(&mut self) -> Option<&mut plot::ModelPath> {
        match &mut self.data {
            KindData::Line(p) | KindData::Arrow(p) | KindData::Curve(p) => p.as_deref_mut(),
            _ => None,
        }
    }

    fn set_path(&mut self, path: plot::ModelPath) {
        match &mut self.data {
            KindData::Line(slot) | KindData::Arrow(slot) | KindData::Curve(slot) => {
                *slot = Some(Box::new(path));
            },
            _ => {},
        }
    }

    fn surface(&self) -> Option<&surface::SurfacePlot> {
        match &self.data {
            KindData::HeightField(s) => s.as_deref(),
            _ => None,
        }
    }

    fn surface_mut(&mut self) -> Option<&mut surface::SurfacePlot> {
        match &mut self.data {
            KindData::HeightField(s) => s.as_deref_mut(),
            _ => None,
        }
    }

    fn set_surface(&mut self, surface: surface::SurfacePlot) {
        if let KindData::HeightField(slot) = &mut self.data {
            *slot = Some(Box::new(surface));
        }
    }

    fn tube(&self) -> Option<&tube::Tube> {
        match &self.data {
            KindData::Tube(t) => t.tube.as_ref(),
            _ => None,
        }
    }

    fn tube_mut(&mut self) -> Option<&mut tube::Tube> {
        match &mut self.data {
            KindData::Tube(t) => t.tube.as_mut(),
            _ => None,
        }
    }

    fn set_tube(&mut self, tube: tube::Tube) {
        if let KindData::Tube(t) = &mut self.data {
            t.tube = Some(tube);
        }
    }

    fn mesh(&self) -> Option<&model::MeshInstance> {
        match &self.data {
            KindData::Mesh(m) => m.as_deref(),
            _ => None,
        }
    }

    fn set_mesh(&mut self, mesh: model::MeshInstance) {
        if let KindData::Mesh(slot) = &mut self.data {
            *slot = Some(Box::new(mesh));
        }
    }

    fn plane(&self) -> Option<&PlaneData> {
        match &self.data {
            KindData::Plane(p) => Some(p),
            _ => None,
        }
    }

    fn mount(&self) -> &str {
        self.plane().map_or("top", |p| p.mount.as_str())
    }

    fn double_sided(&self) -> bool {
        self.plane().is_none_or(|p| p.double_sided)
    }

    fn radius_track(&self) -> Option<&PropertyTrack<f32>> {
        match &self.data {
            KindData::Sphere(r) => Some(r),
            KindData::Cylinder(c) => Some(&c.radius),
            KindData::Tube(t) => Some(&t.radius),
            KindData::Torus(t) => Some(&t.radius),
            KindData::Light(l) => Some(&l.radius),
            _ => None,
        }
    }

    fn radius_track_mut(&mut self) -> Option<&mut PropertyTrack<f32>> {
        match &mut self.data {
            KindData::Sphere(r) => Some(r),
            KindData::Cylinder(c) => Some(&mut c.radius),
            KindData::Tube(t) => Some(&mut t.radius),
            KindData::Torus(t) => Some(&mut t.radius),
            KindData::Light(l) => Some(&mut l.radius),
            _ => None,
        }
    }

    pub(super) fn has_faces(&self) -> bool {
        self.kind().has_faces()
    }

    pub(super) fn face_role(&self) -> Option<animatix_core::spatial::SpatialRole> {
        match self.kind() {
            Kind::Box => Some(animatix_core::spatial::SpatialRole::Box),
            Kind::Cylinder => Some(animatix_core::spatial::SpatialRole::Cylinder),
            _ => None,
        }
    }

    pub(super) fn face_dimensions(&self, t: u64) -> Option<[f64; 3]> {
        match &self.data {
            KindData::Box(b) => Some(b.dimensions.evaluate(t).map(f64::from)),
            KindData::Cylinder(c) => {
                let d = 2. * f64::from(c.radius.evaluate(t));
                Some([d, d, f64::from(c.height.evaluate(t))])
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

    pub(crate) fn is_space(&self) -> bool {
        self.kind() == Kind::Space
    }

    pub(super) fn has_model_sampler(&self) -> bool {
        self.kind().has_model_sampler()
    }

    pub(super) fn animated(&self) -> bool {
        self.xyz.keyframes.len() > 1
            || self.angles.keyframes.len() > 1
            || self.data.animated()
            || self.material.as_deref().is_some_and(MaterialTracks::animated)
    }

    pub(super) fn freeze(&mut self, t: u64) {
        self.xyz = track(self.xyz.evaluate(t));
        self.angles = track(self.angles.evaluate(t));
        self.data.freeze(t);
        if let Some(material) = &mut self.material {
            material.freeze(t);
        }
    }

    pub(crate) fn is_light(&self) -> bool {
        self.kind() == Kind::Light
    }

    pub(crate) fn is_visible_at(&self, t: u64) -> bool {
        self.space().and_then(|s| s.visible.as_ref()).is_none_or(|tr| tr.evaluate(t))
    }

    pub(super) fn lighting_preset(&self) -> crate::scene::SpatialLightingPreset {
        match self.space().map_or(0, |s| s.lighting) {
            1 => crate::scene::SpatialLightingPreset::StudioPbr,
            2 => crate::scene::SpatialLightingPreset::CyberRim,
            3 => crate::scene::SpatialLightingPreset::MatteDraft,
            4 => crate::scene::SpatialLightingPreset::None,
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
        let kind = self.kind();
        match n {
            "at" if kind != Kind::Space => return Some(ModelTrack::Vec3(&self.xyz)),
            "offset" if kind != Kind::Space => return Some(ModelTrack::Vec3(&self.offset)),
            "rotate" if kind != Kind::Space => return Some(ModelTrack::Vec3(&self.angles)),
            "metallic" if kind.is_shaded_solid() => {
                return Some(ModelTrack::Scalar(&self.material.as_ref()?.metallic));
            },
            "roughness" if kind.is_shaded_solid() => {
                return Some(ModelTrack::Scalar(&self.material.as_ref()?.roughness));
            },
            "rim" if kind.is_shaded_solid() => {
                return Some(ModelTrack::Scalar(&self.material.as_ref()?.rim));
            },
            "emissive" if kind.is_shaded_solid() => {
                return Some(ModelTrack::Scalar(&self.material.as_ref()?.emissive));
            },
            "pattern_phase" if kind.is_shaded_solid() => {
                return Some(ModelTrack::Scalar(&self.material.as_ref()?.pattern_phase));
            },
            "pattern_speed" if kind.is_shaded_solid() => {
                return Some(ModelTrack::Scalar(&self.material.as_ref()?.pattern_speed));
            },
            _ => {},
        }
        match (&self.data, n) {
            (KindData::Space(s), "size") => s.viewport_size.as_ref().map(ModelTrack::Vec2),
            (KindData::Space(s), "view") => {
                Some(ModelTrack::View(&s.azimuth, &s.pitch, s.inverse_distance.as_ref()))
            },
            (KindData::Space(s), "view.azimuth") => Some(ModelTrack::Scalar(&s.azimuth)),
            (KindData::Space(s), "view.pitch") => Some(ModelTrack::Scalar(&s.pitch)),
            (KindData::Space(s), "view.distance") => {
                Some(ModelTrack::ViewDistance(s.inverse_distance.as_ref()))
            },
            (KindData::Space(s), "look_at") => s.look_at.as_ref().map(ModelTrack::Vec3),
            (KindData::Space(s), "light_dir") => s.light.as_ref().map(ModelTrack::Vec3),
            (KindData::Space(s), "shadows") => s.shadows.as_ref().map(ModelTrack::Bool),
            (KindData::Space(s), "visible") => s.visible.as_ref().map(ModelTrack::Bool),
            (KindData::Space(s), "shadow_bias") => s.shadow_bias.as_ref().map(ModelTrack::Scalar),
            (KindData::Space(s), "fog_density") => {
                Some(ModelTrack::Scalar(&s.fog.as_ref()?.density))
            },
            (KindData::Space(s), "fog_near") => Some(ModelTrack::Scalar(&s.fog.as_ref()?.near)),
            (KindData::Space(s), "fog_far") => Some(ModelTrack::Scalar(&s.fog.as_ref()?.far)),
            (KindData::Space(s), "dof_blur") => Some(ModelTrack::Scalar(&s.dof.as_ref()?.blur)),
            (KindData::Space(s), "dof_focus") => Some(ModelTrack::Scalar(&s.dof.as_ref()?.focus)),
            (KindData::Space(s), "dof_range") => Some(ModelTrack::Scalar(&s.dof.as_ref()?.range)),
            (KindData::Space(s), "silhouette_width") => {
                Some(ModelTrack::Scalar(&s.npr.as_ref()?.width))
            },
            (KindData::Space(s), "crease") => Some(ModelTrack::Scalar(&s.npr.as_ref()?.crease)),
            (KindData::Space(s), "section_normal") => {
                Some(ModelTrack::Vec3(&s.section.as_ref()?.normal))
            },
            (KindData::Space(s), "section_offset") => {
                Some(ModelTrack::Scalar(&s.section.as_ref()?.offset))
            },
            (KindData::Space(s), "section_hatch") => {
                Some(ModelTrack::Bool(&s.section.as_ref()?.hatch))
            },
            (KindData::Group(g), "scale") => Some(ModelTrack::Scalar(&g.scale)),
            (KindData::Group(g), "section_normal") => {
                Some(ModelTrack::Vec3(&g.section.as_ref()?.normal))
            },
            (KindData::Group(g), "section_offset") => {
                Some(ModelTrack::Scalar(&g.section.as_ref()?.offset))
            },
            (KindData::Group(g), "section_hatch") => {
                Some(ModelTrack::Bool(&g.section.as_ref()?.hatch))
            },
            (KindData::Box(b), "size") => Some(ModelTrack::Vec3(&b.dimensions)),
            (KindData::Box(b), "bevel") => Some(ModelTrack::Scalar(&b.bevel)),
            (KindData::Sphere(r), "radius") => Some(ModelTrack::Scalar(r)),
            (KindData::Cylinder(c), "radius") => Some(ModelTrack::Scalar(&c.radius)),
            (KindData::Cylinder(c), "height") => Some(ModelTrack::Scalar(&c.height)),
            (KindData::Cylinder(c), "top_radius") => c.top_radius.as_ref().map(ModelTrack::Scalar),
            (KindData::Tube(t), "radius") => Some(ModelTrack::Scalar(&t.radius)),
            (KindData::Torus(t), "radius") => Some(ModelTrack::Scalar(&t.radius)),
            (KindData::Torus(t), "tube_radius") => Some(ModelTrack::Scalar(&t.tube_radius)),
            (KindData::Torus(t), "segments") => Some(ModelTrack::Scalar(&t.segments)),
            (KindData::Extrude(e), "depth") => Some(ModelTrack::Scalar(&e.depth)),
            (KindData::Extrude(e), "bevel") => Some(ModelTrack::Scalar(&e.bevel)),
            (KindData::Lathe(l), "segments") => Some(ModelTrack::Scalar(&l.segments)),
            (KindData::Lathe(l), "sweep") => Some(ModelTrack::Scalar(&l.sweep)),
            (KindData::Sweep(s), "segments") => Some(ModelTrack::Scalar(&s.segments)),
            (KindData::Sweep(s), "twist") => Some(ModelTrack::Scalar(&s.twist)),
            (KindData::Sweep(s), "taper") => Some(ModelTrack::Scalar(&s.taper)),
            (KindData::Loft(l), "segments") => Some(ModelTrack::Scalar(&l.segments)),
            (KindData::Light(l), "radius") => Some(ModelTrack::Scalar(&l.radius)),
            (KindData::Light(l), "spot_dir") => Some(ModelTrack::Vec3(&l.tracks.direction)),
            (KindData::Light(l), "cone") => Some(ModelTrack::Scalar(&l.tracks.cone)),
            (KindData::Light(l), "penumbra") => Some(ModelTrack::Scalar(&l.tracks.penumbra)),
            (KindData::Light(l), "intensity") => Some(ModelTrack::Scalar(&l.tracks.intensity)),
            (KindData::Line(p) | KindData::Arrow(p) | KindData::Curve(p), "from" | "to") => {
                p.as_deref()?.endpoint(n).map(ModelTrack::Vec3)
            },
            _ => None,
        }
    }

    fn sweep_data(&self) -> Option<&sweep_loft::SweepData> {
        match &self.data {
            KindData::Sweep(s) => Some(s),
            _ => None,
        }
    }

    fn sweep_data_mut(&mut self) -> Option<&mut sweep_loft::SweepData> {
        match &mut self.data {
            KindData::Sweep(s) => Some(s),
            _ => None,
        }
    }

    fn loft_data(&self) -> Option<&sweep_loft::LoftData> {
        match &self.data {
            KindData::Loft(l) => Some(l),
            _ => None,
        }
    }

    fn loft_data_mut(&mut self) -> Option<&mut sweep_loft::LoftData> {
        match &mut self.data {
            KindData::Loft(l) => Some(l),
            _ => None,
        }
    }

    pub(crate) fn has_positive_bevel(&self) -> bool {
        match &self.data {
            KindData::Box(b) => track_ever_positive(&b.bevel),
            KindData::Extrude(e) => track_ever_positive(&e.bevel),
            _ => false,
        }
    }

    pub(crate) fn has_active_surface_pattern(&self) -> bool {
        self.material
            .as_ref()
            .is_some_and(|m| m.pattern != 0 || m.pattern_keys.iter().any(|(_, p)| *p != 0))
    }

    pub(crate) fn is_active_local_light_node(&self) -> bool {
        matches!(
            &self.data,
            KindData::Light(l)
                if track_ever_positive(&l.radius) && track_ever_positive(&l.tracks.intensity)
        )
    }

    pub(super) fn read(&self, n: &str, t: u64) -> Option<Value> {
        if let Some(track) = self.track(n) {
            return Some(track.read(t));
        }
        let kind = self.kind();
        Some(match (n, kind) {
            ("look_at", Kind::Space) => Value::Vec3([0.; 3]),
            ("light_dir", Kind::Space) => Value::Vec3(self.fallback_light_dir().map(f64::from)),
            ("lighting", Kind::Space) => Value::Str(self.lighting_preset().as_str().into()),
            ("clip_viewport", Kind::Space) => {
                Value::Bool(self.space().is_some_and(|s| s.clip_viewport))
            },
            ("shadows", Kind::Space) => Value::Bool(true),
            ("visible", Kind::Space) => Value::Bool(true),
            ("shadow_bias", Kind::Space) => Value::Num(f64::from(DEFAULT_SHADOW_BIAS)),
            (
                "fog_density" | "fog_near" | "fog_far" | "dof_blur" | "dof_focus" | "dof_range"
                | "silhouette_width",
                Kind::Space,
            ) => Value::Num(0.0),
            ("crease", Kind::Space) => Value::Num(35.0_f64.to_radians()),
            ("silhouette_stroke", Kind::Space) => Value::Color(
                self.space()
                    .and_then(|s| s.npr.as_ref())
                    .map_or([0.0; 4], |n| n.stroke.evaluate(t).map(f64::from)),
            ),
            ("fog_color", Kind::Space) => Value::Color(
                self.space()
                    .and_then(|s| s.fog.as_ref())
                    .map_or([0.0; 4], |f| f.color.evaluate(t).map(f64::from)),
            ),
            ("section_cap_color", Kind::Space | Kind::Group) => Value::Color(
                self.section().map_or([0.0; 4], |s| s.cap_color.evaluate(t).map(f64::from)),
            ),
            ("section_hatch", Kind::Space | Kind::Group) => Value::Bool(false),
            ("shade", k) if k.is_shaded_solid() => {
                Value::Str((if self.flat { "flat" } else { "matte" }).into())
            },
            ("metallic" | "rim" | "emissive" | "pattern_phase" | "pattern_speed", k)
                if k.is_shaded_solid() =>
            {
                Value::Num(0.0)
            },
            ("roughness", k) if k.is_shaded_solid() => Value::Num(1.0),
            ("anchor", k) if k.supports_anchor_z() => Value::Str(
                self.anchor_port.as_deref().unwrap_or_else(|| self.anchor_z.as_str()).into(),
            ),
            ("taper", Kind::Tube) => Value::Num(0.0),
            ("top_radius", Kind::Cylinder) => {
                Value::Num(self.radius_track().map_or(1., |r| r.evaluate(t)) as f64)
            },
            ("surface_pattern", k) if k.is_shaded_solid() => Value::Str(
                self.material
                    .as_ref()
                    .map_or("none", |m| m.spatial_pattern_at(t).as_str())
                    .into(),
            ),
            ("double_sided", Kind::Plane) => Value::Bool(self.double_sided()),
            ("orient", _) => Value::Bool(self.orient.unwrap_or(self.at_target_label.is_some())),
            _ => return None,
        })
    }

    pub(super) fn set_at_target(&mut self, target: Option<String>) {
        self.at_target_label = target;
    }

    pub(super) fn at_target(&self) -> Option<&str> {
        self.at_target_label.as_deref()
    }

    pub(super) fn anchor_port(&self) -> Option<&str> {
        self.anchor_port.as_deref()
    }

    pub(super) fn orient(&self) -> Option<bool> {
        self.orient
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
            self.data.latest(),
            self.material.as_deref().and_then(MaterialTracks::latest),
        ]
        .into_iter()
        .flatten()
        .max()
    }
}

#[cfg(test)]
mod size_tests {
    use super::*;

    #[test]
    fn projected_geometry_and_kind_data_stay_compact() {
        assert!(
            std::mem::size_of::<KindData>() <= 16,
            "KindData grew to {} bytes",
            std::mem::size_of::<KindData>()
        );
        assert!(
            std::mem::size_of::<ProjectedGeometry>() <= 160,
            "ProjectedGeometry grew to {} bytes",
            std::mem::size_of::<ProjectedGeometry>()
        );
    }
}
