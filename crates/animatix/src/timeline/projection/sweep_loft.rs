//! Declaration, spine sampling, and 3D-pose-aware Loft section collection for
//! `Sweep` and `Loft` procedural solids.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use kurbo::BezPath;

use crate::ast::{Expr, Property};
use crate::scene::SpatialMesh;
use crate::scene::geom_kernel::{bezpath_to_polygons, mesh_loft, mesh_sweep, ring_signed_area};
use crate::timeline::utils::evaluate_expr;
use crate::timeline::{EntityId, SceneDimensions, Timeline};

use super::math::{Camera, Pose};
use super::{Environment, ModelSample, ProjectedGeometry, PropertyTrack, Value, track};

const PROFILE_FLATTEN_TOL: f64 = 0.25;
const DEFAULT_SWEEP_SEGMENTS: f32 = 32.0;
const DEFAULT_LOFT_SEGMENTS: f32 = 16.0;
const DEFAULT_DOMAIN: [f64; 2] = [0.0, 1.0];

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct SweepData {
    pub(super) spine: Vec<[f64; 3]>,
    pub(super) domain: [f64; 2],
    pub(super) segments: PropertyTrack<f32>,
    pub(super) twist: PropertyTrack<f32>,
    pub(super) taper: PropertyTrack<f32>,
    pub(super) closed: bool,
    pub(super) caps: bool,
}

impl SweepData {
    pub(super) fn new() -> Self {
        Self {
            spine: Vec::new(),
            domain: DEFAULT_DOMAIN,
            segments: track(DEFAULT_SWEEP_SEGMENTS),
            twist: track(0.0),
            taper: track(1.0),
            closed: false,
            caps: true,
        }
    }

    pub(super) fn animated(&self) -> bool {
        self.segments.keyframes.len() > 1
            || self.twist.keyframes.len() > 1
            || self.taper.keyframes.len() > 1
    }

    pub(super) fn freeze(&mut self, t: u64) {
        self.segments = track(self.segments.evaluate(t));
        self.twist = track(self.twist.evaluate(t));
        self.taper = track(self.taper.evaluate(t));
    }

    pub(super) fn latest(&self) -> Option<u64> {
        [
            self.segments.last_keyframe_time(),
            self.twist.last_keyframe_time(),
            self.taper.last_keyframe_time(),
        ]
        .into_iter()
        .flatten()
        .max()
    }

