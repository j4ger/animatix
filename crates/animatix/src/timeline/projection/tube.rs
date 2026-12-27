//! Circular sweeps along sampled model-space curves.
use std::sync::{Arc, LazyLock};

use crate::timeline::world::SyncMemo;

use super::{
    Easing, Environment, Value,
    math::*,
    plot::{ModelPath, Segments},
};
use crate::{
    ast::Property,
    scene::{SpatialMesh, SpatialMeshPrefix},
};
use animatix_core::spatial::SpatialRole;

const SIDES: usize = 16;
const MAX_CENTERLINE_SEGMENTS: usize = 32 * (1 << 5);
const MIN_TANGENT_LENGTH: f64 = 1.0e-12;
static RING_TRIG: LazyLock<[(f64, f64); SIDES]> = LazyLock::new(|| {
    std::array::from_fn(|side| {
        let angle = std::f64::consts::TAU * side as f64 / SIDES as f64;
        (angle.cos(), angle.sin())
    })
});
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Tube {
    path: ModelPath,
    #[cfg_attr(feature = "serde", serde(skip))]
    cached_mesh: SyncMemo<CachedSweep>,
    #[cfg_attr(feature = "serde", serde(skip))]
    basis: SyncMemo<SweepBasis>,
}

#[derive(Clone, Debug)]
struct CachedSweep {
    segments: Segments,
    radius: f64,
    taper: f64,
    progress: f64,
    mesh: Arc<SpatialMesh>,
}

impl Tube {
    pub(super) fn declare(
        old: Option<&Self>,
        props: &[Property],
        env: &Environment,
        time: u64,
    ) -> Result<Self, String> {
        let path =
            ModelPath::declare(old.map(|tube| &tube.path), SpatialRole::Tube, props, env, time)?;
        Ok(Self {
            path,
            cached_mesh: SyncMemo::default(),
            basis: SyncMemo::default(),
        })
    }

    pub(super) fn owns(&self, name: &str) -> bool {
        self.path.owns(name)
    }

    pub(super) fn assign(
        &mut self,
        name: &str,
        value: Value,
        start: u64,
        end: u64,
        easing: Easing,
    ) -> Result<(), String> {
        self.path.assign(name, value, start, end, easing)?;
        self.cached_mesh.take();
        self.basis.take();
        Ok(())
    }

    pub(super) fn animated(&self) -> bool {
        self.path.animated()
    }

    pub(super) fn freeze(&mut self, time: u64) {
        self.path.freeze(time);
        self.cached_mesh.take();
        self.basis.take();
    }

    pub(super) fn latest(&self) -> Option<u64> {
        self.path.latest()
    }

    pub(super) fn mesh(
        &self,
        time: u64,
        env: &Environment,
        overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
        radius: f64,
        progress: f64,
        taper: f64,
    ) -> Result<Arc<SpatialMesh>, String> {
        if !radius.is_finite() || radius <= 0. || !(radius as f32).is_finite() {
            return Err("Tube radius must be finite and positive".into());
        }
        let segments = self.path.segments(time, env, overrides)?;
        if segments.len() > MAX_CENTERLINE_SEGMENTS {
            return Err("Tube centerline exceeded its 1024-segment sampling limit".into());
        }
        if !progress.is_finite() {
            return Err("Tube stroke_progress must be finite".into());
        }
        let progress = progress.clamp(0., 1.);
        let taper = if taper.is_finite() {
            taper.clamp(0., 1.)
        } else {
            0.
        };
        if let Some(cached) = &*self.cached_mesh.lock()
            && Arc::ptr_eq(&cached.segments, &segments)
            && cached.radius == radius
            && cached.taper == taper
            && cached.progress == progress
        {
            return Ok(Arc::clone(&cached.mesh));
        }
        let mut basis = self.basis.lock();
        let reused = basis.as_ref().is_some_and(|old| {
            Arc::ptr_eq(&old.segments, &segments) && old.radius == radius && old.taper == taper
        });
        if !reused {
            *basis = Some(SweepBasis::new(segments.clone(), radius, taper)?);
        }
        let basis = basis.as_mut().expect("initialized sweep basis");
        let mesh = basis.mesh(progress, reused)?;
        *self.cached_mesh.lock() = Some(CachedSweep {
            segments,
            radius,
            taper,
            progress,
            mesh: mesh.clone(),
        });
        Ok(mesh)
    }
}

