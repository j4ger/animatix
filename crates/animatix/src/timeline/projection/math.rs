//! Orthographic camera basis and rigid model transforms.
use kurbo::Affine;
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
}
impl Camera {
    pub fn new(angles: [f32; 2]) -> Self {
        let [(sa, ca), (sp, cp)] = angles.map(|v| (v as f64).to_radians().sin_cos());
        Self {
            right: [ca, -sa, 0.],
            down: [sa * sp, ca * sp, -cp],
            eye: [sa * cp, ca * cp, sp],
        }
    }
    pub fn xy(self, v: V3) -> [f64; 2] {
        [dot(self.right, v), dot(self.down, v)]
    }
    pub fn affine(self, p: Pose) -> Affine {
        let [x, y] = self.xy(p.o);
        let [a, b] = self.xy(p.u);
        let [c, d] = self.xy(p.v);
        Affine::new([a, b, c, d, x, y])
    }
}