    /// Evaluate declaration-time `spine`, `domain`, `segments`, `closed`, `caps` properties.
    pub(super) fn declare(&mut self, props: &[Property], env: &Environment) -> Result<(), String> {
        let mut spine_val: Option<Value> = None;
        let mut segs_val = self.segments.evaluate(0).round().max(2.0) as usize;
        for prop in props {
            match prop.name.as_str() {
                "spine" => {
                    spine_val = Some(evaluate_expr(&prop.value, env).map_err(|e| e.to_string())?);
                },
                "domain" => {
                    if let Ok(Value::Vec2(d)) = evaluate_expr(&prop.value, env)
                        && d[0].is_finite()
                        && d[1].is_finite()
                        && (d[1] - d[0]).abs() > 1e-9
                    {
                        self.domain = d;
                    }
                },
                "segments" => {
                    if let Ok(Value::Num(n)) = evaluate_expr(&prop.value, env)
                        && n.is_finite()
                        && n >= 1.0
                    {
                        let clamped = (n as f32).clamp(1.0, 256.0);
                        self.segments = track(clamped);
                        segs_val = clamped.round().max(1.0) as usize;
                    }
                },
                "closed" => {
                    if let Ok(Value::Bool(b)) = evaluate_expr(&prop.value, env) {
                        self.closed = b;
                    }
                },
                "caps" => {
                    if let Ok(Value::Bool(b)) = evaluate_expr(&prop.value, env) {
                        self.caps = b;
                    }
                },
                _ => {},
            }
        }
        if let Some(val) = spine_val {
            self.spine = sample_spine_value(val, self.domain, segs_val, env)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct SectionPose3D {
    pub(super) at: [f64; 3],
    pub(super) rotate: [f64; 3],
    pub(super) scale: f64,
}

impl Default for SectionPose3D {
    fn default() -> Self {
        Self {
            at: [0.0; 3],
            rotate: [0.0; 3],
            scale: 1.0,
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct LoftData {
    pub(super) segments: PropertyTrack<f32>,
    pub(super) smooth: bool,
    pub(super) closed: bool,
    pub(super) caps: bool,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) section_poses: HashMap<String, SectionPose3D>,
}

impl LoftData {
    pub(super) fn new() -> Self {
        Self {
            segments: track(DEFAULT_LOFT_SEGMENTS),
            smooth: true,
            closed: false,
            caps: true,
            section_poses: HashMap::new(),
        }
    }

    pub(super) fn animated(&self) -> bool {
        self.segments.keyframes.len() > 1
    }

    pub(super) fn freeze(&mut self, t: u64) {
        self.segments = track(self.segments.evaluate(t));
    }

    pub(super) fn latest(&self) -> Option<u64> {
        self.segments.last_keyframe_time()
    }

    /// Evaluate declaration-time `interpolation`, `closed`, `caps`, `segments` properties.
    pub(super) fn declare(&mut self, props: &[Property], env: &Environment) {
        for prop in props {
            match prop.name.as_str() {
                "interpolation" => {
                    if let Expr::Ident(name) = &prop.value {
                        self.smooth = name != "linear";
                    } else if let Ok(Value::Str(s)) = evaluate_expr(&prop.value, env) {
                        self.smooth = s != "linear";
                    }
                },
                "segments" => {
                    if let Ok(Value::Num(n)) = evaluate_expr(&prop.value, env)
                        && n.is_finite()
                        && n >= 1.0
                    {
                        self.segments = track((n as f32).clamp(1.0, 256.0));
                    }
                },
                "closed" => {
                    if let Ok(Value::Bool(b)) = evaluate_expr(&prop.value, env) {
                        self.closed = b;
                    }
                },
                "caps" => {
                    if let Ok(Value::Bool(b)) = evaluate_expr(&prop.value, env) {
                        self.caps = b;
                    }
                },
                _ => {},
            }
        }
    }
}

fn eval_vec3_value(val: &Value) -> Result<[f64; 3], String> {
    match val {
        Value::Vec3(p) if p.iter().all(|c| c.is_finite()) => Ok(*p),
        _ => Err("Sweep spine point must evaluate to a finite (x, y, z) Vec3".into()),
    }
}

fn sample_spine_value(
    value: Value,
    domain: [f64; 2],
    segments: usize,
    env: &Environment,
) -> Result<Vec<[f64; 3]>, String> {
    match value {
        Value::List(items) => {
            if items.len() < 2 {
                return Err("Sweep spine point list requires at least 2 points".into());
            }
            if items.len() > 4096 {
                return Err("Sweep spine point list exceeds maximum of 4096 points".into());
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items.iter() {
                out.push(eval_vec3_value(item)?);
            }
            Ok(out)
        },
        Value::Closure(args, body, captures) if args.len() == 1 => {
            let steps = segments.clamp(2, 256);
            let mut call_env = env.clone();
            for (k, v) in captures.0.iter() {
                call_env.set(k.as_str(), v.clone());
            }
            let param = &args[0];
            let [t0, t1] = domain;
            let mut out = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let u = i as f64 / steps as f64;
                let t = t0 + (t1 - t0) * u;
                call_env.set(param.as_str(), Value::Num(t));
                let val = evaluate_expr(&body, &call_env).map_err(|e| e.to_string())?;
                out.push(eval_vec3_value(&val)?);
            }
            Ok(out)
        },
        _ => {
            Err("Sweep spine expects a closure (t) => (x, y, z) or a list of (x, y, z) points"
                .into())
        },
    }
}

#[inline]
fn canonical_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

fn transform_2d_ring_by_pose(ring: &[[f64; 2]], pose: Pose) -> Vec<[f64; 3]> {
    ring.iter()
        .map(|&[px, py]| {
            [
                pose.o[0] + px * pose.u[0] + py * pose.v[0],
                pose.o[1] + px * pose.u[1] + py * pose.v[1],
                pose.o[2] + px * pose.u[2] + py * pose.v[2],
            ]
        })
        .collect()
}

fn profile_to_outer_ring(path: &BezPath) -> Option<Vec<[f64; 2]>> {
    let mut polys = bezpath_to_polygons(path, PROFILE_FLATTEN_TOL);
    if polys.is_empty() {
        return None;
    }
    polys.sort_by(|a, b| {
        ring_signed_area(&b.outer).abs().total_cmp(&ring_signed_area(&a.outer).abs())
    });
    let mut outer = polys.remove(0).outer;
    if outer.len() < 3 {
        return None;
    }
    if ring_signed_area(&outer) < 0.0 {
        outer.reverse();
    }
    Some(outer)
}

impl Timeline {
    /// Record a 2D section child's 3D `at`, `rotate`, and `scale` onto its enclosing `Loft`.
    pub(in crate::timeline) fn record_loft_section_pose(
        &mut self,
        parent_label: Option<&str>,
        child_label: &str,
        props: &[Property],
        time_ms: u64,
    ) {
        let Some(parent_label) = parent_label else {
            return;
        };
        let Some(parent_id) = self.world.get_id(parent_label) else {
            return;
        };
        if self
            .world
            .geometry(parent_id)
            .projection
            .as_ref()
            .and_then(|g| g.loft_data())
            .is_none()
        {
            return;
        }
        let env = self.build_eval_env(time_ms);
        let mut sp = SectionPose3D::default();
        for prop in props {
            match prop.name.as_str() {
                "at" => match evaluate_expr(&prop.value, &env) {
                    Ok(Value::Vec3(v)) if v.iter().all(|c| c.is_finite()) => sp.at = v,
                    Ok(Value::Vec2(v)) if v.iter().all(|c| c.is_finite()) => {
                        sp.at = [v[0], v[1], 0.0];
                    },
                    _ => {},
                },
                "rotate" => match evaluate_expr(&prop.value, &env) {
                    Ok(Value::Vec3(v)) if v.iter().all(|c| c.is_finite()) => sp.rotate = v,
                    Ok(Value::Num(n)) if n.is_finite() => sp.rotate = [0.0, 0.0, n],
                    _ => {},
                },
                "scale" => {
                    if let Ok(Value::Num(n)) = evaluate_expr(&prop.value, &env)
                        && n.is_finite()
                        && n > 0.0
                    {
                        sp.scale = n;
                    }
                },
                _ => {},
            }
        }
        if let Some(proj) = std::sync::Arc::make_mut(&mut self.world)
            .geometry_mut(parent_id)
            .projection
            .as_mut()
            && let Some(ld) = proj.loft_data_mut()
        {
            ld.section_poses.insert(child_label.to_string(), sp);
        }
    }

    /// 3D-pose-aware section collector for `Loft`.
    /// Unlike `collect_2d_profile_children`, each child's 2D contour is transformed into the
    /// `Loft`'s local 3D coordinate space using that child's full 3D `Pose` (`at`, `rotate`, `scale`).
    fn collect_3d_loft_sections(
        &self,
        section_poses: &HashMap<String, SectionPose3D>,
        parent_id: EntityId,
        parent_pose: Pose,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        out: &mut Vec<Vec<[f64; 3]>>,
    ) {
        let neutral_cam = Camera::with_perspective([0.0, 0.0], 0.0);
        for &child_id in &self.world.hierarchy(parent_id).children {
            if !self.world.exists(child_id)
                || time_ms < self.world.first_seen(child_id)
                || !self.world.meta(child_id).visible
            {
                continue;
            }
            let child_g_opt = self.world.geometry(child_id).projection.as_ref();
            let child_ov = overrides.get_by_id(&self.world, child_id);
            let child_label = self.world.label(child_id);
            let recorded_pose = child_label.and_then(|l| section_poses.get(l)).copied();
            let child_pose = if let Some(sp) = recorded_pose {
                let mut pose = parent_pose.compose(Pose::rigid(sp.at, sp.rotate));
                let s = child_ov
                    .and_then(|ov| ov.get("scale"))
                    .and_then(|v| match v {
                        Value::Num(n) if n.is_finite() => Some(*n),
                        _ => None,
                    })
                    .unwrap_or(sp.scale);
                if (s - 1.0).abs() > 1e-6 {
                    pose.u = pose.u.map(|c| c * s);
                    pose.v = pose.v.map(|c| c * s);
                    pose.n = pose.n.map(|c| c * s);
                }
                pose
            } else if let Some(child_g) = child_g_opt
                && let Some(child_sample) = self.model_sample(child_id, time_ms, overrides)
            {
                child_sample.placed(child_g, parent_pose, None, neutral_cam, 1.0)
            } else {
                let node = self.evaluate_node_transform(
                    child_id,
                    time_ms,
                    1.0,
                    kurbo::Affine::IDENTITY,
                    scene_dimensions,
                    None,
                    overrides,
                );
                let [a, b, c, d, e, f] = node.local_transform.as_coeffs();
                let map_dir = |dx: f64, dy: f64, dz: f64| {
                    [
                        parent_pose.u[0] * dx + parent_pose.v[0] * dy + parent_pose.n[0] * dz,
                        parent_pose.u[1] * dx + parent_pose.v[1] * dy + parent_pose.n[1] * dz,
                        parent_pose.u[2] * dx + parent_pose.v[2] * dy + parent_pose.n[2] * dz,
                    ]
                };
                let o = [
                    parent_pose.o[0] + parent_pose.u[0] * e + parent_pose.v[0] * f,
                    parent_pose.o[1] + parent_pose.u[1] * e + parent_pose.v[1] * f,
                    parent_pose.o[2] + parent_pose.u[2] * e + parent_pose.v[2] * f,
                ];
                Pose {
                    o,
                    u: map_dir(a, b, 0.0),
                    v: map_dir(c, d, 0.0),
                    n: map_dir(0.0, 0.0, 1.0),
                }
            };

            if let Some(path) = self.local_clip_path(child_id, time_ms, scene_dimensions, overrides)
                && let Some(ring_2d) = profile_to_outer_ring(&path)
            {
                out.push(transform_2d_ring_by_pose(&ring_2d, child_pose));
            } else if self.world.spatial_role(child_id)
                == animatix_core::spatial::SpatialRole::Group
            {
                self.collect_3d_loft_sections(
                    section_poses,
                    child_id,
                    child_pose,
                    time_ms,
                    scene_dimensions,
                    overrides,
                    out,
                );
            }
        }
    }

    pub(super) fn sweep_mesh_for(
        &self,
        id: EntityId,
        g: &ProjectedGeometry,
        sample: ModelSample,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<Arc<SpatialMesh>> {
        let sw = g.sweep_data()?;
        let profile = self.collect_2d_profile_path(id, time_ms, scene_dimensions, overrides);
        let twist = f64::from(sample.twist);
        let taper = f64::from(sample.taper);
        let key = hash_sweep_key(&profile, &sw.spine, twist, taper, sw.closed, sw.caps);
        if let Some(hit) = SWEEP_LOFT_CACHE.with(|c| c.borrow().get(&key).cloned()) {
            return Some(hit);
        }
        let mesh = Arc::new(mesh_sweep(&profile, &sw.spine, twist, taper, sw.closed, sw.caps));
        SWEEP_LOFT_CACHE.with(|c| {
            let mut map = c.borrow_mut();
            if map.len() >= 128 {
                map.clear();
            }
            map.insert(key, Arc::clone(&mesh));
        });
        Some(mesh)
    }

    pub(super) fn loft_mesh_for(
        &self,
        id: EntityId,
        g: &ProjectedGeometry,
        sample: ModelSample,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<Arc<SpatialMesh>> {
        let ld = g.loft_data()?;
        let mut sections = Vec::new();
        self.collect_3d_loft_sections(
            &ld.section_poses,
            id,
            Pose::ID,
            time_ms,
            scene_dimensions,
            overrides,
            &mut sections,
        );
        let segs = sample.segments.round().max(1.0) as usize;
        let key = hash_loft_key(&sections, segs, ld.smooth, ld.closed, ld.caps);
        if let Some(hit) = SWEEP_LOFT_CACHE.with(|c| c.borrow().get(&key).cloned()) {
            return Some(hit);
        }
        let mesh = Arc::new(mesh_loft(&sections, segs, ld.smooth, ld.closed, ld.caps));
        SWEEP_LOFT_CACHE.with(|c| {
            let mut map = c.borrow_mut();
            if map.len() >= 128 {
                map.clear();
            }
            map.insert(key, Arc::clone(&mesh));
        });
        Some(mesh)
    }
}

thread_local! {
    static SWEEP_LOFT_CACHE: std::cell::RefCell<HashMap<u64, Arc<SpatialMesh>>> =
        std::cell::RefCell::new(HashMap::new());
}

fn hash_bez_path(path: &kurbo::BezPath, h: &mut std::collections::hash_map::DefaultHasher) {
    use kurbo::PathEl;
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                0u8.hash(h);
                canonical_bits(p.x).hash(h);
                canonical_bits(p.y).hash(h);
            },
            PathEl::LineTo(p) => {
                1u8.hash(h);
                canonical_bits(p.x).hash(h);
                canonical_bits(p.y).hash(h);
            },
            PathEl::QuadTo(p1, p2) => {
                2u8.hash(h);
                for v in [p1.x, p1.y, p2.x, p2.y] {
                    canonical_bits(v).hash(h);
                }
            },
            PathEl::CurveTo(p1, p2, p3) => {
                3u8.hash(h);
                for v in [p1.x, p1.y, p2.x, p2.y, p3.x, p3.y] {
                    canonical_bits(v).hash(h);
                }
            },
            PathEl::ClosePath => 4u8.hash(h),
        }
    }
}

fn hash_sweep_key(
    profile: &kurbo::BezPath,
    spine: &[[f64; 3]],
    twist: f64,
    taper: f64,
    closed: bool,
    caps: bool,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    0x5357_5031u32.hash(&mut h);
    hash_bez_path(profile, &mut h);
    spine.len().hash(&mut h);
    for p in spine {
        for c in p {
            canonical_bits(*c).hash(&mut h);
        }
    }
    canonical_bits(twist).hash(&mut h);
    canonical_bits(taper).hash(&mut h);
    closed.hash(&mut h);
    caps.hash(&mut h);
    h.finish()
}

fn hash_loft_key(
    sections: &[Vec<[f64; 3]>],
    segs: usize,
    smooth: bool,
    closed: bool,
    caps: bool,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    0x4C4F_4654u32.hash(&mut h);
    sections.len().hash(&mut h);
    for sec in sections {
        sec.len().hash(&mut h);
        for p in sec {
            for c in p {
                canonical_bits(*c).hash(&mut h);
            }
        }
    }
    segs.hash(&mut h);
    smooth.hash(&mut h);
    closed.hash(&mut h);
    caps.hash(&mut h);
    h.finish()
}