/// The sampled centerline and its cumulative distances survive reveal changes.
/// Cache the complete rings on reuse, so a time-dependent path that changes its
/// samples every frame only pays for the visible part.
#[derive(Clone, Debug)]
struct SweepBasis {
    segments: Segments,
    radius: f64,
    taper: f64,
    points: Vec<V3>,
    distances: Vec<f64>,
    full: Option<Result<FullSweep, String>>,
}

#[derive(Clone, Debug)]
struct FullSweep {
    frames: Vec<RingFrame>,
    mesh: Arc<SpatialMesh>,
}

impl SweepBasis {
    fn new(segments: Segments, radius: f64, taper: f64) -> Result<Self, String> {
        let mut points = Vec::with_capacity(segments.len() + 1);
        for (index, segment) in segments.iter().enumerate() {
            if index > 0 && distance_sq(segments[index - 1][1], segment[0]) > 1.0e-12 {
                return Err("Tube centerline contains a discontinuity".into());
            }
            if index == 0 {
                points.push(segment[0]);
            }
            if points.last().is_none_or(|last| distance_sq(*last, segment[1]) > 1.0e-18) {
                points.push(segment[1]);
            }
        }
        if points.len() < 2 {
            return Err("Tube centerline must contain at least two distinct points".into());
        }
        if !points.iter().flatten().all(|value| value.is_finite()) {
            return Err("Tube centerline must contain finite Vec3 values".into());
        }
        let mut distances = vec![0.];
        for pair in points.windows(2) {
            distances.push(distances.last().unwrap() + distance_sq(pair[0], pair[1]).sqrt());
        }
        if !distances.last().unwrap().is_finite() {
            return Err("Tube centerline must have finite arc length".into());
        }
        Ok(Self {
            segments,
            radius,
            taper,
            points,
            distances,
            full: None,
        })
    }

    fn mesh(&mut self, progress: f64, reused: bool) -> Result<Arc<SpatialMesh>, String> {
        let (end_index, tip) = self.reveal_tip(progress);
        if end_index == 0 {
            return Ok(Arc::new(SpatialMesh {
                id: crate::scene::next_spatial_mesh_id(),
                vertices: Vec::new(),
                triangles: Vec::new(),
                bounds: [[0.; 3]; 2],
                buffer_origin: self.points[0],
                prefix: None,
                uv: None,
                normals: None,
                two_sided: false,
            }));
        }
        if self.full.is_none() && (reused || progress >= 1.) {
            self.full = Some(self.full_sweep());
        }
        if progress >= 1. {
            return self
                .full
                .as_ref()
                .unwrap()
                .as_ref()
                .map(|full| full.mesh.clone())
                .map_err(Clone::clone);
        }

        if let Some(Ok(full)) = &self.full
            && end_index >= 2
        {
            if self.taper <= 1.0e-6 {
                return self.trim_sweep(full, end_index, tip).map(Arc::new);
            }
            return self.trim_sweep_tapered(full, end_index, tip).map(Arc::new);
        }
        // A degeneracy after the reveal front does not invalidate earlier frames.
        let mut points = self.points[..end_index].to_vec();
        points.push(tip);
        let uv_total_len = (self.taper <= 1.0e-6).then(|| *self.distances.last().unwrap_or(&0.0));
        Self::build_sweep(&points, self.radius, self.taper, uv_total_len).map(|sweep| sweep.mesh)
    }

