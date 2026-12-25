//! Lower a model to depth-tested quads. Keep the reference raster
//! for picking, displaced planes and unbounded exports.
use super::super::{ModelSample, ProjectedGeometry};
use super::*;
use crate::scene::{
    FaceArtwork, SpatialLayer, SpatialMaterial, SpatialMesh, SpatialPatch, SpatialShape,
    SpatialTexture,
};

pub(super) const MAX_PATCHES: usize = 65536;
const MAX_SPATIAL_LAYER_EXTENT: u32 = 4096;

pub(super) struct Patch {
    owner: EntityId,
    face: &'static str,
    transform: Affine,
    pub(super) ink: SpatialPatch,
}

fn quad(transform: Affine, rect: Rect, depths: [f64; 4]) -> [[f64; 3]; 4] {
    let points = [
        (rect.x0, rect.y0),
        (rect.x1, rect.y0),
        (rect.x0, rect.y1),
        (rect.x1, rect.y1),
    ];
    std::array::from_fn(|i| {
        let p = transform * Point::from(points[i]);
        [p.x, p.y, depths[i]]
    })
}

pub(super) fn collect(
    patches: &mut Vec<Patch>,
    owner: EntityId,
    sample: ModelSample,
    g: &ProjectedGeometry,
    pose: Pose,
    camera: Camera,
    world: Affine,
    light: V3,
    color: [f32; 4],
    sections: Option<&[SectionPlane]>,
    has_face_children: bool,
) {
    let clip_planes = sections::gpu_clip_planes(sections, pose, 1.).unwrap_or_default();
    if g.kind == Kind::Sphere {
        let sectioned = sections.is_some_and(|planes| !planes.is_empty());
        if camera.is_perspective() || sectioned || sample.material.emissive > 0.0 {
            let (mut patch, _) = mesh(
                owner,
                unit_sphere_mesh(),
                pose,
                camera,
                world,
                color,
                (!g.flat).then_some(light),
                sample.material,
                f64::from(sample.radius),
                None,
                sections,
            );
            patch.face = "";
            patches.push(patch);
            if sectioned
                && let Some(cap) = sphere_cap_mesh(
                    f64::from(sample.radius),
                    &clip_planes,
                    [pose.u, pose.v, pose.n].map(|axis| dot(axis, camera.eye)),
                )
            {
                push_section_cap(
                    patches,
                    owner,
                    cap,
                    pose,
                    camera,
                    world,
                    color,
                    (!g.flat).then_some(light),
                    sample.material,
                    sections,
                );
            }
            return;
        }
        let [x, y] = camera.xy(pose.o);
        let radius = f64::from(sample.radius);
        let rect = Rect::new(x - radius, y - radius, x + radius, y + radius);
        let mut patch = Patch {
            owner,
            face: "",
            transform: world,
            ink: SpatialPatch {
                corners: quad(world, rect, [dot(camera.eye, pose.o); 4]),
                color,
                shape: SpatialShape::Sphere {
                    radius: sample.radius,
                    light: (!g.flat).then(|| {
                        [camera.right, camera.down, camera.eye].map(|axis| dot(axis, light) as f32)
                    }),
                    material: sample.material,
                    world_center: pose.o,
                    camera_right: camera.right.map(|v| v as f32),
                    camera_down: camera.down.map(|v| v as f32),
                },
                section_planes: Vec::new(),
                clip_positions: [[0.; 3]; 4],
                artwork: None,
                translucent: (color[3] < 1.).then_some(true),
                face_shadow: None,
            },
        };
        patch.ink.section_planes = clip_planes;
        patches.push(patch);
        return;
    }
    if g.kind == Kind::Cylinder {
        let radius = f64::from(sample.radius);
        let half_height = f64::from(sample.height) * 0.5;
        let (mut patch, _) = mesh(
            owner,
            cached_cylinder_mesh(radius, half_height),
            pose,
            camera,
            world,
            color,
            (!g.flat).then_some(light),
            sample.material,
            1.,
            None,
            sections,
        );
        patch.face = "";
        patches.push(patch);
        if sections.is_some_and(|planes| !planes.is_empty())
            && let Some(cap) = cylinder_cap_mesh(
                radius,
                half_height,
                &clip_planes,
                [pose.u, pose.v, pose.n].map(|axis| dot(axis, camera.eye)),
            )
        {
            push_section_cap(
                patches,
                owner,
                cap,
                pose,
                camera,
                world,
                color,
                (!g.flat).then_some(light),
                sample.material,
                sections,
            );
        }
        return;
    }
    collect_box_patches(
        patches,
        owner,
        sample,
        g,
        pose,
        camera,
        world,
        light,
        color,
        sections,
        &clip_planes,
        has_face_children,
    );
}

