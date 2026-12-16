//! Camera projection, model-space rays and rigid transforms.
use kurbo::{Affine, Point, Rect};
pub(super) type V3 = [f64; 3];
pub(super) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(super) fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(super) fn add(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] + b[i])
}
pub(super) fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] - b[i])
}
pub(super) fn mul(a: V3, s: f64) -> V3 {
    a.map(|v| v * s)
}
pub(super) fn unit(a: V3) -> V3 {
    mul(a, 1. / dot(a, a).sqrt())
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    pub o: V3,
    pub u: V3,
    pub v: V3,
    pub n: V3,
}
impl Pose {
    pub const ID: Self = Self {
        o: [0.; 3],
        u: [1., 0., 0.],
        v: [0., 1., 0.],
        n: [0., 0., 1.],
    };
    pub fn vector(self, p: V3) -> V3 {
        add(add(mul(self.u, p[0]), mul(self.v, p[1])), mul(self.n, p[2]))
    }
    pub fn compose(self, b: Self) -> Self {
        Self {
            o: add(self.o, self.vector(b.o)),
            u: self.vector(b.u),
            v: self.vector(b.v),
            n: self.vector(b.n),
        }
    }
    pub fn local_point(self, p: V3) -> V3 {
        let d = sub(p, self.o);
        [dot(d, self.u), dot(d, self.v), dot(d, self.n)]
    }
    pub fn rigid(o: V3, angles: V3) -> Self {
        let [(sx, cx), (sy, cy), (sz, cz)] = angles.map(|d| d.to_radians().sin_cos());
        let u = [cz * cy, sz * cy, -sy];
        let v = [cz * sy * sx - sz * cx, sz * sy * sx + cz * cx, cy * sx];
        Self {
            o,
            u,
            v,
            n: cross(u, v),
        }
    }
    pub fn face(name: &str) -> Option<Self> {
        let (u, v) = match name {
            "top" => (Self::ID.u, Self::ID.v),
            "bottom" => (Self::ID.u, [0., -1., 0.]),
            "front" => (Self::ID.u, [0., 0., -1.]),
            "back" => ([-1., 0., 0.], [0., 0., -1.]),
            "right" => ([0., -1., 0.], [0., 0., -1.]),
            "left" => (Self::ID.v, [0., 0., -1.]),
            _ => return None,
        };
        Some(Self {
            o: [0.; 3],
            u,
            v,
            n: cross(u, v),
        })
    }
}
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Camera {
    pub right: V3,
    pub down: V3,
    pub eye: V3,
    pub inverse_distance: f64,
}
impl Camera {
    // In normalized clip coordinates w is 1 on the target plane. Keeping
    // w >= 1/1024 bounds magnification even when geometry crosses the eye.
    pub const NEAR_W: f64 = crate::scene::SPATIAL_NEAR_W;

    #[cfg(test)]
    pub fn new(angles: [f32; 2]) -> Self {
        Self::with_perspective(angles, 0.)
    }

    pub fn with_perspective(angles: [f32; 2], inverse_distance: f64) -> Self {
        let [(sa, ca), (sp, cp)] = angles.map(|v| (v as f64).to_radians().sin_cos());
        Self {
            right: [ca, -sa, 0.],
            down: [sa * sp, ca * sp, -cp],
            eye: [sa * cp, ca * cp, sp],
            inverse_distance: inverse_distance.max(0.),
        }
    }
    pub fn is_perspective(self) -> bool {
        self.inverse_distance > 0.
    }

    pub fn xy(self, v: V3) -> [f64; 2] {
        [dot(self.right, v), dot(self.down, v)]
    }

    pub fn weight(self, depth: f64) -> f64 {
        1. - depth * self.inverse_distance
    }

    pub fn near_depth(self) -> f64 {
        Self::near_depth_at(self.inverse_distance)
    }

    pub(super) fn near_depth_at(inverse_distance: f64) -> f64 {
        (1. - Self::NEAR_W) / inverse_distance
    }

    pub fn canvas_vertex(self, point: V3, world: Affine) -> V3 {
        let depth = dot(self.eye, point);
        let [x, y] = self.xy(point);
        let [a, b, c, d, tx, ty] = world.as_coeffs();
        let w = self.weight(depth);
        [a * x + c * y + tx * w, b * x + d * y + ty * w, depth]
    }

