//! Geometry queries for named points on an actor's layout box.

#[cfg(test)]
mod tests;
pub(crate) mod track;
use super::{EntityId, PositionBinding, SceneAnchor, SceneDimensions, Timeline, TrackAccessor};
use crate::primitives::RenderFrame;
use kurbo::{Affine, Point, Rect};

/// A read-only geometry member of an actor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ActorPoint {
    /// A named point on the transformed layout box.
    Bounds(SceneAnchor),
    /// The transformed local origin.
    Origin,
    /// The area centroid of a supported filled shape.
    Centroid,
}

#[derive(Clone, Copy)]
pub(crate) struct FixedActorPoint {
    position: Point,
    first_seen_ms: u64,
}

impl ActorPoint {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Bounds(anchor) => anchor.as_str(),
            Self::Origin => "origin",
            Self::Centroid => "centroid",
        }
    }
    pub(crate) fn named(name: &str) -> Option<Self> {
        match name {
            "origin" => Some(Self::Origin),
            "centroid" => Some(Self::Centroid),
            _ => SceneAnchor::from_str(name).map(Self::Bounds),
        }
    }

    pub(crate) fn in_box(self, bounds: Rect, origin: Point) -> Point {
        match self {
            Self::Origin => origin,
            Self::Centroid => bounds.center(),
            Self::Bounds(anchor) => {
                let center = bounds.center();
                let [x, y] = super::callout_geometry::bounds_anchor_point(
                    anchor,
                    [center.x as f32, center.y as f32],
                    [
                        (bounds.width() * 0.5) as f32,
                        (bounds.height() * 0.5) as f32,
                    ],
                );
                Point::new(f64::from(x), f64::from(y))
            },
        }
    }
}

impl Timeline {
    pub(crate) fn bind_declared_line_endpoints(
        &mut self,
        id: EntityId,
        properties: &[crate::ast::Property],
        env: &super::Environment,
        (start, end, easing): (u64, u64, super::Easing),
        diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
        subject: &str,
    ) {
        if matches!(
            self.world.caps(id).shape,
            Some(super::ShapeKind::Line | super::ShapeKind::Arrow)
        ) {
            for property in properties {
                self.write_line_endpoint(
                    id,
                    &property.name,
                    &property.value,
                    env,
                    start,
                    end,
                    easing,
                    diagnostics,
                    subject,
                );
            }
        }
    }

    pub(crate) fn write_line_endpoint(
        &mut self,
        id: EntityId,
        property: &str,
        expr: &crate::ast::Expr,
        env: &super::Environment,
        start: u64,
        end: u64,
        easing: super::Easing,
        diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
        subject: &str,
    ) -> bool {
        let from = match property {
            "from" | "line_from" => true,
            "to" | "line_to" => false,
            _ => return false,
        };
        let bound = self.world.shape(id).is_some_and(|shape| {
            if from {
                shape.from_anchor.is_some()
            } else {
                shape.to_anchor.is_some()
            }
        });
        let value = if bound {
            track::PointValue::parse(expr, env, diagnostics, subject)
        } else {
            track::PointValue::reference(expr, env)
        };
        if let Some(value) = value {
            std::sync::Arc::make_mut(&mut self.world)
                .ensure_shape(id)
                .write_endpoint(from, value, start, end, easing);
            return true;
        }
        bound
    }

    /// Read a folded point or sample the target's ancestor chain.
    pub(crate) fn actor_point(
        &self,
        id: EntityId,
        point: ActorPoint,
        frame: &RenderFrame<'_>,
        projected: bool,
    ) -> Option<Point> {
        if self.world.caps(id).spatial == animatix_core::spatial::SpatialRole::Anchor {
            if !matches!(point, ActorPoint::Origin | ActorPoint::Bounds(SceneAnchor::Center))
                || !self.actor_point_is_available(id, frame.time_ms)
            {
                return None;
            }
            if self.enclosing_model(id).is_some() {
                return self.projected_model_origin(id, frame, projected);
            }
            let (transform, _) = self.actor_point_transform(id, frame, projected);
            return Some(transform * Point::ORIGIN);
        }
        if matches!(point, ActorPoint::Origin | ActorPoint::Bounds(SceneAnchor::Center))
            && self.has_perspective_parent(id, frame.time_ms, frame.overrides)
        {
            return self
                .actor_point_is_available(id, frame.time_ms)
                .then(|| self.projected_model_origin(id, frame, projected))
                .flatten();
        }
        if frame.overrides.is_empty()
            && !(projected && self.is_camera_used())
            && let Some(fixed) = self.fixed_actor_point(id, point)
        {
            return (fixed.first_seen_ms <= frame.time_ms).then_some(fixed.position);
        }
        self.actor_point_is_available(id, frame.time_ms)
            .then(|| self.sample_actor_point(id, point, frame, projected))
    }

