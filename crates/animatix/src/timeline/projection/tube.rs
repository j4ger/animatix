//! Circular sweeps along sampled model-space curves.
use std::{cell::RefCell, sync::Arc};

use super::{
    Easing, Environment, Value,
    math::*,
    plot::{ModelPath, Segments},
};
use crate::{ast::Property, scene::SpatialMesh};
use animatix_core::spatial::SpatialRole;

const SIDES: usize = 12;
const MAX_CENTERLINE_SEGMENTS: usize = 32 * (1 << 5);
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Tube {
    path: ModelPath,
    #[cfg_attr(feature = "serde", serde(skip))]
    cached_mesh: RefCell<Option<CachedSweep>>,
}

#[derive(Clone, Debug)]
struct CachedSweep {
    segments: Segments,
    radius: f64,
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
            cached_mesh: RefCell::new(None),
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
        Ok(())
    }

    pub(super) fn animated(&self) -> bool {
        self.path.animated()
    }

    pub(super) fn freeze(&mut self, time: u64) {
        self.path.freeze(time);
        self.cached_mesh.take();
    }

    pub(super) fn mesh(
        &self,
        time: u64,
        env: &Environment,
        overrides: Option<&std::collections::HashMap<String, Value>>,
        radius: f64,
        progress: f64,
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
        if let Some(cached) = &*self.cached_mesh.borrow()
            && Arc::ptr_eq(&cached.segments, &segments)
            && cached.radius == radius
            && cached.progress == progress
        {
            return Ok(Arc::clone(&cached.mesh));
        }
        if segments.is_empty() {
            return Err("Tube centerline must contain at least two distinct points".into());
        }
        let mut centerline = Vec::with_capacity(segments.len() + 1);
        for (index, segment) in segments.iter().enumerate() {
            if index > 0 && distance_sq(segments[index - 1][1], segment[0]) > 1.0e-12 {
                return Err("Tube centerline contains a discontinuity".into());
            }
            if index == 0 {
                centerline.push(segment[0]);
            }
            if centerline.last().is_none_or(|last| distance_sq(*last, segment[1]) > 1.0e-18) {
                centerline.push(segment[1]);
            }
        }
        if centerline.len() < 2 {
            return Err("Tube centerline must contain at least two distinct points".into());
        }
        centerline = trim_centerline(&centerline, progress);
        if centerline.len() < 2 {
            let mesh = Arc::new(SpatialMesh {
                vertices: Vec::new(),
                triangles: Vec::new(),
                bounds: [[0.; 3]; 2],
            });
            *self.cached_mesh.borrow_mut() = Some(CachedSweep {
                segments,
                radius,
                progress,
                mesh: Arc::clone(&mesh),
            });
            return Ok(mesh);
        }
        if !centerline.iter().flatten().all(|value| value.is_finite()) {
            return Err("Tube centerline must contain finite Vec3 values".into());
        }
        let mesh = Arc::new(sweep(&centerline, radius)?);
        *self.cached_mesh.borrow_mut() = Some(CachedSweep {
            segments,
            radius,
            progress,
            mesh: Arc::clone(&mesh),
        });
        Ok(mesh)
    }
}

fn trim_centerline(points: &[V3], progress: f64) -> Vec<V3> {
    let progress = progress.clamp(0., 1.);
    if progress >= 1. {
        return points.to_vec();
    }
    let lengths: Vec<f64> =
        points.windows(2).map(|pair| distance_sq(pair[0], pair[1]).sqrt()).collect();
    let target = lengths.iter().sum::<f64>() * progress;
    if target <= 1.0e-12 {
        return Vec::new();
    }
    let mut result = vec![points[0]];
    let mut travelled = 0.;
    for (index, length) in lengths.into_iter().enumerate() {
        if travelled + length >= target {
            let fraction = ((target - travelled) / length).clamp(0., 1.);
            result.push(add(points[index], mul(sub(points[index + 1], points[index]), fraction)));
            break;
        }
        travelled += length;
        result.push(points[index + 1]);
    }
    result
}

fn distance_sq(a: V3, b: V3) -> f64 {
    let delta = sub(a, b);
    dot(delta, delta)
}

fn normalize(v: V3) -> Result<V3, String> {
    let length = dot(v, v).sqrt();
    if !length.is_finite() || length <= 1.0e-12 {
        Err("Tube centerline has a degenerate tangent".into())
    } else {
        Ok(mul(v, 1.0 / length))
    }
}