    pub fn project(self, point: V3) -> Option<[f64; 2]> {
        let w = self.weight(dot(self.eye, point));
        (w >= Self::NEAR_W - 1e-12).then(|| self.xy(point).map(|x| x / w))
    }

    // The origin lies on the target plane. The parameter is camera depth
    // increasing toward the eye, for both orthographic and perspective rays.
    pub fn ray(self, point: Point) -> (V3, V3) {
        let origin = add(mul(self.right, point.x), mul(self.down, point.y));
        (origin, sub(self.eye, mul(origin, self.inverse_distance)))
    }

    pub fn toward_eye(self, point: V3) -> V3 {
        sub(self.eye, mul(point, self.inverse_distance))
    }

    pub fn segment(self, a: V3, b: V3) -> Option<([V3; 2], [f64; 2])> {
        let near = self.near_depth();
        let da = dot(self.eye, a);
        let db = dot(self.eye, b);
        let a_inside = da <= near;
        let b_inside = db <= near;
        match (a_inside, b_inside) {
            (true, true) => Some(([a, b], [0., 1.])),
            (false, false) => None,
            _ => {
                let t = (near - da) / (db - da);
                let cut = add(a, mul(sub(b, a), t));
                if a_inside {
                    Some(([a, cut], [0., t]))
                } else {
                    Some(([cut, b], [t, 1.]))
                }
            },
        }
    }

    pub fn bounds(self, corners: [V3; 8], world: Affine) -> Rect {
        let mut bounds: Option<Rect> = None;
        let mut include = |point| {
            if let Some([x, y]) = self.project(point) {
                let p = world * Point::new(x, y);
                bounds = Some(bounds.map_or(Rect::from_points(p, p), |r| r.union_pt(p)));
            }
        };
        for (i, corner) in corners.into_iter().enumerate() {
            include(corner);
            for bit in [1, 2, 4] {
                if i & bit == 0
                    && let Some((points, weights)) = self.segment(corner, corners[i | bit])
                {
                    for (point, weight) in points.into_iter().zip(weights) {
                        if weight > 0. && weight < 1. {
                            include(point);
                        }
                    }
                }
            }
        }
        bounds.unwrap_or(Rect::ZERO)
    }

    // Used for 2D actor bookkeeping and for orthographic artwork. The
    // perspective version is the tangent at the origin of the model plane.
    pub fn affine(self, p: Pose) -> Affine {
        let [x, y] = self.xy(p.o);
        let w = self.weight(dot(self.eye, p.o)).max(Self::NEAR_W);
        let [a, b] = self.xy(p.u);
        let [c, d] = self.xy(p.v);
        let du = self.inverse_distance * dot(self.eye, p.u) / w;
        let dv = self.inverse_distance * dot(self.eye, p.v) / w;
        Affine::new([
            (a + x * du) / w,
            (b + y * du) / w,
            (c + x * dv) / w,
            (d + y * dv) / w,
            x / w,
            y / w,
        ])
    }

    /// Invertible face-local staging transform for rendering and mounting
    /// plane/face artwork. In orthographic mode this is the exact 2D
    /// projection; in perspective mode, falls back to `Affine::IDENTITY`
    /// when the plane origin lies behind `NEAR_W` or the tangent affine is
    /// singular.
    pub fn surface_affine(self, p: Pose) -> Affine {
        if !self.is_perspective() {
            return self.affine(p);
        }
        if self.weight(dot(self.eye, p.o)) >= Self::NEAR_W {
            let affine = self.affine(p);
            if affine.is_finite() && affine.determinant().abs() > 1e-12 {
                return affine;
            }
        }
        Affine::IDENTITY
    }
}

pub(super) fn box_corners(pose: Pose, half: V3) -> [V3; 8] {
    std::array::from_fn(|i| {
        let corner =
            [0, 1, 2].map(|axis| half[axis].copysign(if i & (1 << axis) == 0 { -1. } else { 1. }));
        add(pose.o, pose.vector(corner))
    })
}
