//! Lower an opaque model to depth-tested quads. Keep the reference raster
//! for picking, authored blending, displaced planes and unbounded exports.
use super::super::{ModelSample, ProjectedGeometry};
use super::*;
use crate::scene::{
    FaceArtwork, SpatialLayer, SpatialMesh, SpatialPatch, SpatialShape, SpatialTexture,
};

pub(super) const MAX_PATCHES: usize = 4096;

pub(super) struct Patch {
    owner: EntityId,
    face: &'static str,
    transform: Affine,
    ink: SpatialPatch,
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
) {
    if g.kind == Kind::Sphere {
        let [x, y] = camera.xy(pose.o);
        let radius = f64::from(sample.radius);
        let rect = Rect::new(x - radius, y - radius, x + radius, y + radius);
        patches.push(Patch {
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
                },
                artwork: None,
            },
        });
        return;
    }
    let dims = sample.dimensions.map(f64::from);
    for face in animatix_core::spatial::FACES {
        let mut local = Pose::face(face).expect("catalog box face");
        local.o = std::array::from_fn(|i| local.n[i] * dims[i] * 0.5);
        let face_pose = pose.compose(local);
        if dot(camera.eye, face_pose.n) <= 0. {
            continue;
        }
        let transform = world * camera.affine(face_pose);
        let [w, h] = super::super::face_size(face, dims);
        let rect = Rect::from_center_size(Point::ORIGIN, (w, h));
        let z = dot(camera.eye, face_pose.o);
        let zx = dot(camera.eye, face_pose.u) * w * 0.5;
        let zy = dot(camera.eye, face_pose.v) * h * 0.5;
        let shade = if g.flat {
            1.
        } else {
            diffuse(dot(face_pose.n, light))
        };
        let color = std::array::from_fn(|i| {
            if i == 3 {
                1.
            } else {
                (color[i] * shade * 255.).floor() / 255.
            }
        });
        patches.push(Patch {
            owner,
            face,
            transform,
            ink: SpatialPatch {
                corners: quad(
                    transform,
                    rect,
                    [z - zx - zy, z + zx - zy, z - zx + zy, z + zx + zy],
                ),
                color,
                shape: SpatialShape::Face,
                artwork: None,
            },
        });
    }
}

// Largest singular value of the 2D canvas transform. Keeping camera
// foreshortening outside this density makes a face texture reusable on orbit.
pub(super) fn magnification(world: Affine) -> f64 {
    let [a, b, c, d, _, _] = world.as_coeffs();
    ((a + d).hypot(b - c) + (a - d).hypot(b + c)) * 0.5
}

pub(super) fn mount(
    patches: &mut Vec<Patch>,
    owner: Option<EntityId>,
    face: &str,
    transform: Affine,
    clip: Option<Rect>,
    scene: &Scene,
    scale: f64,
    pose: Pose,
    camera: Camera,
    id: EntityId,
) -> bool {
    let Some(scene) = scene.face_local_ink(transform.inverse()) else {
        return false;
    };
    let Some(bounds) = clip.or_else(|| coverage::known_ink_bounds(&scene).map(|r| r.expand()))
    else {
        return false;
    };
    if !bounds.is_finite() || bounds.is_zero_area() {
        return false;
    }
    // Bound resident texture size and preserve the vector reference path when
    // high-density output exceeds the live layer budget.
    let size = [bounds.width(), bounds.height()].map(|v| (v * scale * 2.).ceil().max(1.) as u32);
    if size.into_iter().max().unwrap() > 1024 {
        return false;
    }
    let art = FaceArtwork {
        scene,
        bounds,
        size,
    };
    if clip.is_some() {
        let Some(patch) = patches.iter_mut().rev().find(|p| {
            Some(p.owner) == owner
                && p.face == face
                && p.transform == transform
                && p.ink.artwork.is_none()
        }) else {
            return false;
        };
        patch.ink.artwork = Some(art);
    } else {
        let z = dot(camera.eye, pose.o);
        let dx = dot(camera.eye, pose.u);
        let dy = dot(camera.eye, pose.v);
        let depths = [
            (bounds.x0, bounds.y0),
            (bounds.x1, bounds.y0),
            (bounds.x0, bounds.y1),
            (bounds.x1, bounds.y1),
        ]
        .map(|(x, y)| z + x * dx + y * dy);
        let mut patch = primitive(
            id,
            quad(transform, bounds, depths),
            [0.; 4],
            SpatialShape::Plane {
                include_equal: false,
            },
        );
        patch.ink.artwork = Some(art);
        patches.push(patch);
    }
    true
}

