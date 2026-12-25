//! Conservative section tests for render work and camera-space ray equations.
use super::*;

const EPSILON: f64 = 1e-7;
/// Kept at 4 because `spatial.wgsl` passes section planes as per-instance
/// vertex attributes (`@location(11..=14)`), already using 15 of the 16
/// vertex attributes allowed by WebGL2/WebGPU downlevel limits.
pub(super) const MAX_GPU_SECTION_PLANES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SectionPlane {
    pub(super) normal: V3,
    pub(super) offset: f64,
    pub(super) projected_normal: V3,
    pub(super) cap_color: [f32; 4],
    pub(super) hatch: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Cut {
    Keep,
    Intersects,
    Drop,
}

impl SectionPlane {
    fn from_local(
        normal: V3,
        offset: f64,
        pose: Pose,
        camera: Camera,
        cap_color: [f32; 4],
        hatch: bool,
    ) -> Self {
        let normal = unit(normal);
        let point = add(pose.o, pose.vector(mul(normal, offset)));
        let normal = unit(pose.vector(normal));
        Self {
            normal,
            offset: dot(point, normal),
            projected_normal: [camera.right, camera.down, camera.eye].map(|axis| dot(normal, axis)),
            cap_color,
            hatch,
        }
    }

    pub(super) fn screen_distance(self, point: Point) -> f64 {
        self.projected_normal[0] * point.x + self.projected_normal[1] * point.y - self.offset
    }

    pub(super) fn ray_equation(self, point: Point, inverse_distance: f64) -> (f64, f64) {
        let screen = self.screen_distance(point);
        let slope = self.projected_normal[2] - (screen + self.offset) * inverse_distance;
        (screen, slope)
    }

    pub(super) fn keeps(self, point: Point, depth: f64, inverse_distance: f64) -> bool {
        let (constant, slope) = self.ray_equation(point, inverse_distance);
        constant + slope * depth >= -EPSILON
    }
}

/// Convert the view-independent section planes into the coordinates used by
/// one solid's source vertices. The fixed WebGL2 shader handles four planes;
/// callers leave the GPU path when a deeper intersection stack is required.
pub(super) fn gpu_clip_planes(
    sections: Option<&[SectionPlane]>,
    pose: Pose,
    scale: f64,
) -> Option<Vec<[f64; 4]>> {
    let sections = sections.unwrap_or_default();
    if sections.len() > MAX_GPU_SECTION_PLANES {
        return None;
    }
    let planes: Vec<_> = sections
        .iter()
        .map(|plane| {
            let normal = [pose.u, pose.v, pose.n].map(|axis| dot(plane.normal, axis) * scale);
            let constant = dot(plane.normal, pose.o) - plane.offset;
            [normal[0], normal[1], normal[2], constant]
        })
        .collect();
    planes
        .iter()
        .flatten()
        .all(|value| value.is_finite() && (*value as f32).is_finite())
        .then_some(planes)
}

pub(super) fn section_planes(
    _geometry: &ProjectedGeometry,
    sample: ModelSample,
    pose: Pose,
    camera: Camera,
    inherited: Option<Arc<[SectionPlane]>>,
) -> Option<Arc<[SectionPlane]>> {
    let (Some(normal), Some(offset)) = (sample.section_normal, sample.section_offset) else {
        return inherited;
    };
    let mut sections = inherited.as_deref().map_or_else(Vec::new, <[_]>::to_vec);
    sections.push(SectionPlane::from_local(
        normal,
        f64::from(offset),
        pose,
        camera,
        sample.section_cap_color,
        sample.section_hatch,
    ));
    Some(sections.into())
}

fn classify(sections: Option<&[SectionPlane]>, range: impl Fn(&SectionPlane) -> (f64, f64)) -> Cut {
    let mut cut = Cut::Keep;
    for plane in sections.unwrap_or_default() {
        let (lower, upper) = range(plane);
        if upper < -EPSILON {
            return Cut::Drop;
        }
        // Include near-boundary cases in the exact clip, even after roundoff.
        if lower <= EPSILON || lower.is_nan() {
            cut = Cut::Intersects;
        }
    }
    cut
}

pub(super) fn classify_model(
    sections: Option<&[SectionPlane]>,
    pose: Pose,
    center: V3,
    extent: impl Fn(V3) -> f64,
) -> Cut {
    classify(sections, |plane| {
        let n = [pose.u, pose.v, pose.n].map(|axis| dot(plane.normal, axis));
        let mid = dot(plane.normal, pose.o) + dot(n, center) - plane.offset;
        let span = extent(n);
        (mid - span, mid + span)
    })
}

pub(super) fn classify_mesh(sections: Option<&[SectionPlane]>, pose: Pose, bounds: [V3; 2]) -> Cut {
    let half = mul(sub(bounds[1], bounds[0]), 0.5);
    let center = add(bounds[0], half);
    classify_model(sections, pose, center, |n| dot(half, n.map(f64::abs)))
}

pub(super) fn classify_piece(
    sections: Option<&[SectionPlane]>,
    geometry: &Geometry,
    camera: Camera,
) -> Cut {
    if camera.is_perspective() && sections.is_some() {
        return Cut::Intersects;
    }
    classify(sections, |plane| match *geometry {
        Geometry::Stroke {
            from,
            to,
            radius_sq,
            ..
        } => {
            let [x, y, z] = plane.projected_normal;
            let from = plane.screen_distance(from.point) + z * from.depth;
            let to = plane.screen_distance(to.point) + z * to.depth;
            let span = x.hypot(y) * radius_sq.sqrt();
            (from.min(to) - span, from.max(to) + span)
        },
        Geometry::Triangle {
            origin,
            u,
            v,
            du,
            dv,
            ..
        } => {
            let n = plane.projected_normal;
            let a = plane.screen_distance(origin.point) + n[2] * origin.depth;
            let b = a + dot(n, [u.x, u.y, du]);
            let c = a + dot(n, [v.x, v.y, dv]);
            (a.min(b).min(c), a.max(b).max(c))
        },
        _ => (-f64::INFINITY, f64::INFINITY),
    })
}

pub(super) fn classify_surface(
    sections: Option<&[SectionPlane]>,
    surface: &Surface,
    camera: Camera,
    inverse: Affine,
) -> Cut {
    if camera.is_perspective() && sections.is_some() {
        return Cut::Intersects;
    }
    classify(sections, |plane| {
        let bounds = surface.bounds;
        [
            Point::new(bounds.x0, bounds.y0),
            Point::new(bounds.x1, bounds.y0),
            Point::new(bounds.x1, bounds.y1),
            Point::new(bounds.x0, bounds.y1),
        ]
        .map(|point| {
            let local = inverse * point;
            let q = add(mul(camera.right, local.x), mul(camera.down, local.y));
            plane.screen_distance(local) + plane.projected_normal[2] * surface.depth(q)
        })
        .into_iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| (lo.min(d), hi.max(d)))
    })
}