    fn reveal_tip(&self, progress: f64) -> (usize, V3) {
        let last = self.points.len() - 1;
        if progress >= 1. {
            return (last, self.points[last]);
        }
        let target = self.distances[last] * progress;
        if target <= MIN_TANGENT_LENGTH {
            return (0, self.points[0]);
        }
        let end = self.distances.partition_point(|distance| *distance < target).min(last);
        let previous = self.points[end - 1];
        let span = sub(self.points[end], previous);
        let fraction = ((target - self.distances[end - 1]) / dot(span, span).sqrt()).clamp(0., 1.);
        let tip = add(previous, mul(span, fraction));
        // Arc-length rounding can put an exact boundary just past a sampled
        // point. Close the cap there without adding a zero-length tangent.
        if distance_sq(previous, tip) <= MIN_TANGENT_LENGTH * MIN_TANGENT_LENGTH {
            return (end - 1, previous);
        }
        (end, tip)
    }

    fn full_sweep(&self) -> Result<FullSweep, String> {
        Self::build_sweep(&self.points, self.radius, self.taper, None)
    }

    fn build_sweep(
        points: &[V3],
        radius: f64,
        taper: f64,
        uv_total_len: Option<f64>,
    ) -> Result<FullSweep, String> {
        let mut frames = Vec::with_capacity(points.len());
        frames.push(RingFrame::first(sub(points[1], points[0]))?);
        for i in 1..points.len() {
            let end = points[(i + 1).min(points.len() - 1)];
            frames.push(frames[i - 1].next(sub(end, points[i - 1]))?);
        }
        let mut vertices = Vec::with_capacity(points.len() * SIDES + 2);
        let mut normals = Vec::with_capacity(points.len() * SIDES + 2);
        let mut arc = Vec::with_capacity(points.len());
        arc.push(0.0_f64);
        for pair in points.windows(2) {
            arc.push(arc.last().unwrap() + distance_sq(pair[0], pair[1]).sqrt());
        }
        let total_len = uv_total_len.unwrap_or_else(|| *arc.last().unwrap_or(&0.0));
        let denom = (points.len().saturating_sub(1)).max(1) as f64;
        let u_coords: Vec<f32> = arc
            .iter()
            .enumerate()
            .map(|(i, &d)| {
                if total_len > 1e-12 {
                    (d / total_len) as f32
                } else {
                    (i as f64 / denom) as f32
                }
            })
            .collect();
        for (i, (&center, &frame)) in points.iter().zip(&frames).enumerate() {
            let u = f64::from(u_coords[i]);
            let ring_r = radius * ((1.0 - taper) + taper * (0.14 + 0.96 * u.powf(0.75)));
            frame.ring(center, ring_r, &mut vertices, &mut normals);
        }
        let mesh = Arc::new(build_mesh(
            vertices,
            normals,
            &u_coords,
            points[0],
            *points.last().unwrap(),
            frames[0].tangent,
            frames.last().unwrap().tangent,
            None,
        ));
        Ok(FullSweep { frames, mesh })
    }

    fn trim_sweep(
        &self,
        full: &FullSweep,
        end_index: usize,
        tip: V3,
    ) -> Result<SpatialMesh, String> {
        // The final two tangents depend on the shortened segment. Frames
        // transported into every earlier ring are identical to the full sweep.
        let unchanged = end_index - 1;
        let preceding = self.points[end_index - 1];
        let penultimate = full.frames[unchanged - 1].next(sub(tip, self.points[end_index - 2]))?;
        let end = penultimate.next(sub(tip, preceding))?;
        let mut vertices = full.mesh.vertices[..unchanged * SIDES].to_vec();
        let mut normals = full.mesh.normals.as_ref().expect("tube mesh carries smooth normals")
            [..unchanged * SIDES]
            .to_vec();
        penultimate.ring(preceding, self.radius, &mut vertices, &mut normals);
        end.ring(tip, self.radius, &mut vertices, &mut normals);
        let triangle_count = (unchanged - 1) * SIDES * 2;
        // For a short prefix, uploading a single small buffer is cheaper.
        let prefix = (triangle_count >= 4 * SIDES * 2).then(|| SpatialMeshPrefix {
            data: full.mesh.clone(),
            triangle_count,
        });
        let total_len = *self.distances.last().unwrap_or(&0.0);
        let mut u_coords = Vec::with_capacity(unchanged + 2);
        for &d in &self.distances[..unchanged] {
            u_coords.push(if total_len > 1e-12 {
                (d / total_len) as f32
            } else {
                0.0
            });
        }
        let d_pen = self.distances[end_index - 1];
        let d_tip = d_pen + distance_sq(preceding, tip).sqrt();
        u_coords.push(if total_len > 1e-12 {
            (d_pen / total_len) as f32
        } else {
            0.0
        });
        u_coords.push(if total_len > 1e-12 {
            (d_tip / total_len) as f32
        } else {
            1.0
        });
        Ok(build_mesh(
            vertices,
            normals,
            &u_coords,
            self.points[0],
            tip,
            full.frames[0].tangent,
            end.tangent,
            prefix,
        ))
    }

