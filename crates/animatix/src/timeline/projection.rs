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
mod queries;
pub use queries::{SpatialActorBox, SpatialRenderPathInfo};
mod render;
pub(super) use render::SpatialRasterCache;
mod sample;
use sample::{ModelSample, ModelTrack};
mod sampler;
mod surface;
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
    authored: bool,
    light: PropertyTrack<[f32; 3]>,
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
    material: Option<Box<MaterialTracks>>,
}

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
            | "order"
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
            | "look_at"
            | "clip_viewport"
            | "radius"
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
                            && matches!(
                                p.name.as_str(),
                                "func" | "x_domain" | "y_domain" | "resolution"
                            ))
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
    matches!(kind, Kind::Sphere | Kind::Cylinder | Kind::Tube)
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

    pub(super) fn taper_at(&self, t: u64, overrides: Option<crate::timeline::modifier_runtime::ir::NodeOverrides<'_>>) -> f64 {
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
            || self.azimuth_deg.keyframes.len() > 1
            || self.pitch_deg.keyframes.len() > 1
            || self.inverse_distance.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.look_at.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.viewport_size.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.light.keyframes.len() > 1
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
        self.light = track(self.light.evaluate(t));
        if let Some(section) = &mut self.section {
            section.normal = track(section.normal.evaluate(t));
            section.offset = track(section.offset.evaluate(t));
        }
        if let Some(material) = &mut self.material {
            material.freeze(t);
        }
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
            "light_dir" if self.kind == Kind::Space => Some(ModelTrack::Vec3(&self.light)),
            "section_normal" if matches!(self.kind, Kind::Space | Kind::Group) => {
                Some(ModelTrack::Vec3(&self.section.as_ref()?.normal))
            },
            "section_offset" if matches!(self.kind, Kind::Space | Kind::Group) => {
                Some(ModelTrack::Scalar(&self.section.as_ref()?.offset))
            },
            "radius" if matches!(self.kind, Kind::Sphere | Kind::Cylinder | Kind::Tube) => {
                Some(ModelTrack::Scalar(&self.radius))
            },
            "metallic" if matches!(
                self.kind,
                Kind::Box | Kind::Sphere | Kind::Cylinder | Kind::HeightField | Kind::Tube | Kind::Mesh
            ) => Some(ModelTrack::Scalar(&self.material.as_ref()?.metallic)),
            "roughness" if matches!(
                self.kind,
                Kind::Box | Kind::Sphere | Kind::Cylinder | Kind::HeightField | Kind::Tube | Kind::Mesh
            ) => Some(ModelTrack::Scalar(&self.material.as_ref()?.roughness)),
            "rim" if matches!(
                self.kind,
                Kind::Box | Kind::Sphere | Kind::Cylinder | Kind::HeightField | Kind::Tube | Kind::Mesh
            ) => Some(ModelTrack::Scalar(&self.material.as_ref()?.rim)),
            "emissive" if matches!(
                self.kind,
                Kind::Box | Kind::Sphere | Kind::Cylinder | Kind::HeightField | Kind::Tube | Kind::Mesh
            ) => Some(ModelTrack::Scalar(&self.material.as_ref()?.emissive)),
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
            ("order", Kind::Space) => {
                Value::Str((if self.authored { "authored" } else { "depth" }).into())
            },
            ("look_at", Kind::Space) => Value::Vec3([0.; 3]),
            ("clip_viewport", Kind::Space) => Value::Bool(self.clip_viewport),
            (
                "shade",
                Kind::Box
                | Kind::Sphere
                | Kind::Cylinder
                | Kind::HeightField
                | Kind::Tube
                | Kind::Mesh,
            ) => Value::Str((if self.flat { "flat" } else { "matte" }).into()),
            (
                "metallic",
                Kind::Box
                | Kind::Sphere
                | Kind::Cylinder
                | Kind::HeightField
                | Kind::Tube
                | Kind::Mesh,
            ) => Value::Num(0.0),
            (
                "roughness",
                Kind::Box
                | Kind::Sphere
                | Kind::Cylinder
                | Kind::HeightField
                | Kind::Tube
                | Kind::Mesh,
            ) => Value::Num(1.0),
            (
                "rim",
                Kind::Box
                | Kind::Sphere
                | Kind::Cylinder
                | Kind::HeightField
                | Kind::Tube
                | Kind::Mesh,
            ) => Value::Num(0.0),
            (
                "emissive",
                Kind::Box
                | Kind::Sphere
                | Kind::Cylinder
                | Kind::HeightField
                | Kind::Tube
                | Kind::Mesh,
            ) => Value::Num(0.0),
            (
                "pattern_phase",
                Kind::Box
                | Kind::Sphere
                | Kind::Cylinder
                | Kind::HeightField
                | Kind::Tube
                | Kind::Mesh,
            ) => Value::Num(0.0),
            ("taper", Kind::Tube) => Value::Num(0.0),
            (
                "surface_pattern",
                Kind::Box
                | Kind::Sphere
                | Kind::Cylinder
                | Kind::HeightField
                | Kind::Tube
                | Kind::Mesh,
            ) => Value::Str(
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
            self.light.last_keyframe_time(),
            self.section.as_ref().and_then(|section| section.normal.last_keyframe_time()),
            self.section.as_ref().and_then(|section| section.offset.last_keyframe_time()),
            self.radius.last_keyframe_time(),
            self.height.as_ref().and_then(|t| t.last_keyframe_time()),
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
            radius: track(1.),
            height: (kind == Kind::Cylinder).then(|| Box::new(track(1.))),
            mesh: None,
            azimuth_deg: track(ISO[0]),
            pitch_deg: track(ISO[1]),
            inverse_distance: None,
            look_at: None,
            viewport_size: None,
            clip_viewport: false,
            mount: "top".into(),
            double_sided: true,
            flat: false,
            authored: false,
            light: track(math::unit([-0.45, 0.6, 0.85]).map(|v| v as f32)),
            section: None,
            material: None,
        }
    }
    fn set(&mut self, n: &str, v: Value, start: u64, end: u64, e: Easing) -> Result<(), String> {
        match (n, v) {
            ("xyz" | "rotate_deg" | "size", Value::Vec3(a))
                if a.iter().all(|x| (*x as f32).is_finite())
                    && (n != "size" || a.iter().all(|v| (*v as f32) > 0.))
                    && self.kind != Kind::Space =>
            {
                let dest = match n {
                    "xyz" => &mut self.xyz,
                    "rotate_deg" => &mut self.angles,
                    "size" if self.kind == Kind::Box => &mut self.dimensions,
                    _ => return Err("size requires a box".into()),
                };
                write(dest, a.map(|v| v as f32), start, end, e)
            },
            ("radius", Value::Num(v)) if valid_radius(self.kind, v) => {
                write(&mut self.radius, v as f32, start, end, e)
            },
            ("height", Value::Num(v)) if positive_length(v) && self.kind == Kind::Cylinder => {
                let height = self.height.get_or_insert_with(|| Box::new(track(1.)));
                write(height.as_mut(), v as f32, start, end, e)
            },
            ("view", v) if self.kind == Kind::Space => {
                let (mut view, inverse) = view_value(&v)?;
                if matches!(v, Value::Str(_)) {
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
            ("view.azimuth_deg", Value::Num(a)) if self.kind == Kind::Space && finite_f32(a) => {
                write(&mut self.azimuth_deg, a as f32, start, end, e);
            },
            ("view.azimuth_deg", _) if self.kind == Kind::Space => {
                return Err("azimuth_deg must be a finite number".into());
            },
            ("view.pitch_deg", Value::Num(p))
                if self.kind == Kind::Space && finite_f32(p) && p.abs() <= 90. =>
            {
                write(&mut self.pitch_deg, p as f32, start, end, e);
            },
            ("view.pitch_deg", _) if self.kind == Kind::Space => {
                return Err("pitch_deg must be a finite number within -90..90".into());
            },
            ("view.distance", Value::Num(d)) if self.kind == Kind::Space => {
                let inverse = view::inverse_distance(d)
                    .ok_or("perspective distance must be positive and finite")?;
                let distance = self.inverse_distance.get_or_insert_with(|| Box::new(track(0.)));
                write(distance, inverse, start, end, e);
            },
            ("view.distance", _) if self.kind == Kind::Space => {
                return Err("perspective distance must be positive and finite".into());
            },
            ("mount", Value::Str(s))
                if self.kind == Kind::Plane && (s == "camera" || Pose::face(&s).is_some()) =>
            {
                self.mount = s.to_string()
            },
            ("double_sided", Value::Bool(b)) if self.kind == Kind::Plane => self.double_sided = b,
            ("order", Value::Str(s))
                if self.kind == Kind::Space && matches!(s.as_str(), "authored" | "depth") =>
            {
                self.authored = s == "authored"
            },
            ("clip_viewport", Value::Bool(b)) if self.kind == Kind::Space => {
                self.clip_viewport = b;
            },
            ("size", Value::Vec2(a))
                if self.kind == Kind::Space && a.iter().all(|v| positive_length(*v)) =>
            {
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
            ("look_at", Value::Vec3(a))
                if self.kind == Kind::Space && a.iter().all(|v| finite_f32(*v)) =>
            {
                let v = a.map(|x| x as f32);
                let look_at = self.look_at.get_or_insert_with(|| Box::new(track([0.; 3])));
                write(look_at, v, start, end, e);
            },
            ("shade", Value::Str(s))
                if matches!(
                    self.kind,
                    Kind::Sphere
                        | Kind::Box
                        | Kind::Cylinder
                        | Kind::HeightField
                        | Kind::Tube
                        | Kind::Mesh
                ) && matches!(s.as_str(), "flat" | "matte") =>
            {
                self.flat = s == "flat"
            },
            ("metallic" | "roughness" | "rim" | "emissive" | "pattern_phase" | "taper", Value::Num(val))
                if (n != "taper" || self.kind == Kind::Tube)
                    && matches!(
                        self.kind,
                        Kind::Sphere
                            | Kind::Box
                            | Kind::Cylinder
                            | Kind::HeightField
                            | Kind::Tube
                            | Kind::Mesh
                    )
                    && finite_f32(val) =>
            {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                match n {
                    "metallic" => write(&mut mat.metallic, (val as f32).clamp(0.0, 1.0), start, end, e),
                    "roughness" => write(&mut mat.roughness, (val as f32).clamp(0.0, 1.0), start, end, e),
                    "rim" => write(&mut mat.rim, (val as f32).clamp(0.0, 2.0), start, end, e),
                    "emissive" => write(&mut mat.emissive, (val as f32).clamp(0.0, 3.0), start, end, e),
                    "pattern_phase" => write(&mut mat.pattern_phase, val as f32, start, end, e),
                    "taper" => write(&mut mat.taper, (val as f32).clamp(0.0, 1.0), start, end, e),
                    _ => unreachable!(),
                }
            },
            ("surface_pattern", Value::Str(s))
                if matches!(
                    self.kind,
                    Kind::Sphere
                        | Kind::Box
                        | Kind::Cylinder
                        | Kind::HeightField
                        | Kind::Tube
                        | Kind::Mesh
                ) =>
            {
                let pat = crate::scene::SpatialPattern::parse(&s).ok_or_else(|| {
                    "surface_pattern must be one of none, brushed, grain, grid, marble, trail, dashed, pulse, star, or magma".to_string()
                })?;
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
            ("light_dir", Value::Vec3(a))
                if self.kind == Kind::Space
                    && math::dot(a, a).is_finite()
                    && math::dot(a, a) > 0. =>
            {
                write(&mut self.light, math::unit(a).map(|v| v as f32), start, end, e);
            },
            ("section_normal", Value::Vec3(a))
                if matches!(self.kind, Kind::Space | Kind::Group)
                    && a.iter().all(|n| n.is_finite())
                    && a.iter().any(|component| *component != 0.) =>
            {
                // Scaling first keeps the normalization valid across the full
                // finite input range, including very small direction vectors.
                let largest = a.iter().fold(0_f64, |m, n| m.max(n.abs()));
                let unit_normal = math::unit(a.map(|n| n / largest)).map(|v| v as f32);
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
            ("section_offset", Value::Num(offset))
                if matches!(self.kind, Kind::Space | Kind::Group) && finite_f32(offset) =>
            {
                let section =
                    self.section.as_mut().ok_or("section_offset requires section_normal")?;
                write(&mut section.offset, offset as f32, start, end, e)
            },
            _ => return Err(format!("invalid {n} for {:?} in this coordinate space", self.kind)),
        }
        Ok(())
    }
}
impl Timeline {
    /// Whether the containing spatial hierarchy uses authored paint order.
    /// Build-time property validation uses this before render sampling so an
    /// unsupported hidden-stroke declaration gets a source diagnostic.
    pub(super) fn has_authored_space_ancestor(&self, parent_label: Option<&str>) -> bool {
        let Some(mut id) = parent_label.and_then(|label| self.world.get_id(label)) else {
            return false;
        };
        loop {
            if self
                .world
                .geometry(id)
                .projection
                .as_deref()
                .is_some_and(|geometry| geometry.kind == Kind::Space && geometry.authored)
            {
                return true;
            }
            let Some(parent) = self.world.hierarchy(id).parent else {
                break;
            };
            id = parent;
        }
        false
    }

    pub(super) fn child_coordinate_domain(
        &self,
        parent: EntityId,
    ) -> animatix_core::spatial::Domain {
        role_for_type(self.world.actor_type(parent))
            .child_domain()
            .or_else(|| self.world.placement_domain(parent))
            .unwrap_or_default()
    }
    pub(super) fn spatial_declaration(
        &mut self,
        label: &str,
        ty: &str,
        props: &[Property],
        t: f64,
        diag: &mut Vec<Diagnostic>,
    ) -> Option<ProjectedGeometry> {
        let old = self
            .world
            .get_id(label)
            .and_then(|id| self.world.geometry(id).projection.as_deref());
        if ty == "Group" {
            for p in props {
                let tip = match p.name.as_str() {
                    "pitch_deg" => {
                        "Replace Group.pitch_deg with Space3D and view:ortho(pitch_deg:…)"
                    },
                    "plane_z" => {
                        "Replace Group.plane_z with a Plane inside Space3D and xyz:(0,0,height)"
                    },
                    _ => continue,
                };
                diag.push(error(label, tip).with_byte_span(p.value_span));
            }
        }
        let domain = self.env.spatial_domain;
        use animatix_core::actor_query::{Slot, Support};
        let placement_error = match Slot::root(Some(domain)).accepts(ty) {
            Support::Denied(reason) => Some(reason.message()),
            // Extension primitives retain the legacy planar placement rules.
            Support::Unknown => domain.placement_error(ty),
            Support::Allowed => None,
        };
        if let Some(message) = placement_error {
            diag.push(error(label, message));
            return None;
        }
        let role = role_for_type(ty);
        let kind = match (domain, role) {
            (_, SpatialRole::Space) => Kind::Space,
            (Domain::Model, SpatialRole::Group) => Kind::Group,
            (Domain::Model, SpatialRole::Anchor) => Kind::Anchor,
            (Domain::Model, SpatialRole::Plane) => Kind::Plane,
            (Domain::Model, SpatialRole::Sphere) => Kind::Sphere,
            (Domain::Model, SpatialRole::Box) => Kind::Box,
            (Domain::Model, SpatialRole::Cylinder) => Kind::Cylinder,
            (Domain::Model, SpatialRole::Line) => Kind::Line,
            (Domain::Model, SpatialRole::Arrow) => Kind::Arrow,
            (Domain::Model, SpatialRole::Curve) => Kind::Curve,
            (Domain::Model, SpatialRole::Tube) => Kind::Tube,
            (Domain::Model, SpatialRole::HeightField) => Kind::HeightField,
            (Domain::Model, SpatialRole::Mesh) => Kind::Mesh,
            _ => {
                for p in props.iter().filter(|p| spatial_key(&p.name) && p.name != "radius") {
                    diag.push(error(label, format!("{} requires a model-space actor", p.name)));
                }
                return None;
            },
        };
        let mut g = old.cloned().unwrap_or_else(|| ProjectedGeometry::new(kind));
        let env = self.build_eval_env(t as u64);
        let ordered_props = props
            .iter()
            .filter(|p| p.name == "section_normal")
            .chain(props.iter().filter(|p| p.name != "section_normal"));
        for p in ordered_props {
            if kind != Kind::Space
                && let Some(message) = animatix_core::spatial::Domain::Model.property_error(&p.name)
            {
                diag.push(error(label, message).with_byte_span(p.value_span));
                continue;
            }
            if spatial_key(&p.name) || owns_dimension(kind, &p.name) {
                if old.is_some()
                    && t > 0.
                    && matches!(
                        p.name.as_str(),
                        "mount" | "double_sided" | "shade" | "order" | "clip_viewport"
                    )
                {
                    // Synthetic box faces are redeclared by their owner.
                    let current = g.read(&p.name, t as u64);
                    if current != super::evaluate_expr(&p.value, &env).ok() {
                        diag.push(
                            error(label, format!("{} is fixed on first declaration", p.name))
                                .with_byte_span(p.value_span),
                        );
                    }
                    continue;
                }
                let result = super::evaluate_expr(&p.value, &env)
                    .map_err(|e| e.to_string())
                    .and_then(|v| g.set(&p.name, v, t as u64, t as u64, Easing::Linear));
                if let Err(e) = result {
                    diag.push(error(label, e).with_byte_span(p.value_span));
                }
            }
        }
        if role.model_stroke() {
            match plot::ModelPath::declare(g.path.as_ref(), role, props, &env, t as u64) {
                Ok(path) => g.path = Some(path),
                Err(message) => diag.push(error(label, message)),
            }
        }
        if role == SpatialRole::Tube {
            match tube::Tube::declare(g.tube.as_deref(), props, &env, t as u64) {
                Ok(tube) => g.tube = Some(Box::new(tube)),
                Err(message) => diag.push(error(label, message)),
            }
        }
        if kind == Kind::HeightField {
            match surface::SurfacePlot::declare(g.surface.as_deref(), props, &env, t as u64) {
                Ok(surface) => g.surface = Some(Box::new(surface)),
                Err(message) => diag.push(error(label, message)),
            }
        }
        if old.is_none() {
            let required: &[&str] = match kind {
                Kind::Sphere => &["radius"],
                Kind::Box => &["size"],
                Kind::Cylinder => &["radius", "height"],
                Kind::Tube => &["radius"],
                _ => &[],
            };
            for &n in required {
                if !props.iter().any(|p| p.name == n) {
                    diag.push(error(label, format!("{ty} requires {n}")));
                }
            }
        }
        if kind == Kind::Mesh {
            self.declare_mesh(&mut g, label, props, &env, diag);
        }
        Some(g)
    }
    fn model_sample(
        &self,
        id: EntityId,
        t: u64,
        overrides: crate::timeline::modifier_runtime::ir::FrameOverridesRef<'_>,
    ) -> Option<ModelSample> {
        let g = self.world.geometry(id).projection.as_ref()?;
        let default_light = math::unit([-0.45, 0.6, 0.85]);
        let normalize_dir = |raw: [f32; 3], fallback: V3| -> V3 {
            let v = raw.map(f64::from);
            let len_sq = math::dot(v, v);
            if len_sq.is_finite() && len_sq > 1e-12 {
                math::unit(v)
            } else {
                fallback
            }
        };
        let mut s = ModelSample {
            xyz: g.xyz.evaluate(t).map(f64::from),
            angles: g.angles.evaluate(t).map(f64::from),
            dimensions: g.dimensions.evaluate(t),
            view: [g.azimuth_deg.evaluate(t), g.pitch_deg.evaluate(t)],
            inverse_distance: g.inverse_distance.as_ref().map_or(0., |track| track.evaluate(t)),
            look_at: g.look_at.as_ref().map_or([0.; 3], |track| track.evaluate(t).map(f64::from)),
            viewport_size: g.viewport_size.as_ref().map(|track| track.evaluate(t).map(f64::from)),
            radius: g.radius.evaluate(t),
            height: g.height.as_ref().map_or(1., |h| h.evaluate(t)),
            light_dir: normalize_dir(g.light.evaluate(t), default_light),
            section_normal: g
                .section
                .as_ref()
                .map(|section| normalize_dir(section.normal.evaluate(t), [0., 0., 1.])),
            section_offset: g.section.as_ref().map(|section| section.offset.evaluate(t)),
            material: g.material.as_ref().map_or_else(
                crate::scene::SpatialMaterial::default,
                |m| crate::scene::SpatialMaterial {
                    metallic: m.metallic.evaluate(t),
                    roughness: m.roughness.evaluate(t),
                    rim: m.rim.evaluate(t),
                    emissive: m.emissive.evaluate(t),
                    pattern: m.spatial_pattern_at(t),
                    pattern_phase: m.pattern_phase.evaluate(t),
                },
            ),
        };
        if let Some(map) = overrides.get_by_id(&self.world, id) {
            // Apply whole-view overrides before sub-field overrides so ordering is deterministic.
            let mut apply_pair = |key: &str, value: &Value| -> Result<(), ()> {
                if let Err(message) = s.apply(g.kind, key, value) {
                    let diagnostic = Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Render,
                        format!("{message} at {t}ms"),
                    )
                    .with_subject(format!("{}.{key}", self.world.label(id).unwrap_or("")));
                    let mut diagnostics = self.eval_caches.runtime_diagnostics.borrow_mut();
                    if !diagnostics.contains(&diagnostic) {
                        diagnostics.push(diagnostic);
                    }
                    return Err(());
                }
                Ok(())
            };
            if let Some(view) = map.get("view")
                && apply_pair("view", view).is_err()
            {
                return None;
            }
            let mut failed = false;
            map.for_each(|key, value| {
                if !failed && key != "view" && apply_pair(key, value).is_err() {
                    failed = true;
                }
            });
            if failed {
                return None;
            }
        }
        Some(s)
    }
    fn model_pose_at(
        &self,
        id: EntityId,
        t: u64,
        overrides: crate::timeline::modifier_runtime::ir::FrameOverridesRef<'_>,
    ) -> Option<(Camera, Pose, Pose)> {
        let g = self.world.geometry(id).projection.as_ref()?;
        let s = self.model_sample(id, t, overrides)?;
        if g.kind == Kind::Space {
            return Some((s.camera(), s.root_pose(), Pose::ID));
        }
        let parent = self.world.hierarchy(id).parent?;
        let (cam, par, _) = self.model_pose_at(parent, t, overrides)?;
        let owner = self
            .world
            .geometry(parent)
            .projection
            .as_ref()
            .filter(|g| g.kind.has_faces())
            .and_then(|g| self.model_sample(parent, t, overrides)?.face_owner(g.kind));
        Some((cam, s.placed(g, par, owner, cam), par))
    }
    pub(super) fn inject_build_face_members(
        &self,
        id: EntityId,
        label: &str,
        t: u64,
        env: &mut Environment,
    ) {
        let role = role_for_type(self.world.actor_type(id));
        let marker = if role == SpatialRole::Cylinder {
            "$cylinder"
        } else {
            "$box"
        };
        env.set(&format!("{label}.{marker}"), Value::Bool(true));
        let empty = super::modifier_runtime::ir::FrameOverridesRef::Empty;
        let frame = Self::point_query_frame(t, self.canvas_dimensions(), empty);
        for name in role.face_slots() {
            let face = format!("{label}.faces.{name}");
            if let Some(id) = self.world.get_id(&face) {
                env.set(&face, Value::ActorRef(super::plan_value::ActorRef::caller(face.as_str())));
                let p = self.actor_point_transform(id, &frame, false).0 * kurbo::Point::ORIGIN;
                env.set(&format!("{face}.center"), Value::Vec2([p.x, p.y]));
            }
        }
    }
}
