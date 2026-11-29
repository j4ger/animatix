//! Local model coordinates owned by spatial entities, sampled at the requested time.
use super::{
    Diagnostic, DiagnosticCode, DiagnosticPhase, Easing, EntityId, Environment, EvalError,
    Interpolate, PropertyTrack, Timeline, Value,
};
use crate::ast::{Expr, InlineItem, Property};
use animatix_core::spatial::{Domain, SpatialRole, role_for_type};
use std::{borrow::Cow, sync::Arc};
mod contact;
mod materials;
mod math;
mod plot;
mod render;
mod sampler;
mod surface;
use super::modifier_runtime::ir::ModifierOverrides;
use kurbo::Affine;
use math::{Camera, Pose, V3, add, sub};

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
    view: PropertyTrack<[f32; 2]>,
    mount: String,
    double_sided: bool,
    flat: bool,
    authored: bool,
    light: [f64; 3],
    #[cfg_attr(feature = "serde", serde(default))]
    path: Option<plot::ModelPath>,
    #[cfg_attr(feature = "serde", serde(default))]
    surface: Option<Box<surface::SurfacePlot>>,
    #[cfg_attr(feature = "serde", serde(default))]
    height: Option<Box<PropertyTrack<f32>>>,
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
    if seed != end {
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
const ISO: [f32; 2] = [45., 35.26439];
fn preset(s: &str) -> Option<[f32; 2]> {
    Some(match s {
        "iso" => ISO,
        "front" => [0., 0.],
        "right" => [90., 0.],
        "back" => [180., 0.],
        "left" => [-90., 0.],
        "top" => [0., 90.],
        "bottom" => [0., -90.],
        _ => return None,
    })
}
pub(super) fn register(env: &mut Environment) {
    env.set(
        "face",
        Value::NativeFn(Arc::new(|args, env| {
            let [Value::ActorRef(actor), Value::Str(name)] = args else {
                return Err(EvalError::TypeMismatch(
                    "face expects a Box3D or Cylinder and face name".into(),
                ));
            };
            if !animatix_core::spatial::FACES.contains(&name.as_str()) {
                return Err(EvalError::TypeMismatch("unknown box face".into()));
            }
            if env.get_ref(&format!("{}.$box", actor.label())).is_none() {
                if env.get_ref(&format!("{}.$cylinder", actor.label())).is_none() {
                    return Err(EvalError::TypeMismatch(
                        "face requires a declared Box3D or Cylinder".into(),
                    ));
                }
                if !SpatialRole::Cylinder.face_slots().contains(&name.as_str()) {
                    return Err(EvalError::TypeMismatch(
                        "Cylinder has top and bottom faces".into(),
                    ));
                }
            }
            Ok(Value::ActorRef(actor.child(name)))
        })),
    );
    env.set(
        "face_center",
        Value::NativeFn(Arc::new(|args, env| {
            let [Value::ActorRef(actor), Value::Str(name)] = args else {
                return Err(EvalError::TypeMismatch(
                    "face_center expects a Box3D or Cylinder and face name".into(),
                ));
            };
            let child = actor.child(name);
            env.get_ref(&format!("{}.$face_center", child.label())).cloned().ok_or_else(|| {
                EvalError::TypeMismatch(
                    "face_center requires a named face on a sampled Box3D or Cylinder".into(),
                )
            })
        })),
    );
    env.set(
        "ortho",
        Value::NativeFn(Arc::new(|args, _| {
            let [a, p] = args else {
                return Err(EvalError::TypeMismatch(
                    "ortho expects azimuth_deg and pitch_deg".into(),
                ));
            };
            let angle = |v: &Value| match v {
                Value::Num(n) if n.is_finite() => Ok(*n),
                Value::Null => Ok(0.),
                _ => Err(EvalError::TypeMismatch("camera angles must be finite".into())),
            };
            let pitch = angle(p)?;
            if pitch.abs() > 90. {
                return Err(EvalError::TypeMismatch("pitch_deg must be within -90..90".into()));
            }
            Ok(Value::Vec2([angle(a)?, pitch]))
        })),
    );
}
fn spatial_key(n: &str) -> bool {
    matches!(
        n,
        "xyz"
            | "rotate_deg"
            | "view"
            | "order"
            | "mount"
            | "double_sided"
            | "shade"
            | "light_dir"
            | "radius"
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
                        || plot == SpatialRole::Box && p.name == "size"
                        || plot == SpatialRole::Cylinder && p.name == "height"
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
/// Width and height of a drawing surface, measured along its own axes.
pub(super) fn face_size(face: &str, [width, depth, height]: [f64; 3]) -> [f64; 2] {
    match face {
        "front" | "back" => [width, height],
        "right" | "left" => [depth, height],
        _ => [width, depth],
    }
}
pub(super) fn face_slots<'a>(
    ty: &str,
    label: &str,
    items: &'a [InlineItem],
    dimensions: Option<[f64; 3]>,
    diag: &mut Vec<Diagnostic>,
) -> Cow<'a, [InlineItem]> {
    let faces = role_for_type(ty).face_slots();
    if faces.is_empty() {
        return Cow::Borrowed(items);
    }
    let mut artwork = std::collections::HashMap::new();
    for item in items {
        if let InlineItem::SlotFill { slot, items } = item
            && faces.contains(&slot.as_str())
            && artwork.insert(slot.as_str(), items.as_slice()).is_none()
        {
            continue;
        }
        diag.push(error(label, format!("{ty} expects each supported face slot at most once")));
    }
    let children = faces
        .iter()
        .map(|&slot| {
            let [width, height] = face_size(slot, dimensions.unwrap_or([1.; 3]));
            InlineItem::Labeled {
                label: format!("{label}.{slot}"),
                array_index: None,
                ty: "Plane".into(),
                props: vec![
                    Property::new("mount", Expr::Str(slot.into())),
                    Property::new("size", Expr::Tuple(vec![Expr::Num(width), Expr::Num(height)])),
                    Property::new("double_sided", Expr::Bool(false)),
                ],
                modifiers: vec![],
                children: artwork.remove(slot).unwrap_or_default().to_vec(),
            }
        })
        .collect();
    Cow::Owned(children)
}
#[derive(Clone, Copy)]
struct ModelSample {
    xyz: [f64; 3],
    angles: [f64; 3],
    dimensions: [f32; 3],
    radius: f32,
    height: f32,
    view: [f32; 2],
}

impl ModelSample {
    fn face_owner(self, kind: Kind) -> Option<[f32; 3]> {
        match kind {
            Kind::Box => Some(self.dimensions),
            Kind::Cylinder => Some([2. * self.radius, 2. * self.radius, self.height]),
            _ => None,
        }
    }

    fn local_pose(&self, g: &ProjectedGeometry, owner: Option<[f32; 3]>) -> Pose {
        let mut pose = Pose::rigid(self.xyz, self.angles);
        if g.kind == Kind::Plane && g.mount != "camera" {
            let face = Pose::face(&g.mount).expect("validated plane mount");
            if let Some(dim) = owner {
                pose.o = add(pose.o, std::array::from_fn(|i| face.n[i] * dim[i] as f64 * 0.5));
            }
            pose = pose.compose(face);
        }
        pose
    }
    fn placed(
        &self,
        g: &ProjectedGeometry,
        parent: Pose,
        owner: Option<[f32; 3]>,
        camera: Camera,
    ) -> Pose {
        let mut pose = parent.compose(self.local_pose(g, owner));
        if g.kind == Kind::Plane && g.mount == "camera" {
            pose.u = camera.right;
            pose.v = camera.down;
            pose.n = camera.eye;
        }
        pose
    }
    fn apply(&mut self, kind: Kind, key: &str, value: &Value) -> Result<(), &'static str> {
        match (key, value) {
            ("xyz" | "rotate_deg", Value::Vec3(v))
                if kind != Kind::Space && v.iter().all(|n| (*n as f32).is_finite()) =>
            {
                if key == "xyz" {
                    self.xyz = *v;
                } else {
                    self.angles = *v;
                }
            },
            ("size", Value::Vec3(v))
                if kind == Kind::Box
                    && v.iter().all(|n| (*n as f32).is_finite() && (*n as f32) > 0.) =>
            {
                self.dimensions = v.map(|n| n as f32)
            },
            ("radius", Value::Num(r)) if valid_radius(kind, *r) => self.radius = *r as f32,
            ("height", Value::Num(h)) if kind == Kind::Cylinder && positive_length(*h) => {
                self.height = *h as f32
            },
            ("height", _) if kind == Kind::Cylinder => {
                return Err("expected positive finite height");
            },
            ("view", Value::Vec2(v))
                if kind == Kind::Space
                    && v.iter().all(|n| (*n as f32).is_finite())
                    && v[1].abs() <= 90. =>
            {
                self.view = v.map(|n| n as f32)
            },
            ("view", Value::Str(s)) if kind == Kind::Space => {
                self.view = preset(s).ok_or("unknown view preset")?
            },
            ("xyz" | "rotate_deg" | "view" | "radius", _) => {
                return Err("invalid spatial override");
            },
            ("size", _) if kind == Kind::Box => {
                return Err("expected positive finite box dimensions");
            },
            _ => {},
        }
        Ok(())
    }
}