    fn trim_sweep_tapered(
        &self,
        full: &FullSweep,
        end_index: usize,
        tip: V3,
    ) -> Result<SpatialMesh, String> {
        let unchanged = end_index - 1;
        let preceding = self.points[end_index - 1];
        let penultimate = full.frames[unchanged - 1].next(sub(tip, self.points[end_index - 2]))?;
        let end = penultimate.next(sub(tip, preceding))?;
        let total_rings = end_index + 1;
        let d_pen = self.distances[end_index - 1];
        let trimmed_len = d_pen + distance_sq(preceding, tip).sqrt();
        let denom = end_index.max(1) as f64;
        let mut u_coords = Vec::with_capacity(total_rings);
        for (i, &d) in self.distances[..unchanged].iter().enumerate() {
            u_coords.push(if trimmed_len > 1e-12 {
                (d / trimmed_len) as f32
            } else {
                (i as f64 / denom) as f32
            });
        }
        let u_pen_f = if trimmed_len > 1e-12 {
            d_pen / trimmed_len
        } else {
            (end_index - 1) as f64 / denom
        };
        u_coords.push(u_pen_f as f32);
        u_coords.push(1.0);
        let mut vertices = Vec::with_capacity(total_rings * SIDES + 2);
        let mut normals = Vec::with_capacity(total_rings * SIDES + 2);
        normals.extend_from_slice(
            &full.mesh.normals.as_ref().expect("tube mesh carries smooth normals")
                [..unchanged * SIDES],
        );
        for (i, (&center, &frame)) in
            self.points[..unchanged].iter().zip(&full.frames[..unchanged]).enumerate()
        {
            let u = f64::from(u_coords[i]);
            let ring_r =
                self.radius * ((1.0 - self.taper) + self.taper * (0.14 + 0.96 * u.powf(0.75)));
            frame.ring_vertices_only(center, ring_r, &mut vertices);
        }
        let u_pen = f64::from(u_coords[unchanged]);
        let r_pen =
            self.radius * ((1.0 - self.taper) + self.taper * (0.14 + 0.96 * u_pen.powf(0.75)));
        penultimate.ring(preceding, r_pen, &mut vertices, &mut normals);
        let r_end = self.radius * ((1.0 - self.taper) + self.taper * (0.14 + 0.96));
        end.ring(tip, r_end, &mut vertices, &mut normals);
        Ok(build_mesh(
            vertices,
            normals,
            &u_coords,
            self.points[0],
            tip,
            full.frames[0].tangent,
            end.tangent,
            None,
        ))
    }
}

fn distance_sq(a: V3, b: V3) -> f64 {
    let delta = sub(a, b);
    dot(delta, delta)
}

fn normalize(v: V3) -> Result<V3, String> {
    let length = dot(v, v).sqrt();
    if !length.is_finite() || length <= MIN_TANGENT_LENGTH {
        Err("Tube centerline has a degenerate tangent".into())
    } else {
        Ok(mul(v, 1.0 / length))
    }
}

#[derive(Clone, Copy, Debug)]
struct RingFrame {
    tangent: V3,
    normal: V3,
    binormal: V3,
}

