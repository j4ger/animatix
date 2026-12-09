//! Model-space bounds and canvas coordinates for actor queries.
use super::*;

impl Timeline {
    pub(in crate::timeline) fn enclosing_model(
        &self,
        mut id: EntityId,
    ) -> Option<(EntityId, EntityId)> {
        let mut plane = None;
        loop {
            if let Some(g) = &self.world.geometry(id).projection {
                if g.kind == Kind::Plane {
                    plane = Some(id);
                }
                if g.kind == Kind::Space {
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
        let overrides = Some(frame.overrides);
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
        overrides: &ModifierOverrides,
    ) -> bool {
        if !self.uses_spatial_raster() {
            return false;
        }
        let Some((space, _)) = self.enclosing_model(id) else {
            return false;
        };
        if !overrides.is_empty()
            && let Some(props) = self.world.label(space).and_then(|label| overrides.get(label))
        {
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
            .and_then(|geometry| geometry.inverse_distance.as_ref())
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
        let (camera, pose, _) = self.model_pose_at(plane, frame.time_ms, Some(frame.overrides))?;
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
        overrides: Option<&ModifierOverrides>,
    ) -> Option<kurbo::Rect> {
        let g = self.world.geometry(id).projection.as_ref()?;
        let (cam, pose, _) = self.model_pose_at(id, t, overrides)?;
        let s = self.model_sample(id, t, overrides)?;
        if cam.is_perspective() {
            let [x, y] = cam.project(pose.o).unwrap_or([0.; 2]);
            let relative = world * Affine::translate((-x, -y));
            return render::perspective_bounds(g.kind, s, pose, cam, relative);
        }
        let [a, b, c, d, x, y] = world.as_coeffs();
        let extent = |v: V3| match g.kind {
            Kind::Sphere => Some(f64::from(s.radius) * math::dot(v, v).sqrt()),
            Kind::Cylinder => {
                Some(cylinder_extent(pose, f64::from(s.radius), f64::from(s.height) * 0.5, v))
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
        overrides: Option<&ModifierOverrides>,
    ) -> Option<Affine> {
        let g = self.world.geometry(id).projection.as_ref()?;
        if g.kind == Kind::Space {
            return None;
        }
        let (cam, mut pose, parent) = self.model_pose_at(id, t, overrides)?;
        if cam.is_perspective() {
            let projected_parent = cam.project(parent.o).unwrap_or([0.; 2]);
            if g.kind == Kind::Plane {
                return Some(
                    Affine::translate((-projected_parent[0], -projected_parent[1]))
                        * cam.affine(pose),
                );
            }
            let [x, y] = cam.project(pose.o).unwrap_or([0.; 2]);
            return Some(Affine::translate((x - projected_parent[0], y - projected_parent[1])));
        }
        pose.o = sub(pose.o, parent.o);
        if g.kind == Kind::Plane {
            Some(cam.affine(pose))
        } else {
            let [x, y] = cam.project(pose.o)?;
            Some(Affine::translate((x, y)))
        }
    }
}
