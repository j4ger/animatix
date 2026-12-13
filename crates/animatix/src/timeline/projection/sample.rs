//! Per-frame sampled spatial parameters and read-only track wrappers.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct ModelSample {
    pub xyz: [f64; 3],
    pub angles: [f64; 3],
    pub dimensions: [f32; 3],
    pub radius: f32,
    pub height: f32,
    pub view: [f32; 2],
    pub inverse_distance: f32,
    pub look_at: V3,
    pub viewport_size: Option<[f64; 2]>,
    pub light_dir: V3,
    pub section_normal: Option<V3>,
    pub section_offset: Option<f32>,
    pub material: crate::scene::SpatialMaterial,
}

impl ModelSample {
    pub fn camera(self) -> Camera {
        Camera::with_perspective(self.view, f64::from(self.inverse_distance))
    }

    pub fn root_pose(self) -> Pose {
        Pose {
            o: math::mul(self.look_at, -1.),
            ..Pose::ID
        }
    }

    pub fn face_owner(self, kind: Kind) -> Option<[f32; 3]> {
        match kind {
            Kind::Box => Some(self.dimensions),
            Kind::Cylinder => Some([2. * self.radius, 2. * self.radius, self.height]),
            _ => None,
        }
    }

    pub fn local_pose(&self, g: &ProjectedGeometry, owner: Option<[f32; 3]>) -> Pose {
        let authored = Pose::rigid(self.xyz, self.angles);
        let mut pose = if let Some(mesh) = g.mesh.as_deref()
            && let Some(node) = mesh.node_pose
        {
            Pose {
                o: node.origin.map(|value| value * mesh.scale),
                u: node.u,
                v: node.v,
                n: node.n,
            }
            .compose(authored)
        } else {
            authored
        };
        if g.kind == Kind::Plane && g.mount != "camera" {
            let face = Pose::face(&g.mount).expect("validated plane mount");
            if let Some(dim) = owner {
                pose.o = add(pose.o, std::array::from_fn(|i| face.n[i] * dim[i] as f64 * 0.5));
            }
            pose = pose.compose(face);
        }
        pose
    }

    pub fn placed(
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

    pub fn apply(&mut self, kind: Kind, key: &str, value: &Value) -> Result<(), &'static str> {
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
            ("size", Value::Vec2(v))
                if kind == Kind::Space && v.iter().all(|n| positive_length(*n)) =>
            {
                self.viewport_size = Some(*v);
            },
            ("radius", Value::Num(r)) if valid_radius(kind, *r) => self.radius = *r as f32,
            ("height", Value::Num(h)) if kind == Kind::Cylinder && positive_length(*h) => {
                self.height = *h as f32
            },
            ("height", _) if kind == Kind::Cylinder => {
                return Err("expected positive finite height");
            },
            ("view", value) if kind == Kind::Space => {
                (self.view, self.inverse_distance) = view_value(value)?;
            },
            ("view.azimuth_deg", Value::Num(a)) if kind == Kind::Space && finite_f32(*a) => {
                self.view[0] = *a as f32;
            },
            ("view.pitch_deg", Value::Num(p))
                if kind == Kind::Space && finite_f32(*p) && p.abs() <= 90. =>
            {
                self.view[1] = *p as f32;
            },
            ("view.distance", Value::Num(d)) if kind == Kind::Space => {
                self.inverse_distance = view::inverse_distance(*d)
                    .ok_or("perspective distance must be positive and finite")?;
            },
            ("view.azimuth_deg", _) if kind == Kind::Space => {
                return Err("azimuth_deg must be a finite number");
            },
            ("view.pitch_deg", _) if kind == Kind::Space => {
                return Err("pitch_deg must be a finite number within -90..90");
            },
            ("view.distance", _) if kind == Kind::Space => {
                return Err("perspective distance must be positive and finite");
            },
            ("look_at", Value::Vec3(a))
                if kind == Kind::Space && a.iter().all(|n| finite_f32(*n)) =>
            {
                self.look_at = *a;
            },
            ("light_dir", Value::Vec3(a))
                if kind == Kind::Space
                    && math::dot(*a, *a).is_finite()
                    && math::dot(*a, *a) > 0. =>
            {
                self.light_dir = math::unit(*a);
            },
            ("section_normal", Value::Vec3(a))
                if matches!(kind, Kind::Space | Kind::Group)
                    && self.section_normal.is_some()
                    && a.iter().all(|n| n.is_finite())
                    && a.iter().any(|component| *component != 0.) =>
            {
                let largest = a.iter().fold(0_f64, |m, n| m.max(n.abs()));
                self.section_normal = Some(math::unit(a.map(|n| n / largest)));
            },
            ("section_offset", Value::Num(offset))
                if matches!(kind, Kind::Space | Kind::Group)
                    && self.section_offset.is_some()
                    && finite_f32(*offset) =>
            {
                self.section_offset = Some(*offset as f32)
            },
            ("metallic", Value::Num(v))
                if matches!(
                    kind,
                    Kind::Box
                        | Kind::Sphere
                        | Kind::Cylinder
                        | Kind::HeightField
                        | Kind::Tube
                        | Kind::Mesh
                ) && finite_f32(*v) =>
            {
                self.material.metallic = (*v as f32).clamp(0.0, 1.0);
            },
            ("roughness", Value::Num(v))
                if matches!(
                    kind,
                    Kind::Box
                        | Kind::Sphere
                        | Kind::Cylinder
                        | Kind::HeightField
                        | Kind::Tube
                        | Kind::Mesh
                ) && finite_f32(*v) =>
            {
                self.material.roughness = (*v as f32).clamp(0.0, 1.0);
            },
            ("rim", Value::Num(v))
                if matches!(
                    kind,
                    Kind::Box
                        | Kind::Sphere
                        | Kind::Cylinder
                        | Kind::HeightField
                        | Kind::Tube
                        | Kind::Mesh
                ) && finite_f32(*v) =>
            {
                self.material.rim = (*v as f32).clamp(0.0, 2.0);
            },
            ("emissive", Value::Num(v))
                if matches!(
                    kind,
                    Kind::Box
                        | Kind::Sphere
                        | Kind::Cylinder
                        | Kind::HeightField
                        | Kind::Tube
                        | Kind::Mesh
                ) && finite_f32(*v) =>
            {
                self.material.emissive = (*v as f32).clamp(0.0, 3.0);
            },
            ("pattern_phase", Value::Num(v))
                if matches!(
                    kind,
                    Kind::Box
                        | Kind::Sphere
                        | Kind::Cylinder
                        | Kind::HeightField
                        | Kind::Tube
                        | Kind::Mesh
                ) && finite_f32(*v) =>
            {
                self.material.pattern_phase = *v as f32;
            },
            ("surface_pattern", Value::Str(s))
                if matches!(
                    kind,
                    Kind::Box
                        | Kind::Sphere
                        | Kind::Cylinder
                        | Kind::HeightField
                        | Kind::Tube
                        | Kind::Mesh
                ) =>
            {
                if let Some(pat) = crate::scene::SpatialPattern::parse(s) {
                    self.material.pattern = pat;
                } else {
                    return Err("invalid spatial override");
                }
            },
            (
                "xyz" | "rotate_deg" | "view" | "view.azimuth_deg" | "view.pitch_deg"
                | "view.distance" | "look_at" | "radius" | "light_dir" | "section_normal"
                | "section_offset",
                _,
            ) => {
                return Err("invalid spatial override");
            },
            ("size", _) if kind == Kind::Box => {
                return Err("expected positive finite box dimensions");
            },
            ("size", _) if kind == Kind::Space => {
                return Err("expected positive finite Space3D viewport size");
            },
            _ => {},
        }
        Ok(())
    }
}