fn sweep(centerline: &[V3], radius: f64) -> Result<SpatialMesh, String> {
    let count = centerline.len();
    let mut tangents = Vec::with_capacity(count);
    for i in 0..count {
        let delta = if i == 0 {
            sub(centerline[1], centerline[0])
        } else if i + 1 == count {
            sub(centerline[i], centerline[i - 1])
        } else {
            sub(centerline[i + 1], centerline[i - 1])
        };
        tangents.push(normalize(delta)?);
    }

    let tangent = tangents[0];
    let axis = if tangent[0].abs() < tangent[1].abs() && tangent[0].abs() < tangent[2].abs() {
        [1., 0., 0.]
    } else if tangent[1].abs() < tangent[2].abs() {
        [0., 1., 0.]
    } else {
        [0., 0., 1.]
    };
    let mut normal = normalize(cross(tangent, axis))?;
    let mut binormal = normalize(cross(tangent, normal))?;
    let mut frames = Vec::with_capacity(count);
    frames.push((normal, binormal));
    for i in 1..count {
        // Parallel transport the previous section along the changing tangent.
        let previous = tangents[i - 1];
        let current = tangents[i];
        let rotation_axis = cross(previous, current);
        let sin = dot(rotation_axis, rotation_axis).sqrt();
        let cos = dot(previous, current).clamp(-1., 1.);
        if sin > 1.0e-10 {
            let unit_axis = mul(rotation_axis, 1. / sin);
            let angle = sin.atan2(cos);
            normal = rotate(normal, unit_axis, angle);
        } else if cos < -0.999_999 {
            normal = mul(normal, -1.);
        }
        normal = normalize(sub(normal, mul(current, dot(normal, current))))?;
        binormal = normalize(cross(current, normal))?;
        frames.push((normal, binormal));
    }

    let mut vertices = Vec::with_capacity(count * SIDES + 2);
    for (i, &(normal, binormal)) in frames.iter().enumerate() {
        for side in 0..SIDES {
            let angle = std::f64::consts::TAU * side as f64 / SIDES as f64;
            let radial = add(mul(normal, angle.cos()), mul(binormal, angle.sin()));
            vertices.push(add(centerline[i], mul(radial, radius)));
        }
    }
    let start_cap = vertices.len();
    vertices.push(centerline[0]);
    let end_cap = vertices.len();
    vertices.push(centerline[count - 1]);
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
    Ok(SpatialMesh {
        vertices,
        triangles,
        bounds,
    })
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
        let mesh = tube.mesh(0, &Environment::new(), None, 2., 1.).unwrap();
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
        let first = tube.mesh(0, &Environment::new(), None, 1., 1.).unwrap();
        let orbit = tube.mesh(1200, &Environment::new(), None, 1., 1.).unwrap();
        assert!(Arc::ptr_eq(&first, &orbit));
        assert!(first.vertices.len() <= MAX_CENTERLINE_SEGMENTS * SIDES + SIDES + 2);
    }

    #[test]
    fn stroke_progress_trims_by_centerline_length_and_caps_the_advancing_end() {
        let tube = tube(Expr::Tuple(vec![Expr::Num(0.), Expr::Num(0.), Expr::Ident("u".into())]));
        let half = tube.mesh(0, &Environment::new(), None, 1., 0.5).unwrap();
        assert!((half.vertices.last().unwrap()[2] - 0.5).abs() < 1.0e-6);
        assert_eq!(half.triangles.len(), (half.vertices.len() - 2) * 2);
        let full = tube.mesh(0, &Environment::new(), None, 1., 1.).unwrap();
        assert!((full.vertices.last().unwrap()[2] - 1.).abs() < 1.0e-6);
        assert!(!Arc::ptr_eq(&half, &full));
        let hidden = tube.mesh(0, &Environment::new(), None, 1., 0.).unwrap();
        assert!(hidden.triangles.is_empty());
    }

    #[test]
    fn radius_and_degenerate_centerline_are_rejected() {
        let degenerate = tube(Expr::Tuple(vec![Expr::Num(0.), Expr::Num(0.), Expr::Num(1.)]));
        assert!(degenerate.mesh(0, &Environment::new(), None, 1., 1.).is_err());
        assert!(degenerate.mesh(0, &Environment::new(), None, 0., 1.).is_err());
        let non_finite = tube(Expr::Tuple(vec![Expr::Num(0.), Expr::Num(0.), Expr::Num(f64::NAN)]));
        assert!(non_finite.mesh(0, &Environment::new(), None, 1., 1.).is_err());
    }
}