    /// Fold geometry only when every ancestor is constant and independent of viewport size.
    pub(crate) fn prime_actor_points(
        &self,
        points: impl IntoIterator<Item = (EntityId, ActorPoint)>,
    ) {
        if !self.is_camera_used() {
            for (id, point) in points {
                self.fixed_actor_point(id, point);
            }
        }
    }

    fn fixed_actor_point(&self, id: EntityId, point: ActorPoint) -> Option<FixedActorPoint> {
        if self.has_dynamic_layout_ancestor(id) {
            return None;
        }
        let key = (id, point);
        if let Some(cached) = self.eval_caches.fixed_actor_points.borrow().get(&key) {
            return *cached;
        }
        let mut node = id;
        let fixed = loop {
            if !self.is_transform_static(node)
                || self.world.geometry(node).position_binding.get(0, PositionBinding::Absolute)
                    != PositionBinding::Absolute
            {
                break None;
            }
            let Some(parent) = self.world.hierarchy(node).parent else {
                let overrides = crate::timeline::modifiers::FrameOverridesRef::Empty;
                let frame = Self::point_query_frame(0, SceneDimensions::default(), overrides);
                break Some(FixedActorPoint {
                    position: self.sample_actor_point(id, point, &frame, false),
                    first_seen_ms: self.world.first_seen(id),
                });
            };
            node = parent;
        };
        self.eval_caches.fixed_actor_points.borrow_mut().insert(key, fixed);
        fixed
    }

    fn actor_point_is_available(&self, id: EntityId, time_ms: u64) -> bool {
        self.world.exists(id) && self.world.first_seen(id) <= time_ms
    }

    fn sample_actor_point(
        &self,
        id: EntityId,
        point: ActorPoint,
        frame: &RenderFrame<'_>,
        projected: bool,
    ) -> Point {
        let (transform, half_size) = self.actor_point_transform(id, frame, projected);
        let origin = transform * Point::ORIGIN;
        match point {
            ActorPoint::Origin => return origin,
            ActorPoint::Centroid => {
                if let Some(centroid) = self.local_area_centroid(id, frame.time_ms) {
                    return transform * centroid;
                }
            },
            ActorPoint::Bounds(_) => {},
        }
        let bounds = self.actor_point_bounds(id, frame, projected, &transform, half_size);
        point.in_box(bounds, origin)
    }

    pub(crate) fn actor_point_geometry(
        &self,
        id: EntityId,
        frame: &RenderFrame<'_>,
        projected: bool,
    ) -> Option<(Rect, Point)> {
        if !self.actor_point_is_available(id, frame.time_ms) {
            return None;
        }
        let (transform, half_size) = self.actor_point_transform(id, frame, projected);
        let bounds = self.actor_point_bounds(id, frame, projected, &transform, half_size);
        Some((bounds, transform * Point::ORIGIN))
    }

    fn actor_point_bounds(
        &self,
        id: EntityId,
        frame: &RenderFrame,
        projected: bool,
        transform: &Affine,
        half_size: [f32; 2],
    ) -> Rect {
        let time_ms = frame.time_ms;
        if let Some(b) = self.spatial_bounds(id, time_ms, *transform, frame.overrides) {
            return b;
        }
        let [w, h] = half_size.map(f64::from);
        let layout_box = Rect::new(-w, -h, w, h);
        let local = self.point_local_bounds(id, time_ms).unwrap_or_else(|| {
            let (shift_x, shift_y) = self.world.text(id).map_or((0.0, 0.0), |text| {
                let anchor = text.text_anchor.get(time_ms, "center".into());
                let sx = match anchor.as_str() {
                    "left" | "baseline_left" => w,
                    "right" | "baseline_right" => -w,
                    _ => 0.0,
                };
                let sy = match anchor.as_str() {
                    "baseline" | "baseline_left" | "baseline_right" => {
                        -f64::from(text.baseline_get(time_ms))
                    },
                    _ => 0.0,
                };
                (sx, sy)
            });
            layout_box + kurbo::Vec2::new(shift_x, shift_y)
        });
        self.projected_plane_bounds(id, frame, projected, local)
            .unwrap_or_else(|| super::scene_eval::transform_rect_bbox(transform, local))
    }

    fn point_local_bounds(&self, id: EntityId, time_ms: u64) -> Option<Rect> {
        use super::ShapeKind;
        let shape = self.world.shape(id)?;
        match self.world.caps(id).shape? {
            ShapeKind::Path | ShapeKind::Polygon => {
                let paths = shape.evaluate_vector_paths(
                    self.world.style(id),
                    time_ms,
                    self.world.shape_epoch(),
                );
                super::scene_eval::node_local_bounds(&paths, &[], &[], None)
            },
            _ => None,
        }
    }

