//! Depth-tested raster geometry. Strokes and triangle vertices share the same
//! orthographic camera coordinates and depth as solid ray intersections.
use super::*;
use kurbo::Vec2;

#[derive(Clone, Copy)]
pub(super) struct Vertex {
    pub(super) point: Point,
    pub(super) depth: f64,
}
impl Vertex {
    pub(super) fn new(camera: Camera, model: V3) -> Self {
        let [x, y] = camera.xy(model);
        Self {
            point: Point::new(x, y),
            depth: dot(camera.eye, model),
        }
    }
}

pub(super) enum Geometry {
    Box {
        pose: Pose,
        half: V3,
        dir: V3,
    },
    Sphere {
        projected_center: V3,
        radius: f64,
        center_depth: f64,
        eye: V3,
    },
    Cylinder {
        pose: Pose,
        radius: f64,
        half_height: f64,
        dir: V3,
    },
    Stroke {
        from: Vertex,
        to: Vertex,
        delta: Vec2,
        inv_len_sq: f64,
        radius_sq: f64,
    },
    Triangle {
        origin: Vertex,
        u: Vec2,
        v: Vec2,
        inv_area: f64,
        du: f64,
        dv: f64,
        normal: V3,
    },
}

impl Geometry {
    pub(super) fn box_or_sphere(
        kind: Kind,
        pose: Pose,
        half: V3,
        camera: Camera,
        world: Affine,
    ) -> (Self, Rect) {
        let [cx, cy] = camera.xy(pose.o);
        let extent = |v: V3| {
            dot(v, pose.u).abs() * half[0]
                + dot(v, pose.v).abs() * half[1]
                + dot(v, pose.n).abs() * half[2]
        };
        let (geometry, rx, ry) = if kind == Kind::Sphere {
            let radius = half[0];
            let center_depth = dot(camera.eye, pose.o);
            (
                Self::Sphere {
                    projected_center: sub(pose.o, mul(camera.eye, center_depth)),
                    radius,
                    center_depth,
                    eye: camera.eye,
                },
                radius,
                radius,
            )
        } else {
            (
                Self::Box {
                    pose,
                    half,
                    dir: [
                        dot(camera.eye, pose.u),
                        dot(camera.eye, pose.v),
                        dot(camera.eye, pose.n),
                    ],
                },
                extent(camera.right),
                extent(camera.down),
            )
        };
        let bounds = world.transform_rect_bbox(Rect::new(cx - rx, cy - ry, cx + rx, cy + ry));
        (geometry, bounds)
    }

    pub(super) fn cylinder(
        pose: Pose,
        radius: f64,
        half_height: f64,
        camera: Camera,
        world: Affine,
    ) -> (Self, Rect) {
        let [cx, cy] = camera.xy(pose.o);
        let rx = super::super::cylinder_extent(pose, radius, half_height, camera.right);
        let ry = super::super::cylinder_extent(pose, radius, half_height, camera.down);
        (
            Self::Cylinder {
                pose,
                radius,
                half_height,
                dir: [
                    dot(camera.eye, pose.u),
                    dot(camera.eye, pose.v),
                    dot(camera.eye, pose.n),
                ],
            },
            world.transform_rect_bbox(Rect::new(cx - rx, cy - ry, cx + rx, cy + ry)),
        )
    }

    pub(super) fn stroke(from: Vertex, to: Vertex, radius: f64, world: Affine) -> (Self, Rect) {
        let delta = to.point - from.point;
        let len_sq = delta.hypot2();
        let inv_len_sq = if len_sq > 1e-16 { 1. / len_sq } else { 0. };
        let bounds = world
            .transform_rect_bbox(Rect::from_points(from.point, to.point).inflate(radius, radius));
        (
            Self::Stroke {
                from,
                to,
                delta,
                inv_len_sq,
                radius_sq: radius * radius,
            },
            bounds,
        )
    }

    pub(super) fn triangle(
        [origin, b, c]: [Vertex; 3],
        normal: V3,
        world: Affine,
    ) -> Option<(Self, Rect)> {
        let u = b.point - origin.point;
        let v = c.point - origin.point;
        let area = u.cross(v);
        if !area.is_finite() || area.abs() < 1e-10 {
            return None;
        }
        let [du, dv] = [b.depth - origin.depth, c.depth - origin.depth];
        let [a, b, c] = [origin.point, b.point, c.point].map(|p| world * p);
        let bounds = Rect::new(
            a.x.min(b.x).min(c.x),
            a.y.min(b.y).min(c.y),
            a.x.max(b.x).max(c.x),
            a.y.max(b.y).max(c.y),
        );
        Some((
            Self::Triangle {
                origin,
                u,
                v,
                inv_area: 1. / area,
                du,
                dv,
                normal,
            },
            bounds,
        ))
    }

