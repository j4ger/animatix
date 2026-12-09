//! Frame-time position and bounds resolution for declarative relative layout.

use std::cell::RefCell;

use kurbo::{Affine, Point, Rect, Vec2};

use crate::timeline::modifier_runtime::ir::ModifierOverrides;
use crate::timeline::position::resolve_bound_position;
use crate::timeline::property_engine::effective_half_size_resolved;
use crate::timeline::property_registry::transform_property_reads;
use crate::timeline::property_track::{Interpolate, TrackAccessor, apply_easing};
use crate::timeline::scene_eval::{node_local_bounds, transform_rect_bbox};
use crate::timeline::taffy_layout::SizeSpec;
use crate::timeline::{
    DEFAULT_LAYOUT_HALF_SIZE, EntityId, PositionBinding, RelativeEdge, SceneDimensions, ShapeKind,
    Timeline,
};

thread_local! {
    static RELATIVE_VISITED: RefCell<Vec<EntityId>> = const { RefCell::new(Vec::new()) };
}

struct VisitedGuard;

impl VisitedGuard {
    fn try_enter(id: EntityId) -> Option<Self> {
        RELATIVE_VISITED.with(|stack| {
            let mut stack = stack.borrow_mut();
            if stack.contains(&id) {
                return None;
            }
            stack.push(id);
            Some(Self)
        })
    }
}

impl Drop for VisitedGuard {
    fn drop(&mut self) {
        RELATIVE_VISITED.with(|stack| {
            stack.borrow_mut().pop();
        });
    }
}

fn is_visited(id: EntityId) -> bool {
    RELATIVE_VISITED.with(|stack| stack.borrow().contains(&id))
}

fn linear_part(affine: Affine) -> Affine {
    let [a, b, c, d, _, _] = affine.as_coeffs();
    Affine::new([a, b, c, d, 0.0, 0.0])
}

impl Timeline {
    /// True if `id` uses `PositionBinding::RelativeTo` anywhere on its binding track.
    pub(crate) fn has_relative_position_binding(&self, id: EntityId) -> bool {
        self.world.geometry(id).position_binding.as_ref().is_some_and(|track| {
            matches!(track.default_value, PositionBinding::RelativeTo { .. })
                || track
                    .keyframes
                    .values()
                    .any(|(binding, _)| matches!(binding, PositionBinding::RelativeTo { .. }))
        })
    }

