//! Cached fallback meshes and planar section-cap geometry for spatial solids.
use super::*;
use crate::scene::{SpatialMaterial, SpatialMesh, SpatialShape};
use kurbo::Affine;

pub(super) fn unit_sphere_mesh() -> std::sync::Arc<SpatialMesh> {
    static SPHERE: std::sync::OnceLock<std::sync::Arc<SpatialMesh>> = std::sync::OnceLock::new();
    std::sync::Arc::clone(SPHERE.get_or_init(|| {
        const SLICES: usize = 48;
        const STACKS: usize = 24;
        let mut vertices = Vec::with_capacity((STACKS - 1) * SLICES + 2);
        let mut normals = Vec::with_capacity((STACKS - 1) * SLICES + 2);
        let north = 0;
        vertices.push([0., 0., 1.]);
        normals.push([0., 0., 1.]);
        for stack in 1..STACKS {
            let phi = std::f64::consts::PI * stack as f64 / STACKS as f64;
            let (sin_p, cos_p) = phi.sin_cos();
            for slice in 0..SLICES {
                let theta = std::f64::consts::TAU * slice as f64 / SLICES as f64;
                let (sin_t, cos_t) = theta.sin_cos();
                let p = [sin_p * cos_t, sin_p * sin_t, cos_p];
                vertices.push(p);
                normals.push(p.map(|v| v as f32));
            }
        }
        let south = vertices.len();
        vertices.push([0., 0., -1.]);
        normals.push([0., 0., -1.]);
        let mut triangles = Vec::with_capacity(SLICES * 2 * (STACKS - 1));
        for slice in 0..SLICES {
            let next = (slice + 1) % SLICES;
            triangles.push([north, 1 + slice, 1 + next]);
        }
        for stack in 0..STACKS - 2 {
            let top = 1 + stack * SLICES;
            let bottom = top + SLICES;
            for slice in 0..SLICES {
                let next = (slice + 1) % SLICES;
                triangles.push([top + slice, bottom + slice, bottom + next]);
                triangles.push([top + slice, bottom + next, top + next]);
            }
        }
        let last = 1 + (STACKS - 2) * SLICES;
        for slice in 0..SLICES {
            let next = (slice + 1) % SLICES;
            triangles.push([last + slice, south, last + next]);
        }
        std::sync::Arc::new(SpatialMesh {
            id: crate::scene::next_spatial_mesh_id(),
            vertices,
            triangles,
            bounds: [[-1.; 3], [1.; 3]],
            buffer_origin: [0.; 3],
            prefix: None,
            uv: None,
            normals: Some(normals),
            two_sided: false,
        })
    }))
}

pub(super) fn cached_cylinder_mesh(radius: f64, half_height: f64) -> std::sync::Arc<SpatialMesh> {
    use std::sync::{Arc, Mutex, OnceLock};
    type CylinderCache = Mutex<Vec<((u64, u64), Arc<SpatialMesh>)>>;
    static CACHE: OnceLock<CylinderCache> = OnceLock::new();
    let key = (radius.to_bits(), half_height.to_bits());
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, mesh)) = guard.iter().find(|(k, _)| *k == key) {
        return Arc::clone(mesh);
    }
    let mesh = Arc::new(cylinder_mesh(radius, half_height));
    if guard.len() >= 32 {
        guard.remove(0);
    }
    guard.push((key, Arc::clone(&mesh)));
    mesh
}