    pub(super) fn intersect(&self, q: V3, pt: Point) -> Option<(f64, V3)> {
        match *self {
            Self::Box { pose, half, dir } => intersect_box(pose, half, dir, q),
            Self::Sphere {
                projected_center,
                radius,
                center_depth,
                eye,
            } => {
                // The ray origin and projected center lie in the camera plane.
                let d = sub(q, projected_center);
                let h2 = radius * radius - dot(d, d);
                if h2 < 0. {
                    return None;
                }
                let h = h2.sqrt();
                Some((center_depth + h, mul(add(d, mul(eye, h)), 1. / radius)))
            },
            Self::Cylinder {
                pose,
                radius,
                half_height,
                dir,
            } => intersect_cylinder(pose, radius, half_height, dir, q),
            Self::Stroke {
                from,
                to,
                delta,
                inv_len_sq,
                radius_sq,
            } => {
                let d = pt - from.point;
                let p = if inv_len_sq == 0. {
                    if to.depth > from.depth { 1. } else { 0. }
                } else {
                    (d.dot(delta) * inv_len_sq).clamp(0., 1.)
                };
                ((d - p * delta).hypot2() <= radius_sq)
                    .then_some((from.depth + p * (to.depth - from.depth), [0.; 3]))
            },
            Self::Triangle {
                origin,
                u,
                v,
                inv_area,
                du,
                dv,
                normal,
            } => {
                let d = pt - origin.point;
                let a = d.cross(v) * inv_area;
                let b = u.cross(d) * inv_area;
                // A small tolerance lets adjacent triangles meet without cracks.
                (a >= -1e-9 && b >= -1e-9 && a + b <= 1. + 1e-9)
                    .then_some((origin.depth + a * du + b * dv, normal))
            },
        }
    }
}

fn intersect_box(pose: Pose, half: V3, dir: V3, q: V3) -> Option<(f64, V3)> {
    let o = pose.local_point(q);
    let mut far = f64::NEG_INFINITY;
    let mut near = f64::INFINITY;
    let mut axis = 0;
    for (i, origin) in o.into_iter().enumerate() {
        let d = dir[i];
        let w = half[i];
        if d.abs() < 1e-10 {
            if origin.abs() > w {
                return None;
            }
            continue;
        }
        let a = (-w - origin) / d;
        let b = (w - origin) / d;
        far = far.max(a.min(b));
        if a.max(b) < near {
            near = a.max(b);
            axis = i;
        }
    }
    if far > near {
        return None;
    }
    let mut n = [0.; 3];
    n[axis] = dir[axis].signum();
    Some((near, pose.vector(n)))
}

// Intersect the radial cylinder and the axial slab. A ray is parametrized
// toward the eye; the greater surviving depth is the visible surface.
fn intersect_cylinder(
    pose: Pose,
    radius: f64,
    half_height: f64,
    [dx, dy, dz]: V3,
    q: V3,
) -> Option<(f64, V3)> {
    let [x, y, z] = pose.local_point(q);
    let a = dx * dx + dy * dy;
    let r2 = radius * radius;
    let (radial_lo, radial_hi) = if a <= 1e-24 {
        if x * x + y * y > r2 {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let cross = x * dy - y * dx;
        let discriminant = a * r2 - cross * cross;
        if discriminant < 0. {
            return None;
        }
        let mid = -(x * dx + y * dy) / a;
        let span = discriminant.sqrt() / a;
        (mid - span, mid + span)
    };
    let (axial_lo, axial_hi) = if dz.abs() <= 1e-12 {
        if z.abs() > half_height {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let sign = dz.signum();
        ((-sign * half_height - z) / dz, (sign * half_height - z) / dz)
    };
    let depth = radial_hi.min(axial_hi);
    if radial_lo.max(axial_lo) > depth {
        return None;
    }
    let normal = if axial_hi <= radial_hi {
        [0., 0., dz.signum()]
    } else {
        [(x + dx * depth) / radius, (y + dy * depth) / radius, 0.]
    };
    Some((depth, pose.vector(normal)))
}
