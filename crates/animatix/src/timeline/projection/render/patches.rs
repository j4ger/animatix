//! Lower a model to depth-tested quads and analytic ray-cast patches.
//! Keep the reference raster for picking, displaced planes and unbounded exports.
#[path = "patch_caps.rs"]
mod patch_caps;
use patch_caps::{
    box_cap_mesh, cached_cylinder_mesh, cylinder_cap_mesh, push_section_cap, sphere_cap_mesh,
    unit_sphere_mesh,
};

use super::super::{ModelSample, ProjectedGeometry};
use super::*;
use crate::scene::{
    FaceArtwork, SpatialLayer, SpatialMaterial, SpatialMesh, SpatialPatch, SpatialPattern,
    SpatialShape, SpatialTexture,
};

pub(super) const MAX_PATCHES: usize = 65536;
const MAX_SPATIAL_LAYER_EXTENT: u32 = 4096;

pub(super) struct Patch {
    pub(super) owner: EntityId,
    pub(super) face: &'static str,
    pub(super) transform: Affine,
    pub(super) ink: SpatialPatch,
}

fn q_space_rows(pose: Pose, cam: Camera, world: Affine, scale: f64) -> [[f64; 4]; 3] {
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
    [
        canvas_row(add(mul(cam.right, a), mul(cam.down, c)), tx),
        canvas_row(add(mul(cam.right, b), mul(cam.down, d)), ty),
        row(cam.eye, 0.),
    ]
}