fn cylinder_mesh(radius: f64, half_height: f64) -> SpatialMesh {
    const SIDES: usize = 48;
    let mut vertices = Vec::with_capacity(SIDES * 4 + 2);
    let mut normals = Vec::with_capacity(SIDES * 4 + 2);
    for side in 0..SIDES {
        let theta = std::f64::consts::TAU * side as f64 / SIDES as f64;
        let (sin_t, cos_t) = theta.sin_cos();
        let x = radius * cos_t;
        let y = radius * sin_t;
        let n = [cos_t as f32, sin_t as f32, 0.];
        vertices.push([x, y, -half_height]);
        normals.push(n);
        vertices.push([x, y, half_height]);
        normals.push(n);
    }
    let cap_bottom_start = vertices.len();
    for side in 0..SIDES {
        let theta = std::f64::consts::TAU * side as f64 / SIDES as f64;
        let (sin_t, cos_t) = theta.sin_cos();
        vertices.push([radius * cos_t, radius * sin_t, -half_height]);
        normals.push([0., 0., -1.]);
    }
    let cap_top_start = vertices.len();
    for side in 0..SIDES {
        let theta = std::f64::consts::TAU * side as f64 / SIDES as f64;
        let (sin_t, cos_t) = theta.sin_cos();
        vertices.push([radius * cos_t, radius * sin_t, half_height]);
        normals.push([0., 0., 1.]);
    }
    let bottom_center = vertices.len();
    vertices.push([0., 0., -half_height]);
    normals.push([0., 0., -1.]);
    let top_center = vertices.len();
    vertices.push([0., 0., half_height]);
    normals.push([0., 0., 1.]);

    let mut triangles = Vec::with_capacity(SIDES * 4);
    for side in 0..SIDES {
        let next = (side + 1) % SIDES;
        let b0 = side * 2;
        let t0 = b0 + 1;
        let b1 = next * 2;
        let t1 = b1 + 1;
        triangles.push([b0, b1, t1]);
        triangles.push([b0, t1, t0]);
        triangles.push([
            bottom_center,
            cap_bottom_start + next,
            cap_bottom_start + side,
        ]);
        triangles.push([top_center, cap_top_start + side, cap_top_start + next]);
    }
    SpatialMesh {
        id: crate::scene::next_spatial_mesh_id(),
        vertices,
        triangles,
        bounds: [
            [-radius, -radius, -half_height],
            [radius, radius, half_height],
        ],
        buffer_origin: [0.; 3],
        prefix: None,
        uv: None,
        normals: Some(normals),
        two_sided: false,
    }
}

/// Internal tag distinguishing generated section caps from face-mounted slots.
const SECTION_CAP_FACE: &str = "__section_cap";
/// Eye-space depth step separating coplanar section caps from distinct solids
/// so later-authored solids win GPU depth ties without perspective Z-fighting.
const SECTION_CAP_DEPTH_BIAS: f64 = 2e-3;

#[allow(clippy::too_many_arguments)]
pub(super) fn push_section_cap(
    patches: &mut Vec<Patch>,
    owner: EntityId,
    cap: SpatialMesh,
    pose: Pose,
    camera: Camera,
    world: Affine,
    color: [f32; 4],
    light: Option<V3>,
    material: SpatialMaterial,
    sections: Option<&[SectionPlane]>,
) {
    let cap_index = patches.iter().filter(|p| p.face == SECTION_CAP_FACE).count();
    let (mut patch, _) = mesh(
        owner,
        std::sync::Arc::new(cap),
        pose,
        camera,
        world,
        color,
        light,
        material,
        1.,
        None,
        sections,
    );
    patch.face = SECTION_CAP_FACE;
    let bias = (cap_index + 1) as f64 * SECTION_CAP_DEPTH_BIAS;
    if let SpatialShape::Mesh(mesh) = &mut patch.ink.shape {
        let rows = &mut mesh.rows;
        rows[2][3] += bias;
    }
    for corner in &mut patch.ink.corners {
        corner[2] += bias;
    }
    patches.push(patch);
}

fn plane_basis(outward: V3) -> (V3, V3) {
    let reference = if outward[0].abs() < 0.8 {
        [1., 0., 0.]
    } else {
        [0., 1., 0.]
    };
    let axis_u = unit(cross(reference, outward));
    let axis_v = cross(outward, axis_u);
    (axis_u, axis_v)
}

fn skip_section_plane(lower: f64, upper: f64, normal: V3, camera_eye: V3) -> bool {
    lower >= -1e-7 || (upper <= 1e-7 && dot(normal, camera_eye) > 0.)
}

fn push_cap_polygon(
    polygon: &[[f64; 3]],
    outward: [f64; 3],
    vertices: &mut Vec<[f64; 3]>,
    triangles: &mut Vec<[usize; 3]>,
) {
    if polygon.len() < 3 {
        return;
    }
    for i in 1..polygon.len() - 1 {
        let mut triangle = [polygon[0], polygon[i], polygon[i + 1]];
        if dot(cross(sub(triangle[1], triangle[0]), sub(triangle[2], triangle[0])), outward) < 0. {
            triangle.swap(1, 2);
        }
        let start = vertices.len();
        vertices.extend(triangle);
        triangles.push([start, start + 1, start + 2]);
    }
}

