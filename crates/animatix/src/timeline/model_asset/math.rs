use super::{Matrix, ModelNodePose};

pub(super) fn compose(parent: Matrix, local: Matrix) -> Matrix {
    local.map(|column| std::array::from_fn(|i| (0..4).map(|j| parent[j][i] * column[j]).sum()))
}

pub(super) fn point(matrix: Matrix, vertex: [f32; 3]) -> [f64; 3] {
    std::array::from_fn(|i| {
        matrix[3][i] + (0..3).map(|j| matrix[j][i] * f64::from(vertex[j])).sum::<f64>()
    })
}

pub(super) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(super) fn unit(value: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    let length = dot(value, value).sqrt();
    if length.is_finite() && length > 1.0e-12 {
        value.map(|component| component / length)
    } else {
        fallback
    }
}

fn orthogonal_unit(value: [f64; 3]) -> [f64; 3] {
    let axis = if value[0].abs() <= value[1].abs() && value[0].abs() <= value[2].abs() {
        [1., 0., 0.]
    } else if value[1].abs() <= value[2].abs() {
        [0., 1., 0.]
    } else {
        [0., 0., 1.]
    };
    unit(std::array::from_fn(|i| axis[i] - value[i] * dot(value, axis)), [0., 1., 0.])
}

/// Split a converted node matrix into a rigid world pose and a residual
/// affine transform that remains in the local vertex coordinates. This keeps
/// static geometry exact even when parent transforms introduce shear.
pub(super) fn node_pose(matrix: Matrix) -> ModelNodePose {
    let column = |index: usize| -> [f64; 3] { std::array::from_fn(|row| matrix[index][row]) };
    let x = column(0);
    let y = column(1);
    let u = unit(x, [1., 0., 0.]);
    let projected_y = std::array::from_fn(|i| y[i] - u[i] * dot(u, y));
    let v = unit(projected_y, orthogonal_unit(u));
    let n = unit(cross(u, v), [0., 0., 1.]);
    ModelNodePose {
        origin: [matrix[3][0], matrix[3][1], matrix[3][2]],
        u,
        v,
        n,
    }
}
