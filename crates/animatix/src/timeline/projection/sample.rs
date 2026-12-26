//! Per-frame sampled spatial parameters and read-only track wrappers.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct ModelSample {
    pub xyz: [f64; 3],
    pub angles: [f64; 3],
    pub dimensions: [f32; 3],
    pub radius: f32,
    pub height: f32,
    pub top_radius: Option<f32>,
    pub tube_radius: f32,
    pub segments: f32,
    pub depth: f32,
    pub bevel: f32,
    pub sweep_deg: f32,
    pub scale: f32,
    pub view: [f32; 2],
    pub inverse_distance: f32,
    pub look_at: V3,
    pub viewport_size: Option<[f64; 2]>,
    pub light_dir: V3,
    pub lighting: crate::scene::SpatialLightingPreset,
    pub shadows: bool,
    pub shadow_bias: f32,
    pub point_lights: [crate::scene::SpatialPointLight; 2],
    pub fog: crate::scene::SpatialFog,
    pub dof: crate::scene::SpatialDof,
    pub spot_dir: [f32; 3],
    pub cone_deg: f32,
    pub penumbra: f32,
    pub intensity: f32,
    pub section_normal: Option<V3>,
    pub section_offset: Option<f32>,
    pub section_cap_color: [f32; 4],
    pub section_hatch: bool,
    pub material: crate::scene::SpatialMaterial,
}

impl ModelSample {
    pub fn with_scale(mut self, scale: f64) -> Self {
        let s = scale as f32;
        self.dimensions = self.dimensions.map(|d| d * s);
        self.radius *= s;
        self.height *= s;
        self.top_radius = self.top_radius.map(|r| r * s);
        self.tube_radius *= s;
        self.depth *= s;
        self.bevel *= s;
        self.scale = s;
        self
    }

    pub fn anchor_z_offset(self, g: &ProjectedGeometry, scale: f64) -> f64 {
        if g.anchor_z == AnchorZ::Center {
            return 0.0;
        }
        let bounds = match g.kind {
            Kind::Box => {
                let h = f64::from(self.dimensions[2]) * scale * 0.5;
                Some((-h, h))
            },
            Kind::Cylinder => {
                let h = f64::from(self.height) * scale * 0.5;
                Some((-h, h))
            },
            Kind::Sphere => {
                let r = f64::from(self.radius) * scale;
                Some((-r, r))
            },
            Kind::Torus => {
                let r = f64::from(self.tube_radius) * scale;
                Some((-r, r))
            },
            Kind::Extrude => {
                let d = f64::from(self.depth) * scale * 0.5;
                Some((-d, d))
            },
            Kind::Mesh => g.mesh.as_deref().map(|m| {
                let [lo, hi] = m.scaled_bounds();
                (lo[2] * scale, hi[2] * scale)
            }),
            _ => None,
        };
        match bounds {
            Some((z_min, _)) if g.anchor_z == AnchorZ::Bottom => -z_min,
            Some((_, z_max)) if g.anchor_z == AnchorZ::Top => -z_max,
            _ => 0.0,
        }
    }

    pub fn cylinder_is_tapered(self) -> bool {
        self.top_radius.is_some_and(|tr| (tr - self.radius).abs() > 1e-4)
    }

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

