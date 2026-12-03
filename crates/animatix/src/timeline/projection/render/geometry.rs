//! Depth-tested raster geometry. Strokes and triangle vertices share the same
//! camera coordinates and depth as solid ray intersections.
use super::*;
use kurbo::Vec2;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Vertex {
    pub(super) point: Point,
    pub(super) depth: f64,
    pub(super) inverse_w: f64,
}
impl Vertex {
    pub(super) fn new(camera: Camera, model: V3) -> Self {
        let depth = dot(camera.eye, model);
        let inverse_w = camera.weight(depth).max(Camera::NEAR_W).recip();
        let [x, y] = camera.xy(model);
        Self {
            point: Point::new(x * inverse_w, y * inverse_w),
            depth,
            inverse_w,
        }
    }

    pub(super) fn depth_at(self, to: Self, t: f64) -> f64 {
        let fraction = t * to.inverse_w / ((1. - t) * self.inverse_w + t * to.inverse_w);
        self.depth + fraction * (to.depth - self.depth)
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
        origin: V3,
        right: V3,
        down: V3,
        eye: V3,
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
        inverse_w: [f64; 2],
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
        let bounds = if camera.is_perspective() {
            let bounds_pose = if kind == Kind::Sphere {
                Pose {
                    o: pose.o,
                    ..Pose::ID
                }
            } else {
                pose
            };
            camera.bounds(box_corners(bounds_pose, half), world)
        } else {
            world.transform_rect_bbox(Rect::new(cx - rx, cy - ry, cx + rx, cy + ry))
        };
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
        let axes = [pose.u, pose.v, pose.n];
        (
            Self::Cylinder {
                pose,
                radius,
                half_height,
                origin: axes.map(|axis| -dot(pose.o, axis)),
                right: axes.map(|axis| dot(camera.right, axis)),
                down: axes.map(|axis| dot(camera.down, axis)),
                eye: axes.map(|axis| dot(camera.eye, axis)),
            },
            if camera.is_perspective() {
                camera.bounds(box_corners(pose, [radius, radius, half_height]), world)
            } else {
                world.transform_rect_bbox(Rect::new(cx - rx, cy - ry, cx + rx, cy + ry))
            },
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
        let inverse_w = [b.inverse_w, c.inverse_w];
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
                inverse_w,
                normal,
            },
            bounds,
        ))
    }

    fn intersect_projected<const PERSPECTIVE: bool>(&self, pt: Point) -> Option<Hit> {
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
                origin,
                right,
                down,
                eye,
            } => {
                let ray_origin = add(origin, add(mul(right, pt.x), mul(down, pt.y)));
                cylinder_interval::<1>(pose, radius, half_height, eye, ray_origin)
                    .map(|[front]| front)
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
                ((d - p * delta).hypot2() <= radius_sq).then(|| {
                    let depth = if PERSPECTIVE {
                        from.depth_at(to, p)
                    } else {
                        from.depth + p * (to.depth - from.depth)
                    };
                    (depth, HitFace::Unlit)
                })
            },
            Self::Triangle {
                origin,
                u,
                v,
                inv_area,
                du,
                dv,
                inverse_w,
                ..
            } => {
                let d = pt - origin.point;
                let a = d.cross(v) * inv_area;
                let b = u.cross(d) * inv_area;
                // A small tolerance lets adjacent triangles meet without cracks.
                if a < -1e-9 || b < -1e-9 || a + b > 1. + 1e-9 {
                    return None;
                }
                let (a, b) = if PERSPECTIVE {
                    let sum = (1. - a - b) * origin.inverse_w + a * inverse_w[0] + b * inverse_w[1];
                    (a * inverse_w[0] / sum, b * inverse_w[1] / sum)
                } else {
                    (a, b)
                };
                Some((origin.depth + a * du + b * dv, HitFace::Triangle([a, b])))
            },
        }
    }

    #[cfg(test)]
    pub(super) fn intersect(&self, pt: Point) -> Option<Hit> {
        self.intersect_projected::<false>(pt)
    }

    #[inline]
    pub(super) fn intersect_sectioned(
        &self,
        pt: Point,
        inverse_distance: f64,
        sections: Option<&[SectionPlane]>,
    ) -> Option<Hit> {
        if inverse_distance == 0. && sections.is_none() {
            return self.intersect_projected::<false>(pt);
        }
        let [front, back] = self.surfaces(pt, inverse_distance, sections);
        front.or(back)
    }

    pub(super) fn surfaces(
        &self,
        pt: Point,
        inverse_distance: f64,
        sections: Option<&[SectionPlane]>,
    ) -> [Option<Hit>; 2] {
        let sections = sections.unwrap_or_default();
        let near = Camera::near_depth_at(inverse_distance);
        let retained = |depth| depth <= near + near.abs() * 1e-12;
        let mut interval = match *self {
            Self::Box(ref ray) => ray.surface_interval(pt, inverse_distance),
            Self::Sphere {
                center,
                radius,
                center_depth,
            } => sphere_interval(pt, center, radius, center_depth, inverse_distance),
            Self::Cylinder {
                pose,
                radius,
                half_height,
                origin,
                right,
                down,
                eye,
            } => {
                // Transform Camera::ray into cylinder coordinates before adding the offset.
                let screen = add(mul(right, pt.x), mul(down, pt.y));
                let direction = sub(eye, mul(screen, inverse_distance));
                cylinder_interval::<2>(pose, radius, half_height, direction, add(origin, screen))
            },
            Self::Stroke { .. } | Self::Triangle { .. } => {
                let hit = if inverse_distance == 0. {
                    self.intersect_projected::<false>(pt)
                } else {
                    self.intersect_projected::<true>(pt)
                };
                let hit = hit.filter(|&(depth, _)| {
                    retained(depth)
                        && sections.iter().all(|plane| plane.keeps(pt, depth, inverse_distance))
                });
                return [hit, None];
            },
        };
        let Some([mut back, mut front]) = interval.take() else {
            return [None; 2];
        };
        for plane in sections {
            let (constant, slope) = plane.ray_equation(pt, inverse_distance);
            let cap = || section_face(*plane, matches!(self, Self::Sphere { .. }));
            if slope.abs() <= 1e-12 {
                if constant < -1e-7 {
                    return [None; 2];
                }
            } else {
                let depth = -constant / slope;
                if slope > 0. && depth > back.0 {
                    back = (depth, cap());
                } else if slope < 0. && depth < front.0 {
                    front = (depth, cap());
                }
            }
            if back.0 > front.0 + 1e-7 {
                return [None; 2];
            }
        }
        [
            retained(front.0).then_some(front),
            (retained(back.0) && (front.0 - back.0).abs() > 1e-9).then_some(back),
        ]
    }
}

