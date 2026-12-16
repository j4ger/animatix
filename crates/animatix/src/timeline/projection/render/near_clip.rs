//! Clip perspective spatial patches and 3D mesh bounds against `w >= Camera::NEAR_W`
//! and viewport bounds before topological/painter ordering in `plane_order.rs`.
use super::Camera;
use crate::scene::{SpatialPatch, SpatialShape};
use kurbo::{Point, Rect};

/// A planar patch clipped to `w >= Camera::NEAR_W` and viewport bounds, with
/// projected coordinates `[x / w, y / w, z / w]`.
pub(super) struct ClippedPolygon {
    pub(super) vertices: Vec<[f64; 3]>,
    pub(super) extent: Rect,
    basis: [[f64; 3]; 3],
    det: f64,
}

impl ClippedPolygon {
    pub(super) fn depth(&self, x: f64, y: f64) -> f64 {
        let [a, b, c] = self.basis;
        let u = ((x - a[0]) * (c[1] - a[1]) - (y - a[1]) * (c[0] - a[0])) / self.det;
        let v = ((b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])) / self.det;
        a[2] + u * (b[2] - a[2]) + v * (c[2] - a[2])
    }

    pub(super) fn mean_depth(&self) -> f64 {
        self.vertices.iter().map(|v| v[2]).sum::<f64>() / self.vertices.len() as f64
    }

    pub(super) fn points(&self) -> Vec<Point> {
        self.vertices.iter().map(|&[x, y, _]| Point::new(x, y)).collect()
    }

    pub(super) fn z_range(&self) -> (f64, f64) {
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        for &[_, _, z] in &self.vertices {
            min = min.min(z);
            max = max.max(z);
        }
        (min, max)
    }
}

pub(super) enum ClippedPatch {
    Planar(ClippedPolygon),
    Bounds {
        extent: Rect,
        z_min: f64,
        z_max: f64,
    },
}

impl ClippedPatch {
    pub(super) fn extent(&self) -> Rect {
        match self {
            Self::Planar(poly) => poly.extent,
            Self::Bounds { extent, .. } => *extent,
        }
    }

    pub(super) fn mean_depth(&self) -> f64 {
        match self {
            Self::Planar(poly) => poly.mean_depth(),
            Self::Bounds { z_min, z_max, .. } => 0.5 * (z_min + z_max),
        }
    }

    pub(super) fn points(&self) -> Vec<Point> {
        match self {
            Self::Planar(poly) => poly.points(),
            Self::Bounds { extent: r, .. } => vec![
                Point::new(r.x0, r.y0),
                Point::new(r.x1, r.y0),
                Point::new(r.x1, r.y1),
                Point::new(r.x0, r.y1),
            ],
        }
    }

    pub(super) fn z_range(&self) -> (f64, f64) {
        match self {
            Self::Planar(poly) => poly.z_range(),
            Self::Bounds { z_min, z_max, .. } => (*z_min, *z_max),
        }
    }
}

/// Returns `false` when a perspective patch lies entirely behind `w = Camera::NEAR_W`.
pub(super) fn has_visible_near_portion(patch: &SpatialPatch, camera: Camera) -> bool {
    if !camera.is_perspective() {
        return true;
    }
    match &patch.shape {
        SpatialShape::Mesh { rows, data, .. } => {
            let z_row = rows[2];
            for i in 0..8usize {
                let p = [0, 1, 2].map(|axis| data.bounds[(i >> axis) & 1][axis]);
                let z = z_row[0] * p[0] + z_row[1] * p[1] + z_row[2] * p[2] + z_row[3];
                if camera.weight(z) >= Camera::NEAR_W {
                    return true;
                }
            }
            false
        },
        _ => patch.corners.iter().any(|&[_, _, z]| camera.weight(z) >= Camera::NEAR_W),
    }
}