fn q_space_ranges(rows: [[f64; 4]; 3], bounds: [[f64; 3]; 2]) -> [(f64, f64); 3] {
    rows.map(|r| {
        let mut min = r[3];
        let mut max = r[3];
        for (i, &k) in r[..3].iter().enumerate() {
            let u = k * bounds[0][i];
            let v = k * bounds[1][i];
            min += u.min(v);
            max += u.max(v);
        }
        (min, max)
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
    let sectioned = sections.is_some_and(|planes| !planes.is_empty());
    let canvas_to_camera = world.inverse();

    if g.kind == Kind::Sphere {
        let radius = f64::from(sample.radius);
        let cam_pose = Pose {
            o: pose.o,
            u: camera.right,
            v: camera.down,
            n: camera.eye,
        };
        let q_rows = q_space_rows(cam_pose, camera, world, 1.0);
        let [(x0, x1), (y0, y1), (z0, z1)] = q_space_ranges(q_rows, [[-radius; 3], [radius; 3]]);
        let straddles_near = camera.is_perspective() && camera.weight(z1) < Camera::NEAR_W;
        let wants_mesh = sectioned
            || sample.material.pattern != SpatialPattern::None
            || !radius.is_finite()
            || radius <= 0.0
            || !canvas_to_camera.is_finite()
            || straddles_near;
        if wants_mesh {
            let (mut patch, _) = mesh(
                owner,
                unit_sphere_mesh(),
                pose,
                camera,
                world,
                color,
                (!g.flat).then_some(light),
                sample.material,
                radius,
                None,
                sections,
            );
            patch.face = "";
            patches.push(patch);
            if sectioned
                && let Some(cap) = sphere_cap_mesh(
                    radius,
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
        let [cx, cy] = camera.xy(pose.o);
        let canvas_rect = if camera.is_perspective() {
            camera.bounds(box_corners(cam_pose, [radius; 3]), world)
        } else {
            world.transform_rect_bbox(Rect::new(cx - radius, cy - radius, cx + radius, cy + radius))
        };
        if !canvas_rect.is_finite() || canvas_rect.is_zero_area() {
            return;
        }
        patches.push(Patch {
            owner,
            face: "",
            transform: world,
            ink: SpatialPatch {
                corners: [[x0, y0, z0], [x1, y0, z1], [x0, y1, z0], [x1, y1, z1]],
                color,
                shape: SpatialShape::Sphere {
                    canvas_rect,
                    canvas_to_camera,
                    q_rows,
                    radius: sample.radius,
                    light: (!g.flat).then(|| {
                        [camera.right, camera.down, camera.eye].map(|axis| dot(axis, light) as f32)
                    }),
                    material: sample.material,
                    world_center: pose.o,
                    camera_center: [cx, cy, dot(camera.eye, pose.o)],
                    camera_right: camera.right.map(|v| v as f32),
                    camera_down: camera.down.map(|v| v as f32),
                    camera_eye: camera.eye.map(|v| v as f32),
                },
                section_planes: Vec::new(),
                clip_positions: [[0.; 3]; 4],
                artwork: None,
                translucent: (color[3] < 1.).then_some(true),
                face_shadow: None,
            },
        });
        return;
    }

    if g.kind == Kind::Cylinder {
        let radius = f64::from(sample.radius);
        let half_height = f64::from(sample.height) * 0.5;
        let q_rows = q_space_rows(pose, camera, world, 1.0);
        let [(x0, x1), (y0, y1), (z0, z1)] = q_space_ranges(
            q_rows,
            [
                [-radius, -radius, -half_height],
                [radius, radius, half_height],
            ],
        );
        let straddles_near = camera.is_perspective() && camera.weight(z1) < Camera::NEAR_W;
        let wants_mesh = sectioned
            || sample.material.pattern != SpatialPattern::None
            || !radius.is_finite()
            || radius <= 0.0
            || !half_height.is_finite()
            || half_height < 0.0
            || !canvas_to_camera.is_finite()
            || straddles_near;
        if wants_mesh {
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
            if sectioned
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
        let [cx, cy] = camera.xy(pose.o);
        let rx = super::super::cylinder_extent(pose, radius, half_height, camera.right);
        let ry = super::super::cylinder_extent(pose, radius, half_height, camera.down);
        let canvas_rect = if camera.is_perspective() {
            camera.bounds(box_corners(pose, [radius, radius, half_height]), world)
        } else {
            world.transform_rect_bbox(Rect::new(cx - rx, cy - ry, cx + rx, cy + ry))
        };
        if !canvas_rect.is_finite() || canvas_rect.is_zero_area() {
            return;
        }
        let axes = [pose.u, pose.v, pose.n];
        let camera_in_local = [
            axes.map(|axis| dot(camera.right, axis)),
            axes.map(|axis| dot(camera.down, axis)),
            axes.map(|axis| dot(camera.eye, axis)),
        ];
        patches.push(Patch {
            owner,
            face: "",
            transform: world,
            ink: SpatialPatch {
                corners: [[x0, y0, z0], [x1, y0, z1], [x0, y1, z0], [x1, y1, z1]],
                color,
                shape: SpatialShape::Cylinder {
                    canvas_rect,
                    canvas_to_camera,
                    q_rows,
                    radius: sample.radius,
                    half_height: (sample.height * 0.5),
                    light: (!g.flat).then(|| {
                        [camera.right, camera.down, camera.eye].map(|axis| dot(axis, light) as f32)
                    }),
                    material: sample.material,
                    world_center: pose.o,
                    pose_axes: axes,
                    camera_in_local,
                },
                section_planes: Vec::new(),
                clip_positions: [[0.; 3]; 4],
                artwork: None,
                translucent: (color[3] < 1.).then_some(true),
                face_shadow: None,
            },
        });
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
    let wants_mesh = sample.bevel > 0.0 || sample.material.pattern != SpatialPattern::None;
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
        dof: items.dof,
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
        dof: layer.dof,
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
            dof: layer.dof,
        }
    });
    (solids, foreground)
}

fn depth_only_occluder(patch: &SpatialPatch) -> SpatialPatch {
    let shape = match &patch.shape {
        SpatialShape::Sphere {
            canvas_rect,
            canvas_to_camera,
            q_rows,
            radius,
            material,
            world_center,
            camera_center,
            camera_right,
            camera_down,
            camera_eye,
            ..
        } => SpatialShape::Sphere {
            canvas_rect: *canvas_rect,
            canvas_to_camera: *canvas_to_camera,
            q_rows: *q_rows,
            radius: *radius,
            light: None,
            material: *material,
            world_center: *world_center,
            camera_center: *camera_center,
            camera_right: *camera_right,
            camera_down: *camera_down,
            camera_eye: *camera_eye,
        },
        SpatialShape::Cylinder {
            canvas_rect,
            canvas_to_camera,
            q_rows,
            radius,
            half_height,
            material,
            world_center,
            pose_axes,
            camera_in_local,
            ..
        } => SpatialShape::Cylinder {
            canvas_rect: *canvas_rect,
            canvas_to_camera: *canvas_to_camera,
            q_rows: *q_rows,
            radius: *radius,
            half_height: *half_height,
            light: None,
            material: *material,
            world_center: *world_center,
            pose_axes: *pose_axes,
            camera_in_local: *camera_in_local,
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
    let rows = q_space_rows(pose, cam, world, scale);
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
    let [(x0, x1), (y0, y1), (z0, z1)] = q_space_ranges(rows, data.bounds);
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
