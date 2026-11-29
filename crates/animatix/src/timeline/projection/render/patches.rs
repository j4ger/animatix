//! Lower an opaque model to depth-tested quads. Keep the reference raster
//! for picking, authored blending, displaced planes and unbounded exports.
use super::super::{ModelSample, ProjectedGeometry};
use super::*;
use crate::scene::{FaceArtwork, SpatialLayer, SpatialPatch};

pub(super) const MAX_PATCHES: usize = 256;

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
                radius: sample.radius,
                light: (!g.flat).then(|| {
                    [camera.right, camera.down, camera.eye].map(|axis| dot(axis, light) as f32)
                }),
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
                radius: 0.,
                light: None,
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
    patches: &mut [Patch],
    owner: Option<EntityId>,
    face: &str,
    transform: Affine,
    clip: Option<Rect>,
    scene: &Scene,
    scale: f64,
) -> bool {
    let Some(bounds) = clip else { return false };
    let Some(patch) = patches.iter_mut().rev().find(|p| Some(p.owner) == owner && p.face == face)
    else {
        return false;
    };
    if patch.transform != transform || patch.ink.artwork.is_some() {
        return false;
    }
    // Bound resident texture size and preserve the vector reference path when
    // high-density output exceeds the live layer budget.
    let size = [bounds.width(), bounds.height()].map(|v| (v * scale * 2.).ceil().max(1.) as u32);
    if size.into_iter().max().unwrap() > 1024 {
        return false;
    }
    let Some(scene) = scene.face_local_ink(transform.inverse()) else {
        return false;
    };
    patch.ink.artwork = Some(FaceArtwork {
        scene,
        bounds,
        size,
    });
    true
}

pub(super) fn layer(items: &Contents, bounds: Rect, scale: f64) -> Option<SpatialLayer> {
    let patches = items.patches.as_ref()?;
    if patches.is_empty() {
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
        patches: patches.iter().map(|p| p.ink.clone()).collect(),
    })
}