    fn local_area_centroid(&self, id: EntityId, time_ms: u64) -> Option<Point> {
        use super::ShapeKind;
        match self.world.caps(id).shape? {
            ShapeKind::Rect | ShapeKind::Ellipse => Some(Point::ORIGIN),
            ShapeKind::Polygon => {
                let shape = self.world.shape(id)?;
                let points = shape.points.as_deref()?;
                let keys = points.keyframes.as_slice();
                if keys.len() < 2 {
                    let epoch = self.world.shape_epoch();
                    if let Some((cached_epoch, centroid)) = shape.polygon_centroid_memo.get()
                        && cached_epoch == epoch
                    {
                        return centroid;
                    }
                    let points = keys.first().map_or(&points.default_value, |key| &key.payload.0);
                    let centroid = polygon_centroid(points);
                    shape.polygon_centroid_memo.set(Some((epoch, centroid)));
                    return centroid;
                }
                polygon_centroid(&points.evaluate(time_ms))
            },
            _ => None, // Unsupported fill geometry uses its layout-box center.
        }
    }

    pub(crate) fn actor_point_transform(
        &self,
        id: EntityId,
        frame: &RenderFrame<'_>,
        projected: bool,
    ) -> (Affine, [f32; 2]) {
        let (pose, _) = self.actor_point_pose(id, frame, projected);
        (pose.local_transform, pose.half_size)
    }

    pub(crate) fn actor_point_pose(
        &self,
        id: EntityId,
        frame: &RenderFrame<'_>,
        projected: bool,
    ) -> (super::scene_eval::NodeTransform, Affine) {
        self.actor_point_pose_relative(id, frame, projected, None)
    }

    pub(super) fn actor_point_pose_relative(
        &self,
        id: EntityId,
        frame: &RenderFrame<'_>,
        projected: bool,
        ancestor: Option<EntityId>,
    ) -> (super::scene_eval::NodeTransform, Affine) {
        let parent = self.world.hierarchy(id).parent;
        let (parent_transform, parent_opacity, position) = if let Some(parent) = parent {
            let position = self
                .is_dynamic_layout_container(parent)
                .then(|| {
                    self.compute_animated_layout_with_overrides(
                        parent,
                        frame.time_ms,
                        frame.overrides,
                    )
                })
                .and_then(|positions| positions.get_by_id(id).copied());
            if ancestor == Some(parent) {
                (Affine::IDENTITY, 1., position)
            } else {
                let (pose, _) = self.actor_point_pose_relative(parent, frame, projected, ancestor);
                (pose.local_transform, pose.opacity, position)
            }
        } else if projected && self.is_camera_used() {
            let camera = self.camera.sample(
                frame.time_ms,
                frame.scene_dimensions,
                frame.overrides.get(&self.world, super::camera::CAMERA_TARGET),
            );
            (self.root_camera_affine(id, camera), 1.0, None)
        } else {
            (Affine::IDENTITY, 1.0, None)
        };
        let transform = self.evaluate_node_transform(
            id,
            frame.time_ms,
            parent_opacity,
            parent_transform,
            frame.scene_dimensions,
            position,
            frame.overrides,
        );
        (transform, parent_transform)
    }

    pub(crate) fn camera_weight(&self, mut id: EntityId) -> f64 {
        while let Some(parent) = self.world.hierarchy(id).parent {
            id = parent;
        }
        let meta = self.world.meta(id);
        if meta.camera_follow {
            f64::from(meta.parallax)
        } else {
            0.0
        }
    }

    pub(crate) fn root_camera_affine(
        &self,
        id: EntityId,
        camera: super::camera::CameraFrame,
    ) -> Affine {
        if self.is_camera_exempt_present() {
            camera.for_layer(self.camera_weight(id))
        } else {
            camera.full
        }
    }

    pub(crate) fn point_query_frame<'a>(
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'a>,
    ) -> RenderFrame<'a> {
        RenderFrame {
            paint_omissions: &[],
            time_ms,
            scene_dimensions,
            overrides,
            frame_env: None,
            debug_options: Default::default(),
        }
    }
}

fn polygon_centroid(points: &[[f32; 2]]) -> Option<Point> {
    let mut area_twice = 0.0;
    let mut first_moment = kurbo::Vec2::ZERO;
    let mut previous = points.last()?.map(f64::from);
    for current in points.iter().map(|point| point.map(f64::from)) {
        let cross = previous[0] * current[1] - current[0] * previous[1];
        area_twice += cross;
        first_moment +=
            kurbo::Vec2::new(previous[0] + current[0], previous[1] + current[1]) * cross;
        previous = current;
    }
    if !area_twice.is_finite() || area_twice.abs() <= f64::EPSILON {
        return None;
    }
    Some(Point::ORIGIN + first_moment / (3.0 * area_twice))
}