pub(super) fn layer(items: &Contents, bounds: Rect, scale: f64) -> Option<SpatialLayer> {
    let patches = items.patches.as_ref()?;
    if patches.is_empty() || patches.len() > MAX_PATCHES {
        return None;
    }
    let physical = Affine::scale(scale).transform_rect_bbox(bounds).expand();
    let size = [physical.width() as u32, physical.height() as u32];
    if size.contains(&0) || size.iter().any(|&v| v > 1024) {
        return None;
    }
    if patches.iter().any(|p| !p.ink.corners.iter().flatten().all(|x| x.is_finite())) {
        return None;
    }
    Some(SpatialLayer {
        bounds: Affine::scale(1. / scale).transform_rect_bbox(physical),
        size,
        patches: super::plane_order::ordered(patches.iter().map(|p| &p.ink))?,
    })
}

fn primitive(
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
            artwork: None,
        },
    }
}

pub(super) fn line_piece(
    owner: EntityId,
    geo: &Geometry,
    world: Affine,
    color: [f32; 4],
) -> Option<Patch> {
    let vertex = |p: Point, z: f64| {
        let p = world * p;
        [p.x, p.y, z]
    };
    match *geo {
        Geometry::Triangle {
            origin,
            u,
            v,
            du,
            dv,
            ..
        } => {
            let a = vertex(origin.point, origin.depth);
            let b = vertex(origin.point + u, origin.depth + du);
            let c = vertex(origin.point + v, origin.depth + dv);
            Some(primitive(owner, [a, b, c, c], color, SpatialShape::Face))
        },
        Geometry::Stroke {
            from,
            to,
            delta,
            radius_sq,
            ..
        } => {
            let radius = radius_sq.sqrt();
            let length = delta.hypot();
            let axis = if length > 1e-8 {
                delta * (radius / length)
            } else {
                kurbo::Vec2::new(radius, 0.)
            };
            let side = axis.turn_90();
            let (z0, z1) = if length > 1e-8 {
                (from.depth, to.depth)
            } else {
                let z = from.depth.max(to.depth);
                (z, z)
            };
            let left = from.point - axis;
            let right = to.point + axis;
            Some(primitive(
                owner,
                [
                    vertex(left - side, z0),
                    vertex(right - side, z1),
                    vertex(left + side, z0),
                    vertex(right + side, z1),
                ],
                color,
                SpatialShape::Stroke {
                    span: (length / radius) as f32,
                },
            ))
        },
        _ => None,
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
    scale: f64,
    texture: Option<SpatialTexture>,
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
    let rows = [
        row(add(mul(cam.right, a), mul(cam.down, c)), tx),
        row(add(mul(cam.right, b), mul(cam.down, d)), ty),
        row(cam.eye, 0.),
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
    let light = light.map(|l| [pose.u, pose.v, pose.n].map(|axis| dot(l, axis) as f32));
    (
        primitive(
            owner,
            [[x0, y0, z0], [x1, y0, z1], [x0, y1, z0], [x1, y1, z1]],
            color,
            SpatialShape::Mesh {
                rows,
                light,
                texture,
                data,
            },
        ),
        Rect::new(x0, y0, x1, y1),
    )
}