fn positive_length(v: f64) -> bool {
    (v as f32).is_finite() && (v as f32) > 0.
}

fn valid_radius(kind: Kind, radius: f64) -> bool {
    matches!(kind, Kind::Sphere | Kind::Cylinder)
        && positive_length(radius)
        && (kind != Kind::Cylinder || positive_length(2. * radius))
}

fn owns_dimension(kind: Kind, name: &str) -> bool {
    matches!((kind, name), (Kind::Box, "size") | (Kind::Cylinder, "height"))
}

fn cylinder_extent(pose: Pose, radius: f64, half_height: f64, v: V3) -> f64 {
    radius * math::dot(v, pose.u).hypot(math::dot(v, pose.v))
        + half_height * math::dot(v, pose.n).abs()
}

enum ModelTrack<'a> {
    Scalar(&'a PropertyTrack<f32>),
    Vec2(&'a PropertyTrack<[f32; 2]>),
    Vec3(&'a PropertyTrack<[f32; 3]>),
}

impl ModelTrack<'_> {
    fn times(&self) -> Vec<u64> {
        match self {
            Self::Scalar(t) => t.keyframes.keys().copied().collect(),
            Self::Vec2(t) => t.keyframes.keys().copied().collect(),
            Self::Vec3(t) => t.keyframes.keys().copied().collect(),
        }
    }
    fn easing(&self, t: u64) -> Option<Easing> {
        match self {
            Self::Scalar(track) => track.keyframes.get(&t).map(|k| k.1),
            Self::Vec2(track) => track.keyframes.get(&t).map(|k| k.1),
            Self::Vec3(track) => track.keyframes.get(&t).map(|k| k.1),
        }
    }
    fn animating(&self, time: u64) -> bool {
        match self {
            Self::Scalar(t) => t.is_currently_animating(time),
            Self::Vec2(t) => t.is_currently_animating(time),
            Self::Vec3(t) => t.is_currently_animating(time),
        }
    }
    fn read(&self, time: u64) -> Value {
        match self {
            Self::Scalar(t) => Value::Num(t.evaluate(time) as f64),
            Self::Vec2(t) => Value::Vec2(t.evaluate(time).map(f64::from)),
            Self::Vec3(t) => Value::Vec3(t.evaluate(time).map(f64::from)),
        }
    }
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

    pub(super) fn is_space(&self) -> bool {
        self.kind == Kind::Space
    }

    pub(super) fn model_endpoint(&self, name: &str) -> bool {
        self.path.as_ref().is_some_and(|path| path.endpoint(name).is_some())
    }

    pub(super) fn frame_override_support(&self, name: &str) -> Option<bool> {
        match self.kind {
            Kind::Curve => match name {
                "func" => Some(true),
                "kind" | "t_domain" | "tolerance" | "max_depth" => Some(false),
                _ => None,
            },
            Kind::HeightField => match name {
                "func" => Some(true),
                "x_domain" | "y_domain" | "resolution" => Some(false),
                _ => None,
            },
            Kind::Line | Kind::Arrow if matches!(name, "from" | "to") => Some(true),
            Kind::Cylinder if name == "height" => Some(true),
            _ => None,
        }
    }

    pub(super) fn has_model_sampler(&self) -> bool {
        matches!(self.kind, Kind::Curve | Kind::HeightField)
    }
    pub(super) fn animated(&self) -> bool {
        if self.path.as_ref().is_some_and(|path| path.animated())
            || self.surface.as_ref().is_some_and(|surface| surface.animated())
        {
            return true;
        }
        self.xyz.keyframes.len() > 1
            || self.angles.keyframes.len() > 1
            || self.dimensions.keyframes.len() > 1
            || self.radius.keyframes.len() > 1
            || self.height.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.view.keyframes.len() > 1
    }
    pub(super) fn freeze(&mut self, t: u64) {
        if let Some(path) = &mut self.path {
            path.freeze(t);
        }
        if let Some(surface) = &mut self.surface {
            surface.freeze(t);
        }
        self.xyz = track(self.xyz.evaluate(t));
        self.angles = track(self.angles.evaluate(t));
        self.dimensions = track(self.dimensions.evaluate(t));
        self.radius = track(self.radius.evaluate(t));
        if let Some(height) = &mut self.height {
            **height = track(height.evaluate(t));
        }
        self.view = track(self.view.evaluate(t));
    }
    fn track(&self, n: &str) -> Option<ModelTrack<'_>> {
        match n {
            "xyz" if self.kind != Kind::Space => Some(ModelTrack::Vec3(&self.xyz)),
            "rotate_deg" if self.kind != Kind::Space => Some(ModelTrack::Vec3(&self.angles)),
            "size" if self.kind == Kind::Box => Some(ModelTrack::Vec3(&self.dimensions)),
            "view" if self.kind == Kind::Space => Some(ModelTrack::Vec2(&self.view)),
            "radius" if matches!(self.kind, Kind::Sphere | Kind::Cylinder) => {
                Some(ModelTrack::Scalar(&self.radius))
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
            ("order", Kind::Space) => {
                Value::Str((if self.authored { "authored" } else { "depth" }).into())
            },
            ("light_dir", Kind::Space) => Value::Vec3(self.light),
            ("shade", Kind::Box | Kind::Sphere | Kind::Cylinder | Kind::HeightField) => {
                Value::Str((if self.flat { "flat" } else { "matte" }).into())
            },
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
            self.view.last_keyframe_time(),
            self.radius.last_keyframe_time(),
            self.height.as_ref().and_then(|t| t.last_keyframe_time()),
            self.dimensions.last_keyframe_time(),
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
            xyz: track([0.; 3]),
            angles: track([0.; 3]),
            dimensions: track([1.; 3]),
            radius: track(1.),
            height: (kind == Kind::Cylinder).then(|| Box::new(track(1.))),
            view: track(ISO),
            mount: "top".into(),
            double_sided: true,
            flat: false,
            authored: false,
            light: math::unit([-0.45, 0.6, 0.85]),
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
                let view = match v {
                    Value::Vec2(a)
                        if a.iter().all(|v| (*v as f32).is_finite()) && a[1].abs() <= 90. =>
                    {
                        a.map(|v| v as f32)
                    },
                    Value::Str(s) => {
                        let mut a = preset(&s).ok_or("unknown view preset")?;
                        let prev = self.view.evaluate(start)[0];
                        let d = (a[0] - prev).rem_euclid(360.);
                        a[0] = prev + if d > 180. { d - 360. } else { d };
                        a
                    },
                    _ => return Err("view expects a preset or ortho(...)".into()),
                };
                write(&mut self.view, view, start, end, e);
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
            ("shade", Value::Str(s))
                if matches!(
                    self.kind,
                    Kind::Sphere | Kind::Box | Kind::Cylinder | Kind::HeightField
                ) && matches!(s.as_str(), "flat" | "matte") =>
            {
                self.flat = s == "flat"
            },
            ("light_dir", Value::Vec3(a))
                if self.kind == Kind::Space
                    && math::dot(a, a).is_finite()
                    && math::dot(a, a) > 0. =>
            {
                self.light = math::unit(a)
            },
            _ => return Err(format!("invalid {n} for {:?} in this coordinate space", self.kind)),
        }
        Ok(())
    }
}
impl Timeline {
    pub(super) fn child_coordinate_domain(
        &self,
        mut parent: EntityId,
    ) -> animatix_core::spatial::Domain {
        loop {
            if let Some(domain) = role_for_type(self.world.actor_type(parent)).child_domain() {
                return domain;
            }
            let Some(next) = self.world.hierarchy(parent).parent else {
                return Domain::Canvas;
            };
            parent = next;
        }
    }
    pub(super) fn spatial_declaration(
        &self,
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
        if let Some(message) = domain.placement_error(ty) {
            diag.push(error(label, message));
            return None;
        }
        let role = role_for_type(ty);
        let kind = match (domain, role) {
            (_, SpatialRole::Space) => Kind::Space,
            (Domain::Model, SpatialRole::Group) => Kind::Group,
            (Domain::Model, SpatialRole::Plane) => Kind::Plane,
            (Domain::Model, SpatialRole::Sphere) => Kind::Sphere,
            (Domain::Model, SpatialRole::Box) => Kind::Box,
            (Domain::Model, SpatialRole::Cylinder) => Kind::Cylinder,
            (Domain::Model, SpatialRole::Line) => Kind::Line,
            (Domain::Model, SpatialRole::Arrow) => Kind::Arrow,
            (Domain::Model, SpatialRole::Curve) => Kind::Curve,
            (Domain::Model, SpatialRole::HeightField) => Kind::HeightField,
            _ => {
                for p in props.iter().filter(|p| spatial_key(&p.name) && p.name != "radius") {
                    diag.push(error(label, format!("{} requires a model-space actor", p.name)));
                }
                return None;
            },
        };
        let mut g = old.cloned().unwrap_or_else(|| ProjectedGeometry::new(kind));
        let env = self.build_eval_env(t as u64);
        for p in props {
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
                        "mount" | "light_dir" | "double_sided" | "shade" | "order"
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
                _ => &[],
            };
            for &n in required {
                if !props.iter().any(|p| p.name == n) {
                    diag.push(error(label, format!("{ty} requires {n}")));
                }
            }
        }
        Some(g)
    }
    pub(super) fn write_spatial_assignment(
        &mut self,
        id: EntityId,
        n: &str,
        expr: &Expr,
        env: &Environment,
        start: u64,
        end: u64,
        e: Easing,
        blend: super::plot::FuncBlendMode,
        diag: &mut Vec<Diagnostic>,
    ) -> bool {
        let label = self.world.label(id).unwrap_or("").to_owned();
        let Some(g) = self.world.geometry_mut(id).projection.as_deref_mut() else {
            if spatial_key(n) && n != "radius" {
                diag.push(error(&label, format!("{n} requires a spatial actor")));
                return true;
            }
            return false;
        };
        if n == "func"
            && (g.path.is_some() || g.surface.is_some())
            && matches!(blend, super::plot::FuncBlendMode::Opacity)
        {
            diag.push(error(&label, "Model functions support blend: output"));
            return true;
        }
        if let Some(path) = &mut g.path
            && path.owns(n)
        {
            let result = super::evaluate_expr(expr, env)
                .map_err(|e| e.to_string())
                .and_then(|v| path.assign(n, v, start, end, e));
            if let Err(message) = result {
                diag.push(error(&label, message));
            }
            return true;
        }
        if let Some(surface) = &mut g.surface
            && matches!(n, "func" | "x_domain" | "y_domain" | "resolution")
        {
            let result = super::evaluate_expr(expr, env)
                .map_err(|e| e.to_string())
                .and_then(|value| surface.assign(n, value, start, end, e));
            if let Err(message) = result {
                diag.push(error(&label, message));
            }
            return true;
        }
        if !spatial_key(n) && !owns_dimension(g.kind, n) {
            if g.kind != Kind::Space
                && let Some(message) = animatix_core::spatial::Domain::Model.property_error(n)
            {
                diag.push(error(&label, message));
                return true;
            }
            return false;
        }
        let result = super::evaluate_expr(expr, env).map_err(|e| e.to_string()).and_then(|v| {
            if matches!(n, "order" | "mount" | "double_sided" | "shade" | "light_dir") {
                return Err(format!("{n} is a declaration property"));
            }
            g.set(n, v, start, end, e)
        });
        if let Err(e) = result {
            diag.push(error(&label, e));
        } else if matches!((g.kind, n), (Kind::Box, "size") | (Kind::Cylinder, "radius")) {
            self.resize_solid_faces(id, start, end, e, diag);
        }
        true
    }
    fn model_sample(
        &self,
        id: EntityId,
        t: u64,
        overrides: Option<&ModifierOverrides>,
    ) -> Option<ModelSample> {
        let g = self.world.geometry(id).projection.as_ref()?;
        let mut s = ModelSample {
            xyz: g.xyz.evaluate(t).map(f64::from),
            angles: g.angles.evaluate(t).map(f64::from),
            dimensions: g.dimensions.evaluate(t),
            view: g.view.evaluate(t),
            radius: g.radius.evaluate(t),
            height: g.height.as_ref().map_or(1., |h| h.evaluate(t)),
        };
        if let Some(map) = overrides
            .filter(|m| !m.is_empty())
            .and_then(|m| self.world.label(id).and_then(|label| m.get(label)))
        {
            for (key, value) in map {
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
                    return None;
                }
            }
        }
        Some(s)
    }
    fn model_pose_at(
        &self,
        id: EntityId,
        t: u64,
        overrides: Option<&ModifierOverrides>,
    ) -> Option<(Camera, Pose, Pose)> {
        let g = self.world.geometry(id).projection.as_ref()?;
        let s = self.model_sample(id, t, overrides)?;
        if g.kind == Kind::Space {
            return Some((Camera::new(s.view), Pose::ID, Pose::ID));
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
    pub(super) fn inject_face_queries(
        &self,
        id: EntityId,
        label: &str,
        t: u64,
        dimensions: Option<super::SceneDimensions>,
        overrides: Option<&ModifierOverrides>,
        env: &mut Environment,
    ) {
        let role = role_for_type(self.world.actor_type(id));
        let marker = if role == SpatialRole::Cylinder {
            "$cylinder"
        } else {
            "$box"
        };
        env.set(&format!("{label}.{marker}"), Value::Bool(true));
        let empty = Default::default();
        let frame = Self::point_query_frame(
            t,
            dimensions.unwrap_or_else(|| self.canvas_dimensions()),
            overrides.unwrap_or(&empty),
        );
        let Some(g) = self.model_sample(id, frame.time_ms, Some(frame.overrides)) else {
            return;
        };
        let Some((camera, pose, _)) = self.model_pose_at(id, frame.time_ms, Some(frame.overrides))
        else {
            return;
        };
        let Some((space, _)) = self.enclosing_model(id) else {
            return;
        };
        let transform = self.actor_point_transform(space, &frame, false).0;
        let Some(owner) = self.world.geometry(id).projection.as_ref() else {
            return;
        };
        let Some(sizes) = g.face_owner(owner.kind) else {
            return;
        };
        let half = sizes.map(|v| f64::from(v) * 0.5);
        for &name in role.face_slots() {
            let face = Pose::face(name).expect("catalogued face");
            let p = add(pose.o, pose.vector(std::array::from_fn(|i| half[i] * face.n[i])));
            let [x, y] = camera.xy(p);
            let screen = transform * kurbo::Point::new(x, y);
            env.set(&format!("{label}.{name}.$face_center"), Value::Vec2([screen.x, screen.y]));
        }
    }
    fn enclosing_model(&self, mut id: EntityId) -> Option<(EntityId, EntityId)> {
        let mut plane = None;
        loop {
            if let Some(g) = &self.world.geometry(id).projection {
                if g.kind == Kind::Plane {
                    plane = Some(id);
                }
                if g.kind == Kind::Space {
                    return Some((id, plane.unwrap_or(id)));
                }
            }
            id = self.world.hierarchy(id).parent?;
        }
    }
    pub(super) fn spatial_bounds(
        &self,
        id: EntityId,
        t: u64,
        world: Affine,
        overrides: Option<&ModifierOverrides>,
    ) -> Option<kurbo::Rect> {
        let g = self.world.geometry(id).projection.as_ref()?;
        let (cam, pose, _) = self.model_pose_at(id, t, overrides)?;
        let s = self.model_sample(id, t, overrides)?;
        let [a, b, c, d, x, y] = world.as_coeffs();
        let extent = |v: V3| match g.kind {
            Kind::Sphere => Some(f64::from(s.radius) * math::dot(v, v).sqrt()),
            Kind::Cylinder => {
                Some(cylinder_extent(pose, f64::from(s.radius), f64::from(s.height) * 0.5, v))
            },
            Kind::Box => {
                let h = s.dimensions.map(|d| f64::from(d) * 0.5);
                Some(
                    h[0] * math::dot(v, pose.u).abs()
                        + h[1] * math::dot(v, pose.v).abs()
                        + h[2] * math::dot(v, pose.n).abs(),
                )
            },
            _ => None,
        };
        let w = extent(add(math::mul(cam.right, a), math::mul(cam.down, c)))?;
        let h = extent(add(math::mul(cam.right, b), math::mul(cam.down, d)))?;
        Some(kurbo::Rect::new(x - w, y - h, x + w, y + h))
    }
    pub(super) fn spatial_local_affine(
        &self,
        id: EntityId,
        t: u64,
        overrides: Option<&ModifierOverrides>,
    ) -> Option<Affine> {
        let g = self.world.geometry(id).projection.as_ref()?;
        if g.kind == Kind::Space {
            return None;
        }
        let (cam, mut pose, parent) = self.model_pose_at(id, t, overrides)?;
        pose.o = sub(pose.o, parent.o);
        if g.kind == Kind::Plane {
            Some(cam.affine(pose))
        } else {
            let [x, y] = cam.xy(pose.o);
            Some(Affine::translate((x, y)))
        }
    }
}