fn finalize_cap_mesh(vertices: Vec<[f64; 3]>, triangles: Vec<[usize; 3]>) -> Option<SpatialMesh> {
    if triangles.is_empty() {
        return None;
    }
    let ranges: [[f64; 2]; 3] = std::array::from_fn(|axis| {
        let mut range = [f64::INFINITY, f64::NEG_INFINITY];
        for point in &vertices {
            range[0] = range[0].min(point[axis]);
            range[1] = range[1].max(point[axis]);
        }
        range
    });
    let bounds = [
        std::array::from_fn(|axis| ranges[axis][0]),
        std::array::from_fn(|axis| ranges[axis][1]),
    ];
    let buffer_origin = std::array::from_fn(|axis| (bounds[0][axis] + bounds[1][axis]) * 0.5);
    Some(SpatialMesh {
        id: crate::scene::next_spatial_mesh_id(),
        vertices,
        triangles,
        bounds,
        buffer_origin,
        prefix: None,
        uv: None,
        normals: None,
        two_sided: false,
    })
}

pub(super) fn box_cap_mesh(
    dims: [f64; 3],
    planes: &[[f64; 4]],
    camera_eye: [f64; 3],
) -> Option<SpatialMesh> {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for plane in planes {
        let normal = [plane[0], plane[1], plane[2]];
        let half = dims.map(|length| length * 0.5);
        let span = dot(normal, half.map(f64::abs));
        if skip_section_plane(plane[3] - span, plane[3] + span, normal, camera_eye) {
            continue;
        }
        let mut polygon = box_plane_polygon(dims, *plane);
        clip_cap_polygon(&mut polygon, planes);
        let outward = [-normal[0], -normal[1], -normal[2]];
        push_cap_polygon(&polygon, outward, &mut vertices, &mut triangles);
    }
    finalize_cap_mesh(vertices, triangles)
}

const CAP_SEGMENTS: usize = 48;

pub(super) fn sphere_cap_mesh(
    radius: f64,
    planes: &[[f64; 4]],
    camera_eye: [f64; 3],
) -> Option<SpatialMesh> {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for plane in planes {
        let n = [plane[0], plane[1], plane[2]];
        let n_len = dot(n, n).sqrt();
        if n_len <= 1e-12 {
            continue;
        }
        let nu = mul(n, 1. / n_len);
        let du = plane[3] / n_len;
        if skip_section_plane(du - radius, du + radius, nu, camera_eye) {
            continue;
        }
        let r2 = radius * radius - du * du;
        if r2 <= 1e-12 {
            continue;
        }
        let cap_r = r2.sqrt();
        let center = mul(nu, -du);
        let outward = [-nu[0], -nu[1], -nu[2]];
        let (axis_u, axis_v) = plane_basis(outward);
        let mut polygon: Vec<[f64; 3]> = (0..CAP_SEGMENTS)
            .map(|i| {
                let theta = std::f64::consts::TAU * i as f64 / CAP_SEGMENTS as f64;
                let (sin_t, cos_t) = theta.sin_cos();
                add(center, add(mul(axis_u, cap_r * cos_t), mul(axis_v, cap_r * sin_t)))
            })
            .collect();
        clip_cap_polygon(&mut polygon, planes);
        push_cap_polygon(&polygon, outward, &mut vertices, &mut triangles);
    }
    finalize_cap_mesh(vertices, triangles)
}

pub(super) fn cylinder_cap_mesh(
    radius: f64,
    half_height: f64,
    planes: &[[f64; 4]],
    camera_eye: [f64; 3],
) -> Option<SpatialMesh> {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for plane in planes {
        let n = [plane[0], plane[1], plane[2]];
        let n_len = dot(n, n).sqrt();
        if n_len <= 1e-12 {
            continue;
        }
        let nu = mul(n, 1. / n_len);
        let du = plane[3] / n_len;
        let radial_xy = nu[0].hypot(nu[1]);
        let span = radial_xy * radius + nu[2].abs() * half_height;
        if skip_section_plane(du - span, du + span, nu, camera_eye) {
            continue;
        }
        let outward = [-nu[0], -nu[1], -nu[2]];
        let mut polygon = if nu[2].abs() <= 1e-6 {
            if radial_xy <= 1e-12 {
                continue;
            }
            let u_xy = [nu[0] / radial_xy, nu[1] / radial_xy];
            let t_xy = [-u_xy[1], u_xy[0]];
            let endpoint_pair = |z: f64| -> Option<([f64; 3], [f64; 3])> {
                let dist = (du + nu[2] * z) / radial_xy;
                let chord_sq = radius * radius - dist * dist;
                if chord_sq <= 1e-12 {
                    return None;
                }
                let half = chord_sq.sqrt();
                let base = [-dist * u_xy[0], -dist * u_xy[1]];
                let a = [base[0] - half * t_xy[0], base[1] - half * t_xy[1], z];
                let b = [base[0] + half * t_xy[0], base[1] + half * t_xy[1], z];
                Some((a, b))
            };
            match (endpoint_pair(-half_height), endpoint_pair(half_height)) {
                (Some((b0, b1)), Some((t0, t1))) => vec![b0, b1, t1, t0],
                _ => continue,
            }
        } else {
            let mut poly: Vec<[f64; 3]> = (0..CAP_SEGMENTS)
                .map(|i| {
                    let theta = std::f64::consts::TAU * i as f64 / CAP_SEGMENTS as f64;
                    let (sin_t, cos_t) = theta.sin_cos();
                    let x = radius * cos_t;
                    let y = radius * sin_t;
                    let z = -(nu[0] * x + nu[1] * y + du) / nu[2];
                    [x, y, z]
                })
                .collect();
            clip_cap_polygon(&mut poly, &[[0., 0., 1., half_height], [0., 0., -1., half_height]]);
            poly
        };
        clip_cap_polygon(&mut polygon, planes);
        push_cap_polygon(&polygon, outward, &mut vertices, &mut triangles);
    }
    finalize_cap_mesh(vertices, triangles)
}