impl RingFrame {
    fn first(delta: V3) -> Result<Self, String> {
        let tangent = normalize(delta)?;
        let axis = if tangent[0].abs() < tangent[1].abs() && tangent[0].abs() < tangent[2].abs() {
            [1., 0., 0.]
        } else if tangent[1].abs() < tangent[2].abs() {
            [0., 1., 0.]
        } else {
            [0., 0., 1.]
        };
        let normal = normalize(cross(tangent, axis))?;
        let binormal = normalize(cross(tangent, normal))?;
        Ok(Self {
            tangent,
            normal,
            binormal,
        })
    }

    fn next(self, delta: V3) -> Result<Self, String> {
        let tangent = normalize(delta)?;
        let axis = cross(self.tangent, tangent);
        let sin = dot(axis, axis).sqrt();
        let cos = dot(self.tangent, tangent).clamp(-1., 1.);
        let transported = if sin > 1.0e-10 {
            rotate(self.normal, mul(axis, 1. / sin), sin.atan2(cos))
        } else if cos < -0.999_999 {
            mul(self.normal, -1.)
        } else {
            self.normal
        };
        let normal = normalize(sub(transported, mul(tangent, dot(transported, tangent))))?;
        let binormal = normalize(cross(tangent, normal))?;
        Ok(Self {
            tangent,
            normal,
            binormal,
        })
    }

    fn ring(self, center: V3, radius: f64, vertices: &mut Vec<V3>, normals: &mut Vec<[f32; 3]>) {
        for &(cos, sin) in RING_TRIG.iter() {
            let radial = add(mul(self.normal, cos), mul(self.binormal, sin));
            vertices.push(add(center, mul(radial, radius)));
            normals.push(radial.map(|v| v as f32));
        }
    }

    fn ring_vertices_only(self, center: V3, radius: f64, vertices: &mut Vec<V3>) {
        for &(cos, sin) in RING_TRIG.iter() {
            let radial = add(mul(self.normal, cos), mul(self.binormal, sin));
            vertices.push(add(center, mul(radial, radius)));
        }
    }
}

fn build_mesh(
    mut vertices: Vec<V3>,
    mut normals: Vec<[f32; 3]>,
    u_coords: &[f32],
    start: V3,
    end: V3,
    start_tangent: V3,
    end_tangent: V3,
    prefix: Option<SpatialMeshPrefix>,
) -> SpatialMesh {
    let count = vertices.len() / SIDES;
    let mut uv = Vec::with_capacity(vertices.len() + 2);
    let denom = (count.saturating_sub(1)).max(1) as f32;
    for row in 0..count {
        let u = u_coords.get(row).copied().unwrap_or_else(|| row as f32 / denom);
        for side in 0..SIDES {
            uv.push([u, side as f32 / SIDES as f32]);
        }
    }
    let start_cap = vertices.len();
    vertices.push(start);
    normals.push(start_tangent.map(|v| -v as f32));
    uv.push([0.0, 0.5]);
    let end_cap = vertices.len();
    vertices.push(end);
    normals.push(end_tangent.map(|v| v as f32));
    uv.push([1.0, 0.5]);
    let mut triangles = Vec::with_capacity((count - 1) * SIDES * 2 + SIDES * 2);
    for row in 0..count - 1 {
        for side in 0..SIDES {
            let next = (side + 1) % SIDES;
            let a = row * SIDES + side;
            let b = row * SIDES + next;
            let c = (row + 1) * SIDES + next;
            let d = (row + 1) * SIDES + side;
            triangles.extend([[a, b, c], [a, c, d]]);
        }
    }
    let last = (count - 1) * SIDES;
    for side in 0..SIDES {
        let next = (side + 1) % SIDES;
        triangles.push([start_cap, next, side]);
        triangles.push([end_cap, last + side, last + next]);
    }
    let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    for vertex in &vertices[..start_cap] {
        for axis in 0..3 {
            bounds[0][axis] = bounds[0][axis].min(vertex[axis]);
            bounds[1][axis] = bounds[1][axis].max(vertex[axis]);
        }
    }
    SpatialMesh {
        id: crate::scene::next_spatial_mesh_id(),
        vertices,
        triangles,
        bounds,
        buffer_origin: start,
        prefix,
        uv: Some(uv),
        normals: Some(normals),
        two_sided: false,
    }
}

