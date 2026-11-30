//! Depth-tested raster geometry. Strokes and triangle vertices share the same
//! orthographic camera coordinates and depth as solid ray intersections.
use super::*;
use kurbo::Vec2;

#[derive(Clone, Copy, PartialEq)]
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

#[derive(Clone, PartialEq)]
pub(super) enum Geometry {
    Box(BoxRay),
    Sphere {
        center: Point,
        radius: f64,
        center_depth: f64,
    },
    Cylinder {
        pose: Pose,
        radius: f64,
        half_height: f64,
        dir: V3,
        camera: Camera,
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
                    center: Point::new(cx, cy),
                    radius,
                    center_depth,
                },
                radius,
                radius,
            )
        } else {
            (
                Self::Box(BoxRay::new(pose, half, camera)),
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
                camera,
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

    pub(super) fn intersect(&self, pt: Point) -> Option<(f64, HitFace)> {
        match *self {
            Self::Box(ref ray) => {
                ray.intersect(pt).map(|(depth, face)| (depth, HitFace::Box(face)))
            },
            Self::Sphere {
                center,
                radius,
                center_depth,
            } => {
                let delta = pt - center;
                let h2 = radius * radius - delta.hypot2();
                if h2 < 0. {
                    return None;
                }
                let h = h2.sqrt();
                Some((center_depth + h, HitFace::Normal([delta.x, delta.y, h])))
            },
            Self::Cylinder {
                pose,
                radius,
                half_height,
                dir,
                camera,
            } => {
                let origin = add(mul(camera.right, pt.x), mul(camera.down, pt.y));
                intersect_cylinder(pose, radius, half_height, dir, origin)
                    .map(|(depth, normal)| (depth, HitFace::Normal(normal)))
            },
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
                    .then_some((from.depth + p * (to.depth - from.depth), HitFace::Unlit))
            },
            Self::Triangle {
                origin,
                u,
                v,
                inv_area,
                du,
                dv,
                ..
            } => {
                let d = pt - origin.point;
                let a = d.cross(v) * inv_area;
                let b = u.cross(d) * inv_area;
                // A small tolerance lets adjacent triangles meet without cracks.
                (a >= -1e-9 && b >= -1e-9 && a + b <= 1. + 1e-9)
                    .then_some((origin.depth + a * du + b * dv, HitFace::Unlit))
            },
        }
    }

    pub(super) fn intersect_sectioned(
        &self,
        pt: Point,
        camera: Camera,
        sections: Option<&[super::SectionPlane]>,
    ) -> Option<(f64, HitFace)> {
        let Some(sections) = sections.filter(|planes| !planes.is_empty()) else {
            return self.intersect(pt);
        };
        let Some((back, front, front_face)) = self.ray_interval(pt) else {
            let (depth, face) = self.intersect(pt)?;
            return sections
                .iter()
                .all(|plane| plane.keeps(camera, pt, depth))
                .then_some((depth, face));
        };
        let mut lo = back;
        let mut hi = front;
        let mut face = front_face;
        for plane in sections {
            let screen_x = dot(plane.normal, camera.right);
            let screen_y = dot(plane.normal, camera.down);
            let depth_axis = dot(plane.normal, camera.eye);
            let remainder = plane.offset - screen_x * pt.x - screen_y * pt.y;
            if depth_axis > 1e-10 {
                lo = lo.max(remainder / depth_axis);
            } else if depth_axis < -1e-10 {
                let cap_depth = remainder / depth_axis;
                if cap_depth < hi {
                    hi = cap_depth;
                    face = section_face(*plane, camera, matches!(self, Self::Sphere { .. }));
                }
            } else if remainder > 1e-7 {
                return None;
            }
            if lo > hi + 1e-7 {
                return None;
            }
        }
        self.contains_at_depth(pt, hi).then_some((hi, face))
    }

    fn ray_interval(&self, pt: Point) -> Option<(f64, f64, HitFace)> {
        match *self {
            Self::Box(ref ray) => {
                let (back, front, face) = ray.intersect_interval(pt)?;
                Some((back, front, HitFace::Box(face)))
            },
            Self::Sphere {
                center,
                radius,
                center_depth,
            } => {
                let delta = pt - center;
                let h2 = radius * radius - delta.hypot2();
                if h2 < 0. {
                    return None;
                }
                let h = h2.sqrt();
                Some((center_depth - h, center_depth + h, HitFace::Normal([delta.x, delta.y, h])))
            },
            Self::Cylinder {
                pose,
                radius,
                half_height,
                dir,
                camera,
            } => {
                let origin = add(mul(camera.right, pt.x), mul(camera.down, pt.y));
                intersect_cylinder_interval(pose, radius, half_height, dir, origin)
                    .map(|(back, front, normal)| (back, front, HitFace::Normal(normal)))
            },
            _ => None,
        }
    }

    fn contains_at_depth(&self, pt: Point, depth: f64) -> bool {
        match *self {
            Self::Box(ref ray) => ray.contains(pt, depth),
            Self::Sphere {
                center,
                radius,
                center_depth,
            } => {
                let delta = pt - center;
                delta.hypot2() + (depth - center_depth).powi(2) <= radius * radius + 1e-7
            },
            Self::Cylinder {
                pose,
                radius,
                half_height,
                camera,
                ..
            } => {
                let point = add(
                    add(mul(camera.right, pt.x), mul(camera.down, pt.y)),
                    mul(camera.eye, depth),
                );
                let [x, y, z] = pose.local_point(point);
                x * x + y * y <= radius * radius + 1e-7 && z.abs() <= half_height + 1e-7
            },
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum HitFace {
    Box(usize),
    Normal(V3),
    Section(V3),
    Unlit,
}

#[derive(Clone, PartialEq)]
struct Slab {
    right: f64,
    down: f64,
    eye: f64,
    offset: f64,
    near: f64,
    far: f64,
    half: f64,
    inverse: Option<f64>,
}

#[derive(Clone, PartialEq)]
pub(super) struct BoxRay {
    slabs: [Slab; 3],
    pub(super) normals: [V3; 3],
    pub(super) max_depth: f64,
}

impl BoxRay {
    fn new(pose: Pose, half: V3, camera: Camera) -> Self {
        let axes = [pose.u, pose.v, pose.n];
        let dirs = axes.map(|axis| dot(camera.eye, axis));
        let slabs = std::array::from_fn(|i| {
            let dir = dirs[i];
            let inverse = (dir.abs() >= 1e-10).then(|| 1. / dir);
            let near = half[i].copysign(dir) * inverse.unwrap_or_default();
            Slab {
                right: dot(camera.right, axes[i]),
                down: dot(camera.down, axes[i]),
                eye: dir,
                offset: -dot(pose.o, axes[i]),
                near,
                far: -near,
                half: half[i],
                inverse,
            }
        });
        Self {
            slabs,
            normals: std::array::from_fn(|i| mul(axes[i], dirs[i].signum())),
            max_depth: dot(camera.eye, pose.o)
                + (0..3).map(|i| dirs[i].abs() * half[i]).sum::<f64>(),
        }
    }

    pub(super) fn intersect(&self, pt: Point) -> Option<(f64, usize)> {
        self.intersect_interval(pt).map(|(_, front, face)| (front, face))
    }

    fn intersect_interval(&self, pt: Point) -> Option<(f64, f64, usize)> {
        let mut far = f64::NEG_INFINITY;
        let mut near = f64::INFINITY;
        let mut face = 0;
        for (i, slab) in self.slabs.iter().enumerate() {
            let origin = slab.right * pt.x + slab.down * pt.y + slab.offset;
            let Some(inverse) = slab.inverse else {
                if origin.abs() > slab.half {
                    return None;
                }
                continue;
            };
            let delta = origin * inverse;
            far = far.max(slab.far - delta);
            let near_face = slab.near - delta;
            if near_face < near {
                near = near_face;
                face = i;
            }
        }
        (far <= near).then_some((far, near, face))
    }

    fn contains(&self, pt: Point, depth: f64) -> bool {
        self.slabs.iter().all(|slab| {
            let coordinate = slab.right * pt.x + slab.down * pt.y + slab.eye * depth + slab.offset;
            coordinate.abs() <= slab.half + 1e-7
        })
    }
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
    intersect_cylinder_interval(pose, radius, half_height, [dx, dy, dz], q)
        .map(|(_, depth, normal)| (depth, normal))
}

fn intersect_cylinder_interval(
    pose: Pose,
    radius: f64,
    half_height: f64,
    [dx, dy, dz]: V3,
    q: V3,
) -> Option<(f64, f64, V3)> {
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
    let back = radial_lo.max(axial_lo);
    let front = radial_hi.min(axial_hi);
    if back > front {
        return None;
    }
    let normal = if axial_hi <= radial_hi {
        [0., 0., dz.signum()]
    } else {
        [(x + dx * front) / radius, (y + dy * front) / radius, 0.]
    };
    Some((back, front, pose.vector(normal)))
}

fn section_face(plane: super::SectionPlane, camera: Camera, camera_space: bool) -> HitFace {
    let normal = mul(plane.normal, -1.);
    if camera_space {
        HitFace::Section([
            dot(normal, camera.right),
            dot(normal, camera.down),
            dot(normal, camera.eye),
        ])
    } else {
        HitFace::Section(normal)
    }
}
