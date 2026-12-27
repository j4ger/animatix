//! Face-local artwork shares the GPU image cache across camera poses. The
//! reference raster uses the same homography to compare depth and pick ink.
use super::*;
use crate::scene::{FaceArtwork, SpatialLayer, SpatialPatch, SpatialShape};

pub(super) struct Projection {
    pub(super) camera: Camera,
    pub(super) canvas: Affine,
    pub(super) pose: Pose,
    pub(super) ink_transform: Affine,
}

impl Projection {
    pub(super) fn local_hit_point(&self, canvas: Point, depth: f64) -> Point {
        let (o, direction) = self.camera.ray(self.canvas.inverse() * canvas);
        let [x, y, _] = self.pose.local_point(add(o, mul(direction, depth)));
        self.ink_transform * Point::new(x, y)
    }

    pub(super) fn bounds(&self, rect: Rect) -> Rect {
        let pose = Pose {
            o: add(self.pose.o, self.pose.vector([rect.center().x, rect.center().y, 0.])),
            ..self.pose
        };
        self.camera
            .bounds(box_corners(pose, [rect.width() * 0.5, rect.height() * 0.5, 0.]), self.canvas)
    }

    pub(super) fn local_ink(&self, scene: &Scene) -> Scene {
        let inverse = self.ink_transform.inverse();
        scene.face_local_ink(inverse).unwrap_or_else(|| {
            let mut local = Scene::new();
            local.append(scene, Some(inverse));
            local
        })
    }

    pub(super) fn project(
        &self,
        mut scene: Scene,
        rect: Rect,
        bounds: Rect,
        scale: f64,
        quality: f64,
        sections: &[SectionPlane],
        opacity: f32,
    ) -> Scene {
        if !sections.is_empty() {
            scene = clip_to_sections(scene, self.pose, rect, sections);
        }

        let mut result = Scene::new();
        if scene.draws().is_empty() || bounds.is_zero_area() {
            return result;
        }
        let extent = [rect.width(), rect.height()];
        let density = (scale * 2.).min(1024. / extent[0].max(extent[1]));
        let size = extent.map(|length| (length * density).ceil().clamp(1., 1024.) as u32);
        let patch = SpatialPatch {
            corners: patches::model_quad(self.camera, self.canvas, self.pose, rect),
            color: [1., 1., 1., opacity],
            shape: SpatialShape::Plane {
                include_equal: false,
                uv_map: None,
            },
            section_planes: Vec::new(),
            clip_positions: [[0.; 3]; 4],
            artwork: Some(FaceArtwork {
                scene,
                bounds: rect,
                size,
            }),
            translucent: None,
            face_shadow: None,
        };
        result.spatial_layer(SpatialLayer {
            bounds,
            size: [bounds.width(), bounds.height()].map(|d| (d * scale).ceil().max(1.) as u32),
            quality,
            inverse_distance: self.camera.inverse_distance,
            patches: vec![patch],
            shadows: None,
            lighting: crate::scene::SpatialLightingPreset::Default,
            point_lights: Default::default(),
            fog: Default::default(),
            npr: Default::default(),
            dof: Default::default(),
        });
        result
    }
}

pub(super) fn clip_to_sections(
    scene: Scene,
    pose: Pose,
    rect: Rect,
    sections: &[SectionPlane],
) -> Scene {
    let mut polygon = vec![
        Point::new(rect.x0, rect.y0),
        Point::new(rect.x1, rect.y0),
        Point::new(rect.x1, rect.y1),
        Point::new(rect.x0, rect.y1),
    ];
    for section in sections {
        let distance = |p: Point| {
            dot(section.normal, add(pose.o, pose.vector([p.x, p.y, 0.]))) - section.offset
        };
        let Some(mut previous) = polygon.last().copied() else {
            return Scene::new();
        };
        let mut prior = distance(previous);
        let mut clipped = Vec::with_capacity(polygon.len() + 1);
        for point in polygon {
            let next = distance(point);
            if (prior >= 0.) != (next >= 0.) {
                clipped.push(previous + (point - previous) * (prior / (prior - next)));
            }
            if next >= 0. {
                clipped.push(point);
            }
            (previous, prior) = (point, next);
        }
        polygon = clipped;
    }
    let mut result = Scene::new();
    if polygon.len() >= 3 {
        let mut path = BezPath::new();
        path.move_to(polygon[0]);
        for point in &polygon[1..] {
            path.line_to(*point);
        }
        path.close_path();
        result.push_clip(peniko::Fill::NonZero, Affine::IDENTITY, &path);
        result.append(&scene, None);
        result.pop_layer();
    }
    result
}