pub(super) fn clip_patch(
    patch: &SpatialPatch,
    camera: Camera,
    viewport: Rect,
) -> Option<ClippedPatch> {
    match &patch.shape {
        SpatialShape::Mesh { rows, data, .. } => {
            clip_mesh_bounds(*rows, data.bounds, camera, viewport)
        },
        SpatialShape::Stroke { .. } => clip_stroke_bounds(patch.corners, camera, viewport),
        _ => clip_quad(patch.corners, camera, viewport).map(ClippedPatch::Planar),
    }
}

fn clip_homogeneous_near(loop_verts: &[[f64; 3]], camera: Camera) -> Vec<[f64; 3]> {
    if !camera.is_perspective() {
        return loop_verts.to_vec();
    }
    let Some(&last) = loop_verts.last() else {
        return Vec::new();
    };
    let near_z = camera.near_depth();
    let mut out = Vec::with_capacity(loop_verts.len() + 1);
    let mut prev = last;
    let mut prev_w = camera.weight(prev[2]);
    let mut prev_in = prev_w >= Camera::NEAR_W;
    for &curr in loop_verts {
        let curr_w = camera.weight(curr[2]);
        let curr_in = curr_w >= Camera::NEAR_W;
        if prev_in != curr_in {
            let denom = prev_w - curr_w;
            if denom.abs() > 0. {
                let t = ((prev_w - Camera::NEAR_W) / denom).clamp(0., 1.);
                if t > 0. && t < 1. {
                    out.push([
                        prev[0] + (curr[0] - prev[0]) * t,
                        prev[1] + (curr[1] - prev[1]) * t,
                        near_z,
                    ]);
                }
            }
        }
        if curr_in {
            out.push(curr);
        }
        prev = curr;
        prev_w = curr_w;
        prev_in = curr_in;
    }
    out
}

fn clip_2d_half_plane(poly: &[[f64; 3]], eval: impl Fn([f64; 3]) -> f64) -> Vec<[f64; 3]> {
    let Some(&last) = poly.last() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(poly.len() + 1);
    let mut prev = last;
    let mut prev_d = eval(prev);
    for &curr in poly {
        let curr_d = eval(curr);
        if (prev_d >= 0.) != (curr_d >= 0.) {
            let denom = prev_d - curr_d;
            if denom.abs() > 0. {
                let t = (prev_d / denom).clamp(0., 1.);
                if t > 0. && t < 1. {
                    out.push([
                        prev[0] + (curr[0] - prev[0]) * t,
                        prev[1] + (curr[1] - prev[1]) * t,
                        prev[2] + (curr[2] - prev[2]) * t,
                    ]);
                }
            }
        }
        if curr_d >= 0. {
            out.push(curr);
        }
        prev = curr;
        prev_d = curr_d;
    }
    out
}

fn clip_quad(corners: [[f64; 3]; 4], camera: Camera, viewport: Rect) -> Option<ClippedPolygon> {
    let loop_verts = [corners[0], corners[1], corners[3], corners[2]];
    let near_clipped = clip_homogeneous_near(&loop_verts, camera);
    if near_clipped.len() < 3 {
        return None;
    }
    let mut projected: Vec<[f64; 3]> = near_clipped
        .into_iter()
        .map(|[x, y, z]| {
            let w = camera.weight(z).max(Camera::NEAR_W);
            [x / w, y / w, z / w]
        })
        .collect();
    if viewport.is_finite() && !viewport.is_zero_area() {
        projected = clip_2d_half_plane(&projected, |p| p[0] - viewport.x0);
        projected = clip_2d_half_plane(&projected, |p| viewport.x1 - p[0]);
        projected = clip_2d_half_plane(&projected, |p| p[1] - viewport.y0);
        projected = clip_2d_half_plane(&projected, |p| viewport.y1 - p[1]);
    }
    if projected.len() < 3 {
        return None;
    }
    let area = projected.windows(2).map(|e| e[0][0] * e[1][1] - e[0][1] * e[1][0]).sum::<f64>()
        + projected.last().unwrap()[0] * projected[0][1]
        - projected.last().unwrap()[1] * projected[0][0];
    if area.abs() <= 1e-10 {
        return None;
    }
    let a = projected[0];
    let mut best_basis = [a, projected[1], projected[2]];
    let mut best_det = 0.0f64;
    for i in 1..projected.len() - 1 {
        let b = projected[i];
        let c = projected[i + 1];
        let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
        if det.abs() > best_det.abs() {
            best_det = det;
            best_basis = [a, b, c];
        }
    }
    if best_det.abs() <= 1e-10 {
        return None;
    }
    let extent = projected
        .iter()
        .map(|&[x, y, _]| Rect::new(x, y, x, y))
        .reduce(|acc, r| acc.union(r))?;
    Some(ClippedPolygon {
        vertices: projected,
        extent,
        basis: best_basis,
        det: best_det,
    })
}