pub(super) enum ModelTrack<'a> {
    Scalar(&'a PropertyTrack<f32>),
    View(&'a PropertyTrack<f32>, &'a PropertyTrack<f32>, Option<&'a PropertyTrack<f32>>),
    ViewDistance(Option<&'a PropertyTrack<f32>>),
    Vec2(&'a PropertyTrack<[f32; 2]>),
    Vec3(&'a PropertyTrack<[f32; 3]>),
}

impl ModelTrack<'_> {
    pub fn times(&self) -> Vec<u64> {
        match self {
            Self::Scalar(t) => t.keyframes.keys().copied().collect(),
            Self::View(az, pt, dist) => {
                let mut times: Vec<u64> = az
                    .keyframes
                    .keys()
                    .chain(pt.keyframes.keys())
                    .chain(dist.iter().flat_map(|d| d.keyframes.keys()))
                    .copied()
                    .collect();
                times.sort_unstable();
                times.dedup();
                times
            },
            Self::ViewDistance(dist) => {
                dist.map_or_else(Vec::new, |t| t.keyframes.keys().copied().collect())
            },
            Self::Vec2(t) => t.keyframes.keys().copied().collect(),
            Self::Vec3(t) => t.keyframes.keys().copied().collect(),
        }
    }

    pub fn easing(&self, t: u64) -> Option<Easing> {
        match self {
            Self::Scalar(track) => track.keyframes.get(&t).map(|k| k.1),
            Self::View(az, pt, dist) => az
                .keyframes
                .get(&t)
                .or_else(|| pt.keyframes.get(&t))
                .or_else(|| dist.and_then(|d| d.keyframes.get(&t)))
                .map(|k| k.1),
            Self::ViewDistance(dist) => dist.and_then(|d| d.keyframes.get(&t)).map(|k| k.1),
            Self::Vec2(track) => track.keyframes.get(&t).map(|k| k.1),
            Self::Vec3(track) => track.keyframes.get(&t).map(|k| k.1),
        }
    }

    pub fn animating(&self, time: u64) -> bool {
        match self {
            Self::Scalar(t) => t.is_currently_animating(time),
            Self::View(az, pt, dist) => {
                az.is_currently_animating(time)
                    || pt.is_currently_animating(time)
                    || dist.is_some_and(|d| d.is_currently_animating(time))
            },
            Self::ViewDistance(dist) => dist.is_some_and(|d| d.is_currently_animating(time)),
            Self::Vec2(t) => t.is_currently_animating(time),
            Self::Vec3(t) => t.is_currently_animating(time),
        }
    }

    pub fn read(&self, time: u64) -> Value {
        match self {
            Self::Scalar(t) => Value::Num(t.evaluate(time) as f64),
            Self::View(az, pt, distance) => {
                let a = f64::from(az.evaluate(time));
                let p = f64::from(pt.evaluate(time));
                let inverse = distance.map_or(0., |track| f64::from(track.evaluate(time)));
                if inverse > 0. {
                    Value::Vec3([a, p, inverse.recip()])
                } else {
                    Value::Vec2([a, p])
                }
            },
            Self::ViewDistance(distance) => {
                let inverse = distance.map_or(0., |track| f64::from(track.evaluate(time)));
                Value::Num(if inverse > 0. { inverse.recip() } else { 0. })
            },
            Self::Vec2(t) => Value::Vec2(t.evaluate(time).map(f64::from)),
            Self::Vec3(t) => Value::Vec3(t.evaluate(time).map(f64::from)),
        }
    }
}