    pub fn local_pose(
        &self,
        g: &ProjectedGeometry,
        owner: Option<[f32; 3]>,
        parent_scale: f64,
    ) -> Pose {
        let authored = Pose::rigid(self.xyz.map(|c| c * parent_scale), self.angles);
        let offset_z = self.anchor_z_offset(g, parent_scale);
        let authored = if offset_z.abs() > 1e-12 {
            authored.compose(Pose {
                o: [0.0, 0.0, offset_z],
                ..Pose::ID
            })
        } else {
            authored
        };
        let mut pose = if let Some(mesh) = g.mesh.as_deref()
            && let Some(node) = mesh.node_pose
        {
            Pose {
                o: node.origin.map(|value| value * mesh.scale * parent_scale),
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
        parent_scale: f64,
    ) -> Pose {
        let mut pose = parent.compose(self.local_pose(g, owner, parent_scale));
        if g.kind == Kind::Plane && g.mount == "camera" {
            pose.u = camera.right;
            pose.v = camera.down;
            pose.n = camera.eye;
        }
        pose
    }

    pub fn apply(&mut self, kind: Kind, key: &str, value: &Value) -> Result<(), &'static str> {
        let prop = match ProjectionProp::parse(kind, key, value) {
            Ok(prop) => prop,
            Err(err) => return err.into_apply_result(),
        };
        match prop {
            ProjectionProp::Xyz(v) => self.xyz = v,
            ProjectionProp::RotateDeg(v) => self.angles = v,
            ProjectionProp::BoxSize(v) => self.dimensions = v,
            ProjectionProp::ViewportSize(v) => self.viewport_size = Some(v),
            ProjectionProp::Radius(r) => self.radius = r,
            ProjectionProp::Height(h) => self.height = h,
            ProjectionProp::TopRadius(r) => self.top_radius = Some(r),
            ProjectionProp::TubeRadius(r) => self.tube_radius = r,
            ProjectionProp::Segments(s) => self.segments = s,
            ProjectionProp::Depth(d) => self.depth = d,
            ProjectionProp::Bevel(b) => self.bevel = b,
            ProjectionProp::SweepDeg(deg) => self.sweep_deg = deg,
            ProjectionProp::Scale(s) => self.scale = s,
            ProjectionProp::AnchorZ(_) => {},
            ProjectionProp::View { view, inverse, .. } => {
                self.view = view;
                self.inverse_distance = inverse;
            },
            ProjectionProp::ViewAzimuthDeg(a) => self.view[0] = a,
            ProjectionProp::ViewPitchDeg(p) => self.view[1] = p,
            ProjectionProp::ViewDistance(inv) => self.inverse_distance = inv,
            ProjectionProp::LookAt(a) => self.look_at = a,
            ProjectionProp::LightDir(dir) => self.light_dir = dir,
            ProjectionProp::Shadows(b) => self.shadows = b,
            ProjectionProp::ShadowBias(b) => self.shadow_bias = b,
            ProjectionProp::Lighting(l) => self.lighting = l,
            ProjectionProp::PointLightPos(idx, p) => self.point_lights[idx].position = p,
            ProjectionProp::PointLightColor(idx, c) => self.point_lights[idx].color = c,
            ProjectionProp::PointLightRadius(idx, r) => self.point_lights[idx].radius = r,
            ProjectionProp::PointLightIntensity(idx, i) => self.point_lights[idx].intensity = i,
            ProjectionProp::FogColor(c) => self.fog.color = c,
            ProjectionProp::FogDensity(d) => self.fog.density = d,
            ProjectionProp::FogNear(n) => self.fog.near = n,
            ProjectionProp::FogFar(f) => self.fog.far = f,
            ProjectionProp::DofBlur(b) => self.dof.blur = b,
            ProjectionProp::DofFocus(f) => self.dof.focus = f,
            ProjectionProp::DofRange(r) => self.dof.range = r,
            ProjectionProp::SpotDir(d) => self.spot_dir = d,
            ProjectionProp::ConeDeg(c) => self.cone_deg = c,
            ProjectionProp::Penumbra(p) => self.penumbra = p,
            ProjectionProp::Intensity(i) => self.intensity = i,
            ProjectionProp::SectionNormal(normal) => {
                if self.section_normal.is_none() {
                    return Err("invalid spatial override");
                }
                self.section_normal = Some(normal);
            },
            ProjectionProp::SectionOffset(offset) => {
                if self.section_offset.is_none() {
                    return Err("invalid spatial override");
                }
                self.section_offset = Some(offset);
            },
            ProjectionProp::SectionCapColor(color) => {
                if self.section_normal.is_none() {
                    return Err("invalid spatial override");
                }
                self.section_cap_color = color;
            },
            ProjectionProp::SectionHatch(hatch) => {
                if self.section_normal.is_none() {
                    return Err("invalid spatial override");
                }
                self.section_hatch = hatch;
            },
            ProjectionProp::Metallic(v) => self.material.metallic = v,
            ProjectionProp::Roughness(v) => self.material.roughness = v,
            ProjectionProp::Rim(v) => self.material.rim = v,
            ProjectionProp::Emissive(v) => self.material.emissive = v,
            ProjectionProp::PatternPhase(v) => self.material.pattern_phase = v,
            ProjectionProp::SurfacePattern(pat) => self.material.pattern = pat,
            ProjectionProp::PatternSpeed(_)
            | ProjectionProp::Taper(_)
            | ProjectionProp::Mount(_)
            | ProjectionProp::DoubleSided(_)
            | ProjectionProp::ClipViewport(_)
            | ProjectionProp::FlatShade(_)
            | ProjectionProp::Visible(_) => {},
        }
        Ok(())
    }
}

pub(super) enum ModelTrack<'a> {
    Bool(&'a PropertyTrack<bool>),
    Scalar(&'a PropertyTrack<f32>),
    View(&'a PropertyTrack<f32>, &'a PropertyTrack<f32>, Option<&'a PropertyTrack<f32>>),
    ViewDistance(Option<&'a PropertyTrack<f32>>),
    Vec2(&'a PropertyTrack<[f32; 2]>),
    Vec3(&'a PropertyTrack<[f32; 3]>),
}

impl ModelTrack<'_> {
    pub fn times(&self) -> Vec<u64> {
        match self {
            Self::Bool(t) => t.keyframes.keys().copied().collect(),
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
            Self::Bool(track) => track.keyframes.get(&t).map(|k| k.1),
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
            Self::Bool(t) => t.is_currently_animating(time),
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
            Self::Bool(t) => Value::Bool(t.evaluate(time)),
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