fn clip_stroke_bounds(
    corners: [[f64; 3]; 4],
    camera: Camera,
    viewport: Rect,
) -> Option<ClippedPatch> {
    let loop_verts = [corners[0], corners[1], corners[3], corners[2]];
    let near_clipped = clip_homogeneous_near(&loop_verts, camera);
    if near_clipped.is_empty() {
        return None;
    }
    let mut extent: Option<Rect> = None;
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    for [x, y, z] in near_clipped {
        let w = camera.weight(z).max(Camera::NEAR_W);
        let pt = Point::new(x / w, y / w);
        extent = Some(extent.map_or(Rect::from_points(pt, pt), |r| r.union_pt(pt)));
        let zp = z / w;
        z_min = z_min.min(zp);
        z_max = z_max.max(zp);
    }
    let mut extent = extent?;
    if viewport.is_finite() && !viewport.is_zero_area() {
        extent = extent.intersect(viewport);
    }
    if extent.is_zero_area() {
        return None;
    }
    Some(ClippedPatch::Bounds {
        extent,
        z_min,
        z_max,
    })
}

fn clip_mesh_bounds(
    rows: [[f64; 4]; 3],
    bounds: [[f64; 3]; 2],
    camera: Camera,
    viewport: Rect,
) -> Option<ClippedPatch> {
    let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
        let p = [0, 1, 2].map(|axis| bounds[(i >> axis) & 1][axis]);
        [
            rows[0][0] * p[0] + rows[0][1] * p[1] + rows[0][2] * p[2] + rows[0][3],
            rows[1][0] * p[0] + rows[1][1] * p[1] + rows[1][2] * p[2] + rows[1][3],
            rows[2][0] * p[0] + rows[2][1] * p[1] + rows[2][2] * p[2] + rows[2][3],
        ]
    });
    let near_z = camera.near_depth();
    let mut extent: Option<Rect> = None;
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    let mut include = |[x, y, z]: [f64; 3]| {
        let w = camera.weight(z).max(Camera::NEAR_W);
        let pt = Point::new(x / w, y / w);
        extent = Some(extent.map_or(Rect::from_points(pt, pt), |r| r.union_pt(pt)));
        let zp = z / w;
        z_min = z_min.min(zp);
        z_max = z_max.max(zp);
    };
    for (i, &c) in corners.iter().enumerate() {
        let wi = camera.weight(c[2]);
        let in_i = !camera.is_perspective() || wi >= Camera::NEAR_W;
        if in_i {
            include(c);
        }
        if camera.is_perspective() {
            for bit in [1usize, 2, 4] {
                if i & bit == 0 {
                    let other = corners[i | bit];
                    let wj = camera.weight(other[2]);
                    let in_j = wj >= Camera::NEAR_W;
                    if in_i != in_j {
                        let denom = wi - wj;
                        if denom.abs() > 0. {
                            let t = ((wi - Camera::NEAR_W) / denom).clamp(0., 1.);
                            include([
                                c[0] + (other[0] - c[0]) * t,
                                c[1] + (other[1] - c[1]) * t,
                                near_z,
                            ]);
                        }
                    }
                }
            }
        }
    }
    let mut extent = extent?;
    if viewport.is_finite() && !viewport.is_zero_area() {
        extent = extent.intersect(viewport);
    }
    if extent.is_zero_area() {
        return None;
    }
    Some(ClippedPatch::Bounds {
        extent,
        z_min,
        z_max,
    })
}