    /// Resolve `id`'s local position from its `position_binding` track, smoothly
    /// interpolating world-resolved positions when tweening across distinct
    /// relative bindings.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn resolve_entity_position(
        &self,
        id: EntityId,
        base_position: [f32; 2],
        time_ms: u64,
        parent_transform: Affine,
        own_linear: Affine,
        scene_dimensions: SceneDimensions,
        overrides: Option<&ModifierOverrides>,
    ) -> [f32; 2] {
        // Per docs/spec.md §"Scene Camera", root actors receive `root_camera_affine` as
        // `parent_transform`, which composes outside the root and must not be inverted
        // out of scene-space position bindings.
        let binding_parent = if self.world.is_root(id) {
            Affine::IDENTITY
        } else {
            parent_transform
        };
        let track = self.world.geometry(id).position_binding.as_ref();
        if let Some(track) = track
            && let Some((_, start_b, end_b, progress, easing)) =
                track.interpolation_segment(time_ms)
            && progress > 0.0
            && progress < 1.0
            && (matches!(start_b, PositionBinding::RelativeTo { .. })
                || matches!(end_b, PositionBinding::RelativeTo { .. }))
        {
            let eased = apply_easing(progress, *easing);
            if let (
                PositionBinding::RelativeTo {
                    target: t0,
                    edge: e0,
                    gap: g0,
                    offset: o0,
                },
                PositionBinding::RelativeTo {
                    target: t1,
                    edge: e1,
                    gap: g1,
                    offset: o1,
                },
            ) = (*start_b, *end_b)
                && t0 == t1
                && e0 == e1
            {
                let binding = PositionBinding::RelativeTo {
                    target: t0,
                    edge: e0,
                    gap: g0.interpolate(&g1, eased),
                    offset: o0.interpolate(&o1, eased),
                };
                return self.resolve_single_position_binding(
                    id,
                    binding,
                    base_position,
                    time_ms,
                    binding_parent,
                    own_linear,
                    scene_dimensions,
                    overrides,
                );
            }
            let p0 = self.resolve_single_position_binding(
                id,
                *start_b,
                base_position,
                time_ms,
                binding_parent,
                own_linear,
                scene_dimensions,
                overrides,
            );
            let p1 = self.resolve_single_position_binding(
                id,
                *end_b,
                base_position,
                time_ms,
                binding_parent,
                own_linear,
                scene_dimensions,
                overrides,
            );
            return p0.interpolate(&p1, eased);
        }

        let binding = track.map(|t| t.evaluate_copy(time_ms)).unwrap_or(PositionBinding::Absolute);
        self.resolve_single_position_binding(
            id,
            binding,
            base_position,
            time_ms,
            binding_parent,
            own_linear,
            scene_dimensions,
            overrides,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_single_position_binding(
        &self,
        id: EntityId,
        binding: PositionBinding,
        base_position: [f32; 2],
        time_ms: u64,
        parent_transform: Affine,
        own_linear: Affine,
        scene_dimensions: SceneDimensions,
        overrides: Option<&ModifierOverrides>,
    ) -> [f32; 2] {
        match binding {
            PositionBinding::RelativeTo {
                target,
                edge,
                gap,
                offset,
            } => self.resolve_relative_binding(
                id,
                target,
                edge,
                gap,
                offset,
                time_ms,
                parent_transform,
                own_linear,
                scene_dimensions,
                overrides,
            ),
            other => resolve_bound_position(
                other,
                base_position,
                parent_transform,
                self.parent_percent_basis(id, time_ms),
                scene_dimensions,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_relative_binding(
        &self,
        id: EntityId,
        target: EntityId,
        edge: RelativeEdge,
        gap: f32,
        offset: [f32; 2],
        time_ms: u64,
        parent_transform: Affine,
        own_linear: Affine,
        scene_dimensions: SceneDimensions,
        overrides: Option<&ModifierOverrides>,
    ) -> [f32; 2] {
        if target == id || !self.world.exists(target) {
            return [0.0, 0.0];
        }
        let Some(_guard) = VisitedGuard::try_enter(id) else {
            return [0.0, 0.0];
        };
        if is_visited(target) {
            return [0.0, 0.0];
        }

        let Some(target_bounds) =
            self.actor_relative_world_bounds(target, time_ms, scene_dimensions, overrides)
        else {
            return [0.0, 0.0];
        };
        let combined_linear = linear_part(parent_transform) * own_linear;
        let own_bounds = self.entity_world_bounds_at_transform(
            id,
            combined_linear,
            time_ms,
            scene_dimensions,
            overrides,
        );

        let gap = f64::from(gap);
        let ox = f64::from(offset[0]);
        let oy = f64::from(offset[1]);
        let target_center = target_bounds.center();
        let own_center = own_bounds.center();

        let world_origin = match edge {
            RelativeEdge::Above => Point::new(
                target_center.x - own_center.x + ox,
                target_bounds.y0 - gap - own_bounds.y1 + oy,
            ),
            RelativeEdge::Below => Point::new(
                target_center.x - own_center.x + ox,
                target_bounds.y1 + gap - own_bounds.y0 + oy,
            ),
            RelativeEdge::LeftOf => Point::new(
                target_bounds.x0 - gap - own_bounds.x1 + ox,
                target_center.y - own_center.y + oy,
            ),
            RelativeEdge::RightOf => Point::new(
                target_bounds.x1 + gap - own_bounds.x0 + ox,
                target_center.y - own_center.y + oy,
            ),
        };

        if parent_transform.determinant().abs() <= 1e-12 {
            return [0.0, 0.0];
        }
        let local_point = parent_transform.inverse() * world_origin;
        [local_point.x as f32, local_point.y as f32]
    }

    /// World-space AABB for a target actor (pre-camera scene space).
    fn actor_relative_world_bounds(
        &self,
        target: EntityId,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: Option<&ModifierOverrides>,
    ) -> Option<Rect> {
        let _guard = VisitedGuard::try_enter(target)?;
        let empty = ModifierOverrides::default();
        let ov = overrides.unwrap_or(&empty);
        let frame = Self::point_query_frame(time_ms, scene_dimensions, ov);
        let (pose, _) = self.actor_point_pose(target, &frame, false);
        Some(self.entity_world_bounds_at_transform(
            target,
            pose.local_transform,
            time_ms,
            scene_dimensions,
            overrides,
        ))
    }

    fn entity_world_bounds_at_transform(
        &self,
        id: EntityId,
        world_transform: Affine,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: Option<&ModifierOverrides>,
    ) -> Rect {
        if let Some(bounds) = self.spatial_bounds(id, time_ms, world_transform, overrides) {
            return bounds;
        }
        let is_composite =
            self.world.container_layout.contains(id) || self.world.caps(id).is_group_like();
        if is_composite {
            let children = &self.world.hierarchy(id).children;
            if !children.is_empty() {
                let layout_positions = (self.dynamic_layout
                    && self.world.container_layout.contains(id))
                .then(|| self.compute_animated_layout(id, time_ms));
                let mut union: Option<Rect> = None;
                for &child in children {
                    if is_visited(child) || !self.world.meta(child).visible {
                        continue;
                    }
                    let child_layout =
                        layout_positions.as_ref().and_then(|pos| pos.get_by_id(child).copied());
                    let child_pose = self.evaluate_node_transform(
                        child,
                        time_ms,
                        1.0,
                        world_transform,
                        scene_dimensions,
                        child_layout,
                        overrides,
                    );
                    let child_rect = self.entity_world_bounds_at_transform(
                        child,
                        child_pose.local_transform,
                        time_ms,
                        scene_dimensions,
                        overrides,
                    );
                    union = Some(match union {
                        Some(acc) => acc.union(child_rect),
                        None => child_rect,
                    });
                }
                if let Some(child_union) = union {
                    return self.apply_container_box_adjustments(id, world_transform, child_union);
                }
            }
        }
        let local = self.relative_leaf_local_bounds(id, time_ms, overrides);
        transform_rect_bbox(&world_transform, local)
    }

    fn apply_container_box_adjustments(
        &self,
        id: EntityId,
        world_transform: Affine,
        mut bounds: Rect,
    ) -> Rect {
        if world_transform.determinant().abs() <= 1e-12 {
            return bounds;
        }
        if let Some(meta) = self.world.container_layout.get(id) {
            let [l, t, r, b] = meta.padding;
            if l != 0.0 || t != 0.0 || r != 0.0 || b != 0.0 {
                // Transform the local padded box back into world space cleanly.
                let inv = world_transform.inverse();
                let local = transform_rect_bbox(&inv, bounds);
                let padded = Rect::new(
                    local.x0 - f64::from(l),
                    local.y0 - f64::from(t),
                    local.x1 + f64::from(r),
                    local.y1 + f64::from(b),
                );
                bounds = transform_rect_bbox(&world_transform, padded);
            }
        }
        if let Some(spec) = self.world.geometry(id).size_spec
            && (matches!(spec.width, SizeSpec::Fixed(_))
                || matches!(spec.height, SizeSpec::Fixed(_)))
        {
            let inv = world_transform.inverse();
            let local = transform_rect_bbox(&inv, bounds);
            let (x0, x1) = match spec.width {
                SizeSpec::Fixed(w) => (-f64::from(w) * 0.5, f64::from(w) * 0.5),
                _ => (local.x0, local.x1),
            };
            let (y0, y1) = match spec.height {
                SizeSpec::Fixed(h) => (-f64::from(h) * 0.5, f64::from(h) * 0.5),
                _ => (local.y0, local.y1),
            };
            bounds = transform_rect_bbox(&world_transform, Rect::new(x0, y0, x1, y1));
        }
        bounds
    }

    fn relative_leaf_local_bounds(
        &self,
        id: EntityId,
        time_ms: u64,
        overrides: Option<&ModifierOverrides>,
    ) -> Rect {
        if let Some(shape) = self.world.shape(id)
            && matches!(
                self.world.caps(id).shape,
                Some(ShapeKind::Path | ShapeKind::Polygon | ShapeKind::Line | ShapeKind::Arrow)
            )
        {
            let paths = shape.evaluate_vector_paths(
                self.world.style(id),
                time_ms,
                self.world.shape_epoch(),
            );
            if let Some(bounds) = node_local_bounds(&paths, &[], &[], None) {
                return bounds;
            }
        }

        let geometry = self.world.geometry(id);
        let node_overrides = overrides
            .filter(|m| !m.is_empty())
            .and_then(|m| self.world.label(id).and_then(|l| m.get(l)));
        let half_size = if geometry.size.is_none()
            && node_overrides.is_none()
            && let Some(layout_half) = geometry.layout_size_get(time_ms)
        {
            layout_half
        } else {
            let reads = transform_property_reads();
            let fields = self.world.fields(id);
            effective_half_size_resolved(
                fields.as_ref(),
                self.world.actor_type(id),
                node_overrides,
                time_ms,
                reads.size,
                DEFAULT_LAYOUT_HALF_SIZE,
            )
        };
        let [w, h] = half_size.map(f64::from);
        let shift = self.world.text(id).map_or(0.0, |text| {
            match text.text_anchor.get(time_ms, "center".into()).as_str() {
                "left" => w,
                "right" => -w,
                _ => 0.0,
            }
        });
        Rect::new(-w, -h, w, h) + Vec2::new(shift, 0.0)
    }
}
