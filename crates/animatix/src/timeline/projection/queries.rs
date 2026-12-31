//! Model-space bounds and canvas coordinates for actor queries.
use super::face_size;
use super::math::{box_corners, dot};
use super::*;

/// Effective rendering path for a `Space3D` at a sampled timestamp.
#[derive(Clone, Debug, PartialEq)]
pub struct SpatialRenderPathInfo {
    /// `"gpu"` when the `Space3D` qualifies for the hardware depth pass, or
    /// `"reference"` when it falls back to the CPU reference rasterizer.
    pub render_path: &'static str,
    /// Specific reason the `Space3D` fell back to `"reference"`, when applicable.
    pub fallback_reason: Option<String>,
    /// Canvas-space `[x0, y0, x1, y1]` viewport bounds when `Space3D` declares `size`.
    pub viewport_bounds: Option<[f64; 4]>,
    /// Whether `Space3D` clips projected output to `viewport_bounds`.
    pub clip_viewport: bool,
}

impl Timeline {
    pub(in crate::timeline) fn enclosing_model(
        &self,
        mut id: EntityId,
    ) -> Option<(EntityId, EntityId)> {
        let mut plane = None;
        loop {
            if let Some(g) = &self.world.geometry(id).projection {
                if g.kind() == Kind::Plane {
                    plane = Some(id);
                }
                if g.kind() == Kind::Space {
                    return Some((id, plane.unwrap_or(id)));
                }
            }
            id = self.world.hierarchy(id).parent?;
        }
    }
    /// Project a model or surface origin through its owning Space3D.
    /// Surface anchors have no model projection of their own, so their 2D
    /// origin is measured relative to the nearest Plane and embedded in that
    /// Plane's pose before projection.
    pub(in crate::timeline) fn projected_model_origin(
        &self,
        id: EntityId,
        frame: &crate::primitives::RenderFrame<'_>,
        projected: bool,
    ) -> Option<kurbo::Point> {
        let overrides = frame.overrides;
        let (space, plane) = self.enclosing_model(id)?;
        let (camera, model_point) = if self.world.geometry(id).projection.is_some() {
            let (camera, pose, _) = self.model_pose_at(id, frame.time_ms, overrides)?;
            (camera, pose.o)
        } else {
            if plane == space {
                return None;
            }
            let (camera, pose, _) = self.model_pose_at(plane, frame.time_ms, overrides)?;
            let (anchor, _) = self.actor_point_pose_relative(id, frame, projected, Some(plane));
            let local = anchor.local_transform * kurbo::Point::ORIGIN;
            (camera, add(pose.o, pose.vector([local.x, local.y, 0.])))
        };
        let [x, y] = camera.project(model_point)?;
        let (space_transform, _) = self.actor_point_transform(space, frame, projected);
        Some(space_transform * kurbo::Point::new(x, y))
    }
    pub(in crate::timeline) fn has_perspective_parent(
        &self,
        id: EntityId,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> bool {
        if !self.uses_spatial_raster() {
            return false;
        }
        let Some((space, _)) = self.enclosing_model(id) else {
            return false;
        };
        if let Some(props) = overrides.get_by_id(&self.world, space) {
            if let Some(value) = props.get("view.distance") {
                return matches!(value, Value::Num(d) if view::inverse_distance(*d).is_some());
            }
            if let Some(value) = props.get("view") {
                return view_value(value).is_ok_and(|(_, inverse)| inverse > 0.);
            }
        }
        self.world
            .geometry(space)
            .projection
            .as_ref()
            .and_then(|geometry| geometry.space().and_then(|s| s.inverse_distance.as_ref()))
            .is_some_and(|distance| distance.evaluate(t) > 0.)
    }

    pub(in crate::timeline) fn projected_plane_bounds(
        &self,
        id: EntityId,
        frame: &crate::primitives::RenderFrame<'_>,
        projected: bool,
        rect: kurbo::Rect,
    ) -> Option<kurbo::Rect> {
        if !self.uses_spatial_raster() || self.world.geometry(id).projection.is_some() {
            return None;
        }
        let (space, plane) = self.enclosing_model(id)?;
        if space == plane {
            return None;
        }
        let (camera, pose, _) = self.model_pose_at(plane, frame.time_ms, frame.overrides)?;
        if !camera.is_perspective() {
            return None;
        }
        let (anchor, _) = self.actor_point_pose_relative(id, frame, projected, Some(plane));
        let local = anchor.local_transform;
        let canvas = self.actor_point_transform(space, frame, projected).0;
        let corners = std::array::from_fn(|i| {
            let p = local
                * kurbo::Point::new(
                    if i & 1 == 0 { rect.x0 } else { rect.x1 },
                    if i & 2 == 0 { rect.y0 } else { rect.y1 },
                );
            add(pose.o, pose.vector([p.x, p.y, 0.]))
        });
        Some(camera.bounds(corners, canvas))
    }

    pub(in crate::timeline) fn spatial_bounds(
        &self,
        id: EntityId,
        t: u64,
        world: Affine,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<kurbo::Rect> {
        let g = self.world.geometry(id).projection.as_ref()?;
        let (cam, pose, _) = self.model_pose_at(id, t, overrides)?;
        let s = self.model_sample(id, t, overrides)?;
        if cam.is_perspective() {
            let [x, y] = cam.project(pose.o).unwrap_or([0.; 2]);
            let relative = world * Affine::translate((-x, -y));
            return render::perspective_bounds(g.kind(), s, pose, cam, relative);
        }
        let [a, b, c, d, x, y] = world.as_coeffs();
        let extent = |v: V3| match g.kind() {
            Kind::Sphere => Some(f64::from(s.radius) * math::dot(v, v).sqrt()),
            Kind::Cylinder => {
                let max_r = f64::from(s.radius).max(s.top_radius.map_or(0., f64::from));
                Some(cylinder_extent(pose, max_r, f64::from(s.height) * 0.5, v))
            },
            Kind::Torus => {
                let outer = f64::from(s.radius) + f64::from(s.tube_radius);
                Some(cylinder_extent(pose, outer, f64::from(s.tube_radius), v))
            },
            Kind::Box => {
                let h = s.dimensions.map(|d| f64::from(d) * 0.5);
                Some(
                    h[0] * math::dot(v, pose.u).abs()
                        + h[1] * math::dot(v, pose.v).abs()
                        + h[2] * math::dot(v, pose.n).abs(),
                )
            },
            _ => None,
        };
        let w = extent(add(math::mul(cam.right, a), math::mul(cam.down, c)))?;
        let h = extent(add(math::mul(cam.right, b), math::mul(cam.down, d)))?;
        Some(kurbo::Rect::new(x - w, y - h, x + w, y + h))
    }
    pub(in crate::timeline) fn spatial_local_affine(
        &self,
        id: EntityId,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<Affine> {
        let g = self.world.geometry(id).projection.as_ref()?;
        if g.kind() == Kind::Space {
            return None;
        }
        let (cam, mut pose, parent) = self.model_pose_at(id, t, overrides)?;
        let parent_is_space = self
            .world
            .hierarchy(id)
            .parent
            .and_then(|p| self.world.geometry(p).projection.as_ref())
            .is_some_and(|p| p.kind() == Kind::Space);
        let parent_origin = if parent_is_space { [0.; 3] } else { parent.o };
        if cam.is_perspective() {
            let projected_parent = cam.project(parent_origin).unwrap_or([0.; 2]);
            if g.kind() == Kind::Plane {
                return Some(
                    Affine::translate((-projected_parent[0], -projected_parent[1]))
                        * cam.affine(pose),
                );
            }
            let [x, y] = cam.project(pose.o).unwrap_or([0.; 2]);
            return Some(Affine::translate((x - projected_parent[0], y - projected_parent[1])));
        }
        pose.o = sub(pose.o, parent_origin);
        if g.kind() == Kind::Plane {
            Some(cam.affine(pose))
        } else {
            let [x, y] = cam.project(pose.o)?;
            Some(Affine::translate((x, y)))
        }
    }

    pub(in crate::timeline) fn virtual_face_local_affine(
        &self,
        owner_id: EntityId,
        slot: &str,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<Affine> {
        let g = self.world.geometry(owner_id).projection.as_ref()?;
        if !g.kind().has_faces() {
            return None;
        }
        let role = role_for_type(self.world.actor_type(owner_id));
        if !role.face_slots().contains(&slot) {
            return None;
        }
        let face = Pose::face(slot)?;
        let (cam, par, _, parent_scale) = self.model_pose_and_scale_at(owner_id, t, overrides)?;
        let owner_dims = self
            .model_sample(owner_id, t, overrides)?
            .with_scale(parent_scale)
            .face_owner(g.kind())?;
        let local_pose = Pose {
            o: std::array::from_fn(|i| face.n[i] * owner_dims[i] as f64 * 0.5),
            ..Pose::ID
        }
        .compose(face);
        let mut pose = par.compose(local_pose);
        if cam.is_perspective() {
            let projected_parent = cam.project(par.o).unwrap_or([0.; 2]);
            return Some(
                Affine::translate((-projected_parent[0], -projected_parent[1])) * cam.affine(pose),
            );
        }
        pose.o = sub(pose.o, par.o);
        Some(cam.affine(pose))
    }
}

/// Model-space and camera-depth extents of one solid actor inside a `Space3D`.
///
/// Bounds are an axis-aligned box in the owning space's model coordinates, not
/// in the actor's local frame. Thin faces (`Plane`) keep a zero-thickness box at
/// their pose so callers can distinguish coplanar layering from solid overlap.
#[derive(Clone, Debug, PartialEq)]
pub struct SpatialActorBox {
    /// Label of the owning `Space3D`.
    pub space: String,
    /// `box`, `sphere`, `cylinder`, `plane`, `mesh`, or `tube`.
    pub kind: &'static str,
    /// Minimum corner of the world-axis AABB in the space's model coordinates.
    pub model_min: [f64; 3],
    /// Maximum corner of the world-axis AABB in the space's model coordinates.
    pub model_max: [f64; 3],
    /// Smaller camera depth (`dot(camera.eye, point)`) of the box; farther from the eye.
    pub camera_depth_min: f64,
    /// Larger camera depth of the box; nearer the eye.
    pub camera_depth_max: f64,
}

impl Timeline {
    /// Whether `label` is a `Space3D` or lives anywhere beneath one.
    pub fn is_in_space3d(&self, label: &str) -> bool {
        let Some(mut id) = self.world.get_id(label) else {
            return false;
        };
        loop {
            if self
                .world
                .geometry(id)
                .projection
                .as_ref()
                .is_some_and(|g| g.kind() == Kind::Space)
            {
                return true;
            }
            let Some(parent) = self.world.hierarchy(id).parent else {
                return false;
            };
            id = parent;
        }
    }

    /// Solid extents for one spatial actor at `time_ms`.
    ///
    /// Returns `None` for non-spatial actors and for containers
    /// (`Space3D`, `Group`, `Anchor`) or strokes (`Line`, `Arrow`, `Curve`)
    /// that must not participate in solid collision checks.
    pub fn spatial_actor_box(&self, label: &str, time_ms: u64) -> Option<SpatialActorBox> {
        let id = self.world.get_id(label)?;
        let g = self.world.geometry(id).projection.as_ref()?;
        let kind = match g.kind() {
            Kind::Box => "box",
            Kind::Sphere => "sphere",
            Kind::Cylinder => "cylinder",
            Kind::Plane => "plane",
            Kind::Mesh
            | Kind::HeightField
            | Kind::Extrude
            | Kind::Lathe
            | Kind::Sweep
            | Kind::Loft
            | Kind::Boolean => "mesh",
            Kind::Torus => "torus",
            Kind::Tube => "tube",
            Kind::Space
            | Kind::Group
            | Kind::Anchor
            | Kind::Line
            | Kind::Arrow
            | Kind::Curve
            | Kind::Light => {
                return None;
            },
        };
        let (space_id, _) = self.enclosing_model(id)?;
        let space = self.world.label(space_id)?.to_string();
        let (camera, pose, _, scale) = self.model_pose_and_scale_at(
            id,
            time_ms,
            crate::timeline::modifiers::FrameOverridesRef::Empty,
        )?;
        let sample = self
            .model_sample(id, time_ms, crate::timeline::modifiers::FrameOverridesRef::Empty)?
            .with_scale(scale);
        let (model_min, model_max, depth_min, depth_max) = match g.kind() {
            Kind::Sphere => {
                let radius = f64::from(sample.radius).abs();
                let center = pose.o;
                let min = std::array::from_fn(|axis| center[axis] - radius);
                let max = std::array::from_fn(|axis| center[axis] + radius);
                let depth = dot(camera.eye, center);
                (min, max, depth - radius, depth + radius)
            },
            Kind::Box | Kind::Cylinder => {
                let half = if g.kind() == Kind::Box {
                    sample.dimensions.map(|value| f64::from(value) * 0.5)
                } else {
                    let max_r = f64::from(sample.radius)
                        .abs()
                        .max(sample.top_radius.map_or(0.0, |r| f64::from(r).abs()));
                    [max_r, max_r, f64::from(sample.height).abs() * 0.5]
                };
                self.spatial_corners_box(box_corners(pose, half), camera)
            },
            Kind::Mesh => {
                let mesh = g.mesh()?;
                let [lower, upper] = mesh.scaled_bounds();
                self.spatial_local_bounds_box(
                    pose,
                    lower.map(|v| v * scale),
                    upper.map(|v| v * scale),
                    camera,
                )
            },
            Kind::Torus => {
                let outer = f64::from(sample.radius).abs() + f64::from(sample.tube_radius).abs();
                let half = [outer, outer, f64::from(sample.tube_radius).abs()];
                self.spatial_corners_box(box_corners(pose, half), camera)
            },
            Kind::Extrude | Kind::Lathe | Kind::Sweep | Kind::Loft => {
                let mesh = self.procedural_mesh_for(
                    id,
                    g,
                    sample,
                    time_ms,
                    self.canvas_dimensions(),
                    crate::timeline::modifiers::FrameOverridesRef::Empty,
                )?;
                let [lower, upper] = mesh.bounds;
                self.spatial_local_bounds_box(pose, lower, upper, camera)
            },
            Kind::Boolean => {
                let frame = Self::point_query_frame(
                    time_ms,
                    self.canvas_dimensions(),
                    crate::timeline::modifiers::FrameOverridesRef::Empty,
                );
                let batches =
                    self.evaluate_3d_boolean_batches(id, g, sample, [1.0; 4], 1.0, &frame);
                let mut lower = [f64::INFINITY; 3];
                let mut upper = [f64::NEG_INFINITY; 3];
                for batch in &batches {
                    let [b_lo, b_hi] = batch.mesh.bounds;
                    for axis in 0..3 {
                        lower[axis] = lower[axis].min(b_lo[axis]);
                        upper[axis] = upper[axis].max(b_hi[axis]);
                    }
                }
                if !lower[0].is_finite() || !upper[0].is_finite() {
                    return None;
                }
                self.spatial_local_bounds_box(pose, lower, upper, camera)
            },
            Kind::Plane => {
                let (half_w, half_h) = self.spatial_plane_half_size(id, g.mount(), time_ms);
                let corners = [
                    [-half_w, -half_h, 0.0],
                    [half_w, -half_h, 0.0],
                    [half_w, half_h, 0.0],
                    [-half_w, half_h, 0.0],
                ]
                .map(|point| add(pose.o, pose.vector(point)));
                self.spatial_corners_box(corners, camera)
            },
            Kind::Tube | Kind::HeightField => {
                // Swept strokes and height fields can extend beyond their
                // anchor; use the sampled radius as a conservative local box.
                let radius = f64::from(sample.radius).abs().max(0.01);
                let half = [radius, radius, radius];
                self.spatial_corners_box(box_corners(pose, half), camera)
            },
            _ => return None,
        };
        Some(SpatialActorBox {
            space,
            kind,
            model_min,
            model_max,
            camera_depth_min: depth_min,
            camera_depth_max: depth_max,
        })
    }

    fn spatial_plane_half_size(&self, id: EntityId, mount: &str, time_ms: u64) -> (f64, f64) {
        if mount == "camera" {
            return (0.0, 0.0);
        }
        let Some(parent) = self.world.hierarchy(id).parent else {
            return (0.0, 0.0);
        };
        let Some(parent_geometry) = self.world.geometry(parent).projection.as_ref() else {
            return (0.0, 0.0);
        };
        if !parent_geometry.kind().has_faces() {
            return (0.0, 0.0);
        }
        let Some(dimensions) = self
            .model_sample(parent, time_ms, crate::timeline::modifiers::FrameOverridesRef::Empty)
            .and_then(|sample| sample.face_owner(parent_geometry.kind()))
        else {
            return (0.0, 0.0);
        };
        let [width, height] = face_size(mount, dimensions.map(f64::from));
        (width * 0.5, height * 0.5)
    }

    fn spatial_local_bounds_box(
        &self,
        pose: Pose,
        lower: [f64; 3],
        upper: [f64; 3],
        camera: Camera,
    ) -> ([f64; 3], [f64; 3], f64, f64) {
        let corners: [V3; 8] = std::array::from_fn(|index| {
            let point = [0, 1, 2].map(|axis| {
                if index & (1 << axis) == 0 {
                    lower[axis]
                } else {
                    upper[axis]
                }
            });
            add(pose.o, pose.vector(point))
        });
        self.spatial_corners_box(corners, camera)
    }

    fn spatial_corners_box(
        &self,
        corners: impl IntoIterator<Item = V3>,
        camera: Camera,
    ) -> ([f64; 3], [f64; 3], f64, f64) {
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        let mut depth_min = f64::INFINITY;
        let mut depth_max = f64::NEG_INFINITY;
        for corner in corners {
            for axis in 0..3 {
                min[axis] = min[axis].min(corner[axis]);
                max[axis] = max[axis].max(corner[axis]);
            }
            let depth = dot(camera.eye, corner);
            depth_min = depth_min.min(depth);
            depth_max = depth_max.max(depth);
        }
        (min, max, depth_min, depth_max)
    }

    /// Report whether a `Space3D` actor qualifies for the GPU depth pass or
    /// falls back to the CPU reference rasterizer at `time_ms`.
    pub fn spatial_render_path(&self, label: &str, time_ms: u64) -> Option<SpatialRenderPathInfo> {
        let root = self.world.get_id(label)?;
        let settings = self.world.geometry(root).projection.as_ref()?;
        let space = settings.space()?;
        let viewport_bounds = space.viewport_size.as_ref().map(|track| {
            let [w, h] = track.evaluate(time_ms).map(f64::from);
            let local = kurbo::Rect::from_center_size(kurbo::Point::ORIGIN, (w, h));
            let empty = crate::timeline::modifiers::FrameOverridesRef::Empty;
            let frame = Self::point_query_frame(time_ms, self.canvas_dimensions(), empty);
            let world = self.actor_point_transform(root, &frame, false).0;
            let rect = world.transform_rect_bbox(local);
            [rect.x0, rect.y0, rect.x1, rect.y1]
        });
        let clip_viewport = space.clip_viewport;
        let mut fallback: Option<String> = None;
        let (inspect_root, hide_ids, owner_sections) = if let Some(src) = settings.space_source()
            && let (Some(owner), Some(target)) = (src.owner_space, src.source_target)
        {
            let owner_sec = self
                .world
                .geometry(owner)
                .projection
                .as_ref()
                .map_or(0, |p| usize::from(p.section().is_some()));
            (target, src.hide_ids.as_slice(), owner_sec)
        } else {
            (root, &[][..], 0)
        };
        let root_sections = usize::from(space.section.is_some()) + owner_sections;
        self.inspect_spatial_render_path(
            inspect_root,
            hide_ids,
            time_ms,
            1.,
            root_sections,
            &mut fallback,
        );
        Some(match fallback {
            Some(reason) => SpatialRenderPathInfo {
                render_path: "reference",
                fallback_reason: Some(reason),
                viewport_bounds,
                clip_viewport,
            },
            None => SpatialRenderPathInfo {
                render_path: "gpu",
                fallback_reason: None,
                viewport_bounds,
                clip_viewport,
            },
        })
    }

    fn inspect_spatial_render_path(
        &self,
        parent: EntityId,
        hide_ids: &[EntityId],
        time_ms: u64,
        parent_opacity: f32,
        parent_sections: usize,
        fallback: &mut Option<String>,
    ) {
        if fallback.is_some() {
            return;
        }
        for &id in &self.world.hierarchy(parent).children {
            if hide_ids.contains(&id) {
                continue;
            }
            let Some(g) = self.world.geometry(id).projection.as_ref() else {
                continue;
            };
            let tracks = self.world.style(id);
            let opacity = parent_opacity
                * tracks
                    .opacity
                    .as_ref()
                    .map_or(1., |track| track.evaluate(time_ms))
                    .clamp(0., 1.);
            if opacity <= 0. {
                continue;
            }
            let sections = parent_sections + usize::from(g.section().is_some());
            if sections > 4 {
                *fallback = Some("too_many_section_planes".into());
                return;
            }
            self.inspect_spatial_render_path(id, hide_ids, time_ms, opacity, sections, fallback);
            if fallback.is_some() {
                return;
            }
        }
    }
}