#[allow(clippy::too_many_arguments)]
fn collect_box_patches(
    patches: &mut Vec<Patch>,
    owner: EntityId,
    sample: ModelSample,
    g: &ProjectedGeometry,
    pose: Pose,
    camera: Camera,
    world: Affine,
    light: V3,
    color: [f32; 4],
    sections: Option<&[SectionPlane]>,
    clip_planes: &[[f64; 4]],
    has_face_children: bool,
) {
    let dims = sample.dimensions.map(f64::from);
    let wants_mesh =
        sample.bevel > 0.0 || sample.material.pattern != crate::scene::SpatialPattern::None;
    if wants_mesh && !has_face_children {
        let box_mesh = if sample.bevel > 0.0 {
            super::super::procedural::cached_beveled_box_mesh(dims, f64::from(sample.bevel))
        } else {
            super::super::procedural::cached_box_mesh(sample.dimensions)
        };
        let (mut patch, _) = mesh(
            owner,
            box_mesh,
            pose,
            camera,
            world,
            color,
            (!g.flat).then_some(light),
            sample.material,
            1.,
            None,
            sections,
        );
        patch.face = "";
        patches.push(patch);
        if let Some(sections) = sections.filter(|planes| !planes.is_empty())
            && let Some(cap) = box_cap_mesh(
                dims,
                clip_planes,
                [pose.u, pose.v, pose.n].map(|axis| dot(axis, camera.eye)),
            )
        {
            push_section_cap(
                patches,
                owner,
                cap,
                pose,
                camera,
                world,
                color,
                (!g.flat).then_some(light),
                sample.material,
                Some(sections),
            );
        }
        return;
    }
    for face in animatix_core::spatial::FACES {
        let mut local = Pose::face(face).expect("catalog box face");
        local.o = std::array::from_fn(|i| local.n[i] * dims[i] * 0.5);
        let face_pose = pose.compose(local);
        if !camera.is_perspective() && color[3] == 1. && dot(camera.eye, face_pose.n) <= 0. {
            continue;
        }
        let transform = world * camera.surface_affine(face_pose);
        let [w, h] = super::super::face_size(face, dims);
        let rect = Rect::from_center_size(Point::ORIGIN, (w, h));
        let base_rgb = [color[0], color[1], color[2]];
        let profile = sample.lighting.profile();
        let (color, shadow_rgb) = if g.flat {
            (color, None)
        } else if sample.material.is_legacy_diffuse()
            && sample.lighting == crate::scene::SpatialLightingPreset::Default
        {
            let shade = diffuse(dot(face_pose.n, light));
            let shadow_shade = diffuse(0.0);
            let lit = [
                (base_rgb[0] * shade * 255.).floor() / 255.,
                (base_rgb[1] * shade * 255.).floor() / 255.,
                (base_rgb[2] * shade * 255.).floor() / 255.,
                color[3],
            ];
            let shadowed = [
                (base_rgb[0] * shadow_shade * 255.).floor() / 255.,
                (base_rgb[1] * shadow_shade * 255.).floor() / 255.,
                (base_rgb[2] * shadow_shade * 255.).floor() / 255.,
            ];
            (lit, Some(shadowed))
        } else {
            let rgb = sample.material.shade_rgb_with_profile(
                base_rgb,
                face_pose.n.map(|v| v as f32),
                light.map(|v| v as f32),
                camera.eye.map(|v| v as f32),
                false,
                1.0,
                profile,
            );
            let shadowed = if sample.lighting == crate::scene::SpatialLightingPreset::None {
                // Darkroom mode has no directional shadows; carry raw sRGB albedo in the shadow
                // slot so local PointLight/SpotLight diffuse shading sees true surface color.
                base_rgb
            } else {
                sample.material.shade_rgb_with_profile(
                    base_rgb,
                    face_pose.n.map(|v| v as f32),
                    light.map(|v| v as f32),
                    camera.eye.map(|v| v as f32),
                    false,
                    0.0,
                    profile,
                )
            };
            ([rgb[0], rgb[1], rgb[2], color[3]], Some(shadowed))
        };
        let quad_offsets = [
            (-w * 0.5, -h * 0.5),
            (w * 0.5, -h * 0.5),
            (-w * 0.5, h * 0.5),
            (w * 0.5, h * 0.5),
        ];
        let clip_positions =
            quad_offsets.map(|(x, y)| add(local.o, add(mul(local.u, x), mul(local.v, y))));
        let world_corners = quad_offsets
            .map(|(x, y)| add(face_pose.o, add(mul(face_pose.u, x), mul(face_pose.v, y))));
        let mut patch = Patch {
            owner,
            face,
            transform,
            ink: SpatialPatch {
                corners: model_quad(camera, world, face_pose, rect),
                color,
                shape: SpatialShape::Face,
                section_planes: Vec::new(),
                clip_positions: [[0.; 3]; 4],
                artwork: None,
                translucent: (color[3] < 1.).then_some(false),
                face_shadow: Some(crate::scene::SpatialFaceShadow {
                    world_corners,
                    world_normal: face_pose.n.map(|v| v as f32),
                    shadow_rgb,
                }),
            },
        };
        patch.ink.section_planes = clip_planes.to_vec();
        patch.ink.clip_positions = clip_positions;
        patches.push(patch);
    }
    if let Some(sections) = sections.filter(|planes| !planes.is_empty())
        && let Some(cap) = box_cap_mesh(
            dims,
            clip_planes,
            [pose.u, pose.v, pose.n].map(|axis| dot(axis, camera.eye)),
        )
    {
        push_section_cap(
            patches,
            owner,
            cap,
            pose,
            camera,
            world,
            color,
            (!g.flat).then_some(light),
            sample.material,
            Some(sections),
        );
    }
}