fn rotate(v: V3, axis: V3, angle: f64) -> V3 {
    let (sin, cos) = angle.sin_cos();
    add(add(mul(v, cos), mul(cross(axis, v), sin)), mul(axis, dot(axis, v) * (1. - cos)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Expr;

    fn tube(body: Expr) -> Tube {
        Tube::declare(
            None,
            &[
                Property::new("func", Expr::Closure(vec!["u".into()], Box::new(body))),
                Property::new("t_domain", Expr::Tuple(vec![Expr::Num(0.), Expr::Num(1.)])),
            ],
            &Environment::new(),
            0,
        )
        .unwrap()
    }

    #[test]
    fn circular_sweep_has_bounded_capped_mesh_and_radius_bounds() {
        let tube = tube(Expr::Tuple(vec![Expr::Num(0.), Expr::Num(0.), Expr::Ident("u".into())]));
        let mesh = tube.mesh(0, &Environment::new(), None, 2., 1., 0.0).unwrap();
        let rings = (mesh.vertices.len() - 2) / SIDES;
        assert!(rings >= 2);
        assert_eq!(mesh.triangles.len(), rings * SIDES * 2);
        assert!((mesh.bounds[0][0] + 2.).abs() < 1.0e-6);
        assert!((mesh.bounds[1][1] - 2.).abs() < 1.0e-6);
        assert!((mesh.bounds[0][2] - 0.).abs() < 1.0e-6);
        assert!((mesh.bounds[1][2] - 1.).abs() < 1.0e-6);
    }

    #[test]
    fn mesh_cache_is_reused_for_static_model_samples() {
        let tube = tube(Expr::Tuple(vec![Expr::Num(0.), Expr::Num(0.), Expr::Ident("u".into())]));
        let first = tube.mesh(0, &Environment::new(), None, 1., 1., 0.0).unwrap();
        let orbit = tube.mesh(1200, &Environment::new(), None, 1., 1., 0.0).unwrap();
        assert!(Arc::ptr_eq(&first, &orbit));
        assert!(first.vertices.len() <= MAX_CENTERLINE_SEGMENTS * SIDES + SIDES + 2);
    }

    #[test]
    fn stroke_progress_trims_by_centerline_length_and_caps_the_advancing_end() {
        let tube = tube(Expr::Tuple(vec![Expr::Num(0.), Expr::Num(0.), Expr::Ident("u".into())]));
        let half = tube.mesh(0, &Environment::new(), None, 1., 0.5, 0.0).unwrap();
        assert!((half.vertices.last().unwrap()[2] - 0.5).abs() < 1.0e-6);
        assert_eq!(half.triangles.len(), (half.vertices.len() - 2) * 2);
        let full = tube.mesh(0, &Environment::new(), None, 1., 1., 0.0).unwrap();
        assert!((full.vertices.last().unwrap()[2] - 1.).abs() < 1.0e-6);
        assert!(!Arc::ptr_eq(&half, &full));
        let hidden = tube.mesh(0, &Environment::new(), None, 1., 0., 0.0).unwrap();
        assert!(hidden.triangles.is_empty());
    }

    #[test]
    fn a_moving_cap_reuses_the_same_prefix_without_changing_sampled_geometry() {
        let points = (0..48)
            .map(|i| {
                let theta = f64::from(i) * 0.22;
                [18. * theta.cos(), 18. * theta.sin(), theta]
            })
            .collect::<Vec<_>>();
        let segments: Segments = points.windows(2).map(|p| [p[0], p[1]]).collect::<Vec<_>>().into();
        let mut cached = SweepBasis::new(segments.clone(), 2., 0.0).unwrap();
        let full = cached.mesh(1., false).unwrap();
        for progress in [0.9, 0.23, 0.67, 0.9] {
            let got = cached.mesh(progress, true).unwrap();
            let fresh = SweepBasis::new(segments.clone(), 2., 0.0)
                .unwrap()
                .mesh(progress, false)
                .unwrap();
            assert_eq!(got.as_ref(), fresh.as_ref());
            let prefix = got.prefix.as_ref().unwrap();
            assert!(Arc::ptr_eq(&prefix.data, &full));
            let count = prefix.triangle_count;
            assert_eq!(got.triangles[..count], full.triangles[..count]);
            assert!(got.triangles.len() - count <= 6 * SIDES);
        }
    }

    #[test]
    fn a_reveal_just_past_a_sample_closes_without_a_degenerate_tangent() {
        let corner = [1., 0., 0.];
        let segments: Segments = vec![[[0., 0., 0.], corner], [corner, [1., 1., 0.]]].into();
        let mut warm = SweepBasis::new(segments.clone(), 0.2, 0.0).unwrap();
        warm.mesh(1., false).unwrap();
        let mut cold = SweepBasis::new(segments, 0.2, 0.0).unwrap();
        let expected = cold.mesh(0.5, false).unwrap();
        assert_eq!(expected.vertices.last(), Some(&corner));
        assert_eq!(expected.vertices.len(), 2 * SIDES + 2);

        let just_past = 0.5_f64.next_up();
        assert_eq!(warm.mesh(just_past, true).unwrap(), expected);
        assert_eq!(cold.mesh(just_past, false).unwrap(), expected);
    }

    #[test]
    fn radius_and_degenerate_centerline_are_rejected() {
        let degenerate = tube(Expr::Tuple(vec![Expr::Num(0.), Expr::Num(0.), Expr::Num(1.)]));
        assert!(degenerate.mesh(0, &Environment::new(), None, 1., 1., 0.0).is_err());
        assert!(degenerate.mesh(0, &Environment::new(), None, 0., 1., 0.0).is_err());
        let non_finite = tube(Expr::Tuple(vec![Expr::Num(0.), Expr::Num(0.), Expr::Num(f64::NAN)]));
        assert!(non_finite.mesh(0, &Environment::new(), None, 1., 1., 0.0).is_err());
    }

    #[test]
    fn tapered_reveal_reuses_frames_without_changing_geometry() {
        let points = (0..48)
            .map(|i| {
                let theta = f64::from(i) * 0.22;
                [18. * theta.cos(), 18. * theta.sin(), theta]
            })
            .collect::<Vec<_>>();
        let segments: Segments = points.windows(2).map(|p| [p[0], p[1]]).collect::<Vec<_>>().into();
        let mut cached = SweepBasis::new(segments.clone(), 2., 0.85).unwrap();
        let _full = cached.mesh(1., false).unwrap();
        for progress in [0.15, 0.42, 0.78, 0.95] {
            let got = cached.mesh(progress, true).unwrap();
            let fresh = SweepBasis::new(segments.clone(), 2., 0.85)
                .unwrap()
                .mesh(progress, false)
                .unwrap();
            assert_eq!(got.as_ref(), fresh.as_ref());
        }
    }

    #[test]
    fn circular_sweep_emits_radial_smooth_normals() {
        let tube = tube(Expr::Tuple(vec![Expr::Num(0.), Expr::Num(0.), Expr::Ident("u".into())]));
        let mesh = tube.mesh(0, &Environment::new(), None, 2., 1., 0.0).unwrap();
        assert!(!mesh.two_sided);
        let normals = mesh.normals.as_ref().expect("Tube emits smooth normals");
        assert_eq!(normals.len(), mesh.vertices.len());
        let cap_start = mesh.vertices.len() - 2;
        for (v, n) in mesh.vertices[..cap_start].iter().zip(&normals[..cap_start]) {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-5);
            assert!(n[2].abs() < 1e-5);
            assert!((f64::from(n[0]) * 2. - v[0]).abs() < 1e-5);
            assert!((f64::from(n[1]) * 2. - v[1]).abs() < 1e-5);
        }
        assert!((normals[cap_start][2] + 1.0).abs() < 1e-5);
        assert!((normals[cap_start + 1][2] - 1.0).abs() < 1e-5);
    }
}