fn box_plane_polygon(dims: [f64; 3], plane: [f64; 4]) -> Vec<[f64; 3]> {
    const EDGES: [[usize; 2]; 12] = [
        [0, 1],
        [0, 2],
        [0, 4],
        [1, 3],
        [1, 5],
        [2, 3],
        [2, 6],
        [3, 7],
        [4, 5],
        [4, 6],
        [5, 7],
        [6, 7],
    ];
    let half = dims.map(|length| length * 0.5);
    let corners = std::array::from_fn::<_, 8, _>(|i| {
        [0, 1, 2].map(|axis| {
            if i & (1 << axis) == 0 {
                -half[axis]
            } else {
                half[axis]
            }
        })
    });
    let normal = [plane[0], plane[1], plane[2]];
    let distance = |point: [f64; 3]| dot(normal, point) + plane[3];
    let mut polygon = Vec::with_capacity(6);
    let mut push_unique = |point: [f64; 3]| {
        if !polygon
            .iter()
            .any(|prior: &[f64; 3]| (0..3).all(|axis| (prior[axis] - point[axis]).abs() <= 1e-8))
        {
            polygon.push(point);
        }
    };
    for [a, b] in EDGES {
        let (pa, pb) = (corners[a], corners[b]);
        let (da, db) = (distance(pa), distance(pb));
        if da.abs() <= 1e-9 {
            push_unique(pa);
        }
        if db.abs() <= 1e-9 {
            push_unique(pb);
        }
        if (da < 0.) != (db < 0.) {
            let t = da / (da - db);
            push_unique(std::array::from_fn(|axis| pa[axis] + (pb[axis] - pa[axis]) * t));
        }
    }
    if polygon.len() < 3 {
        return polygon;
    }
    let center = polygon.iter().fold([0.; 3], |sum, point| add(sum, *point));
    let center = mul(center, 1. / polygon.len() as f64);
    let outward = [-normal[0], -normal[1], -normal[2]];
    let (axis_u, axis_v) = plane_basis(outward);
    polygon.sort_by(|a, b| {
        let da = sub(*a, center);
        let db = sub(*b, center);
        dot(da, axis_v)
            .atan2(dot(da, axis_u))
            .total_cmp(&dot(db, axis_v).atan2(dot(db, axis_u)))
    });
    polygon
}

fn clip_cap_polygon(polygon: &mut Vec<[f64; 3]>, planes: &[[f64; 4]]) {
    const EPSILON: f64 = 1e-5;
    for plane in planes {
        let normal = [plane[0], plane[1], plane[2]];
        let distance = |point: [f64; 3]| dot(normal, point) + plane[3] + EPSILON;
        let Some(mut previous) = polygon.last().copied() else {
            return;
        };
        let mut previous_distance = distance(previous);
        let mut clipped = Vec::with_capacity(polygon.len() + 1);
        for &next in polygon.iter() {
            let next_distance = distance(next);
            if (previous_distance >= 0.) != (next_distance >= 0.) {
                let t = (previous_distance / (previous_distance - next_distance)).clamp(0., 1.);
                clipped.push(std::array::from_fn(|axis| {
                    previous[axis] + (next[axis] - previous[axis]) * t
                }));
            }
            if next_distance >= 0. {
                clipped.push(next);
            }
            previous = next;
            previous_distance = next_distance;
        }
        *polygon = clipped;
    }
}