pub(super) fn model_quad(camera: Camera, world: Affine, pose: Pose, rect: Rect) -> [V3; 4] {
    let [u, v] = [pose.u, pose.v];
    [
        (rect.x0, rect.y0),
        (rect.x1, rect.y0),
        (rect.x0, rect.y1),
        (rect.x1, rect.y1),
    ]
    .map(|(x, y)| camera.canvas_vertex(add(pose.o, add(mul(u, x), mul(v, y))), world))
}

fn unit_sphere_mesh() -> std::sync::Arc<SpatialMesh> {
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
        // Side bottom & top vertices (smooth radial normals).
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
fn push_section_cap(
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
    if cap_index > 0 {
        let bias = cap_index as f64 * SECTION_CAP_DEPTH_BIAS;
        if let SpatialShape::Mesh { rows, .. } = &mut patch.ink.shape {
            rows[2][3] += bias;
        }
        for corner in &mut patch.ink.corners {
            corner[2] += bias;
        }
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
    // A plane tangent to the retained side leaves the full solid. When
    // only a camera-facing outer face remains, keep its authored normal;
    // the reference ray path selects the section normal only from behind.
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

fn box_cap_mesh(dims: [f64; 3], planes: &[[f64; 4]], camera_eye: [f64; 3]) -> Option<SpatialMesh> {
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

fn sphere_cap_mesh(radius: f64, planes: &[[f64; 4]], camera_eye: [f64; 3]) -> Option<SpatialMesh> {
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

fn cylinder_cap_mesh(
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

// Largest singular value of the 2D canvas transform. Keeping camera
// foreshortening outside this density makes a face texture reusable on orbit.
pub(super) fn magnification(world: Affine) -> f64 {
    let [a, b, c, d, _, _] = world.as_coeffs();
    ((a + d).hypot(b - c) + (a - d).hypot(b + c)) * 0.5
}

#[allow(clippy::too_many_arguments)]
pub(super) fn mount(
    patches: &mut Vec<Patch>,
    owner: Option<EntityId>,
    face: &str,
    transform: Affine,
    clip: Option<Rect>,
    scene: &Scene,
    opacity: f32,
    scale: f64,
    pose: Pose,
    camera: Camera,
    world: Affine,
    id: EntityId,
    sections: Option<&[SectionPlane]>,
    own_section: bool,
) -> bool {
    let inverse = transform.inverse();
    if !inverse.is_finite() {
        return false;
    }
    let scene = scene.face_local_ink(inverse).unwrap_or_else(|| {
        let mut local = Scene::new();
        local.append(scene, Some(inverse));
        local
    });
    let Some(bounds) = clip.or_else(|| coverage::known_ink_bounds(&scene).map(|r| r.expand()))
    else {
        return false;
    };
    if !bounds.is_finite() || bounds.is_zero_area() {
        return false;
    }
    // Bound resident texture size to the WebGL2 downlevel 2048px limit by
    // proportionally clamping oversampled dimensions instead of falling back
    // to the CPU reference rasterizer.
    const MAX_FACE_ARTWORK_EXTENT: f64 = 2048.;
    let raw = [bounds.width() * scale * 2., bounds.height() * scale * 2.];
    let max_raw = raw[0].max(raw[1]);
    let clamp_scale = if max_raw > MAX_FACE_ARTWORK_EXTENT {
        MAX_FACE_ARTWORK_EXTENT / max_raw
    } else {
        1.
    };
    let size = raw.map(|v| {
        let px = (v * clamp_scale).ceil().clamp(1., MAX_FACE_ARTWORK_EXTENT) as u32;
        (px.div_ceil(64) * 64).min(MAX_FACE_ARTWORK_EXTENT as u32)
    });
    if clip.is_some() {
        let Some(patch) = patches.iter_mut().rev().find(|p| {
            Some(p.owner) == owner
                && p.face == face
                && p.transform == transform
                && p.ink.artwork.is_none()
        }) else {
            return false;
        };
        let scene = if let Some(planes) = sections.filter(|planes| {
            !planes.is_empty() && (own_section || patch.ink.section_planes.is_empty())
        }) {
            artwork::clip_to_sections(scene, pose, bounds, planes)
        } else {
            scene
        };
        patch.ink.artwork = Some(FaceArtwork {
            scene,
            bounds,
            size,
        });
    } else {
        let mut patch = primitive(
            id,
            model_quad(camera, world, pose, bounds),
            [1., 1., 1., opacity],
            SpatialShape::Plane {
                include_equal: false,
                uv_map: None,
            },
        );
        patch.ink.translucent = Some(true);
        if let Some(planes) = sections.filter(|planes| !planes.is_empty()) {
            let Some(clip_planes) = sections::gpu_clip_planes(Some(planes), pose, 1.) else {
                return false;
            };
            patch.ink.section_planes = clip_planes;
            patch.ink.clip_positions = [
                [bounds.x0, bounds.y0, 0.],
                [bounds.x1, bounds.y0, 0.],
                [bounds.x0, bounds.y1, 0.],
                [bounds.x1, bounds.y1, 0.],
            ];
        }
        patch.ink.artwork = Some(FaceArtwork {
            scene,
            bounds,
            size,
        });
        patches.push(patch);
    }
    true
}

pub(super) fn layer(
    items: &Contents,
    bounds: Rect,
    scale: f64,
    quality: f64,
    camera: Camera,
) -> Option<SpatialLayer> {
    let patches = items.patches.as_ref()?;
    if patches.is_empty() || patches.len() > MAX_PATCHES {
        return None;
    }
    let physical = Affine::scale(scale).transform_rect_bbox(bounds).expand();
    let raw = [physical.width(), physical.height()];
    if !raw.iter().all(|v| v.is_finite() && *v > 0.) {
        return None;
    }
    let max_raw = raw[0].max(raw[1]);
    let clamp_scale = if max_raw > f64::from(MAX_SPATIAL_LAYER_EXTENT) {
        f64::from(MAX_SPATIAL_LAYER_EXTENT) / max_raw
    } else {
        1.
    };
    let size = raw
        .map(|v| (v * clamp_scale).round().clamp(1., f64::from(MAX_SPATIAL_LAYER_EXTENT)) as u32);
    if size.contains(&0) {
        return None;
    }
    if patches.iter().any(|p| !p.ink.corners.iter().flatten().all(|x| x.is_finite())) {
        return None;
    }
    if patches.iter().any(|patch| {
        patch.ink.section_planes.len() > sections::MAX_GPU_SECTION_PLANES
            || patch
                .ink
                .section_planes
                .iter()
                .flatten()
                .any(|value| !value.is_finite() || !(*value as f32).is_finite())
            || patch.ink.clip_positions.iter().flatten().any(|value| !value.is_finite())
    }) {
        return None;
    }
    let layer_bounds = Affine::scale(1. / scale).transform_rect_bbox(physical);
    Some(SpatialLayer {
        bounds: layer_bounds,
        size,
        quality,
        inverse_distance: camera.inverse_distance,
        patches: super::plane_order::ordered(patches.iter().map(|p| &p.ink), camera, layer_bounds)?,
        shadows: items.shadows,
        lighting: items.lighting,
        point_lights: items.point_lights,
        fog: items.fog,
    })
}

/// Split an ordered GPU `SpatialLayer` into an opaque solids pass and a
/// foreground pass (mounted face artwork, free-standing `Plane`s, and
/// translucent patches) so hidden-stroke vector dashes can be painted between
/// them while preserving exact GPU depth occlusion for foreground artwork.
pub(super) fn split_for_hidden_strokes(
    layer: SpatialLayer,
) -> (Option<SpatialLayer>, Option<SpatialLayer>) {
    let mut solids_patches = Vec::with_capacity(layer.patches.len());
    let mut occluder_patches = Vec::with_capacity(layer.patches.len());
    let mut foreground_patches = Vec::new();

    for mut patch in layer.patches {
        let is_foreground =
            matches!(patch.shape, SpatialShape::Plane { .. }) || patch.translucent.is_some();
        if is_foreground {
            foreground_patches.push(patch);
            continue;
        }
        if let Some(art) = patch.artwork.take() {
            foreground_patches.push(SpatialPatch {
                corners: patch.corners,
                color: [0.; 4],
                shape: SpatialShape::Plane {
                    include_equal: true,
                    uv_map: None,
                },
                section_planes: patch.section_planes.clone(),
                clip_positions: patch.clip_positions,
                artwork: Some(art),
                translucent: None,
                face_shadow: None,
            });
        }
        occluder_patches.push(depth_only_occluder(&patch));
        solids_patches.push(patch);
    }

    let solids = (!solids_patches.is_empty()).then(|| SpatialLayer {
        bounds: layer.bounds,
        size: layer.size,
        quality: layer.quality,
        inverse_distance: layer.inverse_distance,
        patches: solids_patches,
        shadows: layer.shadows,
        lighting: layer.lighting,
        point_lights: layer.point_lights,
        fog: layer.fog,
    });
    let foreground = (!foreground_patches.is_empty()).then(|| {
        occluder_patches.extend(foreground_patches);
        SpatialLayer {
            bounds: layer.bounds,
            size: layer.size,
            quality: layer.quality,
            inverse_distance: layer.inverse_distance,
            patches: occluder_patches,
            shadows: None,
            lighting: layer.lighting,
            point_lights: layer.point_lights,
            fog: layer.fog,
        }
    });
    (solids, foreground)
}

fn depth_only_occluder(patch: &SpatialPatch) -> SpatialPatch {
    let shape = match &patch.shape {
        SpatialShape::Sphere {
            radius,
            material,
            world_center,
            camera_right,
            camera_down,
            ..
        } => SpatialShape::Sphere {
            radius: *radius,
            light: None,
            material: *material,
            world_center: *world_center,
            camera_right: *camera_right,
            camera_down: *camera_down,
        },
        SpatialShape::Mesh {
            rows,
            world_rows,
            view_dir,
            material,
            data,
            ..
        } => SpatialShape::Mesh {
            rows: *rows,
            world_rows: *world_rows,
            light: None,
            view_dir: *view_dir,
            material: *material,
            texture: None,
            wireframe: None,
            data: std::sync::Arc::clone(data),
        },
        other => other.clone(),
    };
    SpatialPatch {
        corners: patch.corners,
        color: [0.; 4],
        shape,
        section_planes: patch.section_planes.clone(),
        clip_positions: patch.clip_positions,
        artwork: None,
        translucent: None,
        face_shadow: None,
    }
}

pub(super) fn primitive(
    owner: EntityId,
    corners: [[f64; 3]; 4],
    color: [f32; 4],
    shape: SpatialShape,
) -> Patch {
    Patch {
        owner,
        face: "",
        transform: Affine::IDENTITY,
        ink: SpatialPatch {
            corners,
            color,
            shape,
            section_planes: Vec::new(),
            clip_positions: [[0.; 3]; 4],
            artwork: None,
            translucent: (color[3] < 1.).then_some(true),
            face_shadow: None,
        },
    }
}

fn cached_cylinder_mesh(radius: f64, half_height: f64) -> std::sync::Arc<SpatialMesh> {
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

pub(super) fn mesh(
    owner: EntityId,
    data: std::sync::Arc<SpatialMesh>,
    pose: Pose,
    cam: Camera,
    world: Affine,
    color: [f32; 4],
    light: Option<V3>,
    material: SpatialMaterial,
    scale: f64,
    texture: Option<SpatialTexture>,
    sections: Option<&[SectionPlane]>,
) -> (Patch, Rect) {
    let [a, b, c, d, tx, ty] = world.as_coeffs();
    let row = |axis: V3, t: f64| {
        [
            dot(axis, pose.u) * scale,
            dot(axis, pose.v) * scale,
            dot(axis, pose.n) * scale,
            dot(axis, pose.o) + t,
        ]
    };
    let canvas_row = |axis, t| row(sub(axis, mul(cam.eye, t * cam.inverse_distance)), t);
    let rows = [
        canvas_row(add(mul(cam.right, a), mul(cam.down, c)), tx),
        canvas_row(add(mul(cam.right, b), mul(cam.down, d)), ty),
        row(cam.eye, 0.),
    ];
    let world_rows = [
        [
            pose.u[0] * scale,
            pose.v[0] * scale,
            pose.n[0] * scale,
            pose.o[0],
        ],
        [
            pose.u[1] * scale,
            pose.v[1] * scale,
            pose.n[1] * scale,
            pose.o[1],
        ],
        [
            pose.u[2] * scale,
            pose.v[2] * scale,
            pose.n[2] * scale,
            pose.o[2],
        ],
    ];
    let ranges = rows.map(|r| {
        let mut min = r[3];
        let mut max = r[3];
        for (i, &k) in r[..3].iter().enumerate() {
            let u = k * data.bounds[0][i];
            let v = k * data.bounds[1][i];
            min += u.min(v);
            max += u.max(v);
        }
        (min, max)
    });
    let [(x0, x1), (y0, y1), (z0, z1)] = ranges;
    let model_bounds = data.bounds;
    let light = light.map(|l| [pose.u, pose.v, pose.n].map(|axis| dot(l, axis) as f32));
    let view_dir = [pose.u, pose.v, pose.n].map(|axis| dot(cam.eye, axis) as f32);
    let mut material = material;
    if let Some(planes) = sections {
        if let Some(cap) = planes.iter().rev().find(|p| p.cap_color[3] > 0.0) {
            material.section_cap_color = cap.cap_color;
        }
        if planes.iter().any(|p| p.hatch) {
            material.section_hatch = true;
        }
    }
    let mut patch = primitive(
        owner,
        [[x0, y0, z0], [x1, y0, z1], [x0, y1, z0], [x1, y1, z1]],
        color,
        SpatialShape::Mesh {
            rows,
            world_rows,
            light,
            view_dir,
            material,
            texture,
            wireframe: None,
            data,
        },
    );
    patch.ink.section_planes =
        sections::gpu_clip_planes(sections, pose, scale).unwrap_or_else(|| vec![[f64::NAN; 4]]);
    let bounds = if cam.is_perspective() {
        let points = std::array::from_fn(|i| {
            let p = [0, 1, 2].map(|j| model_bounds[(i >> j) & 1][j]);
            add(pose.o, pose.vector(mul(p, scale)))
        });
        cam.bounds(points, world)
    } else {
        Rect::new(x0, y0, x1, y1)
    };
    (patch, bounds)
}