type Hit = (f64, HitFace);

fn sphere_interval(
    pt: Point,
    center: Point,
    radius: f64,
    center_depth: f64,
    inverse_distance: f64,
) -> Option<[Hit; 2]> {
    if inverse_distance == 0. {
        let delta = pt - center;
        let h2 = radius * radius - delta.hypot2();
        return (h2 >= 0.).then(|| {
            let h = h2.sqrt();
            [-h, h].map(|span| (center_depth + span, HitFace::Normal([delta.x, delta.y, span])))
        });
    }
    let q = [pt.x - center.x, pt.y - center.y, -center_depth];
    let dir = [-pt.x * inverse_distance, -pt.y * inverse_distance, 1.];
    let a = dot(dir, dir);
    let middle = -dot(q, dir) / a;
    let perpendicular = add(q, mul(dir, middle));
    let span_sq = (radius * radius - dot(perpendicular, perpendicular)) / a;
    if span_sq < 0. {
        return None;
    }
    Some(
        [middle - span_sq.sqrt(), middle + span_sq.sqrt()]
            .map(|z| (z, HitFace::Normal(add(q, mul(dir, z))))),
    )
}

#[derive(Clone, Copy)]
pub(super) enum HitFace {
    Box(usize),
    Normal(V3),
    Section(V3),
    Unlit,
    Triangle([f64; 2]),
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
    axes: [V3; 3],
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
            axes,
            max_depth: dot(camera.eye, pose.o)
                + (0..3).map(|i| dirs[i].abs() * half[i]).sum::<f64>(),
        }
    }

    pub(super) fn intersect(&self, pt: Point) -> Option<(f64, usize)> {
        self.intersect_interval(pt).map(|(_, front, axis)| {
            (front, axis * 2 + usize::from(self.slabs[axis].eye.is_sign_positive()))
        })
    }

    pub(super) fn normals(&self) -> [V3; 6] {
        std::array::from_fn(|face| {
            let axis = self.axes[face / 2];
            if face % 2 == 0 { mul(axis, -1.) } else { axis }
        })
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

    fn surface_interval(&self, pt: Point, inverse_distance: f64) -> Option<[Hit; 2]> {
        let mut back = (f64::NEG_INFINITY, HitFace::Box(0));
        let mut front = (f64::INFINITY, HitFace::Box(0));
        for (i, slab) in self.slabs.iter().enumerate() {
            let screen = slab.right * pt.x + slab.down * pt.y;
            let origin = screen + slab.offset;
            let dir = slab.eye - screen * inverse_distance;
            if dir.abs() <= 1e-12 {
                if origin.abs() > slab.half {
                    return None;
                }
                continue;
            }
            let sign = usize::from(dir > 0.);
            let cap = slab.half.copysign(dir);
            let lo = (-cap - origin) / dir;
            let hi = (cap - origin) / dir;
            if lo > back.0 {
                back = (lo, HitFace::Box(i * 2 + 1 - sign));
            }
            if hi < front.0 {
                front = (hi, HitFace::Box(i * 2 + sign));
            }
        }
        (back.0 <= front.0).then_some([back, front])
    }
}

// Intersect the radial cylinder and the axial slab. A ray is parametrized
// toward the eye. Opaque orthographic tracing only requests the front normal.
fn cylinder_interval<const N: usize>(
    pose: Pose,
    radius: f64,
    half_height: f64,
    [dx, dy, dz]: V3,
    [x, y, z]: V3,
) -> Option<[Hit; N]> {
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
    let hit = |depth, cap, sign| {
        let normal = if cap {
            [0., 0., sign]
        } else {
            [(x + dx * depth) / radius, (y + dy * depth) / radius, 0.]
        };
        (depth, HitFace::Normal(pose.vector(normal)))
    };
    Some(std::array::from_fn(|i| {
        if i == N - 1 {
            hit(front, axial_hi <= radial_hi, dz.signum())
        } else {
            hit(back, axial_lo >= radial_lo, -dz.signum())
        }
    }))
}

fn section_face(plane: super::SectionPlane, camera_space: bool) -> HitFace {
    HitFace::Section(mul(
        if camera_space {
            plane.projected_normal
        } else {
            plane.normal
        },
        -1.,
    ))
}
