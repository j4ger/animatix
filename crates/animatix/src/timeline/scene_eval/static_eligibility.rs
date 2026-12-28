//! Subtree static-run, shell-unwrapping, covariance, and frustum-culling predicates.

use super::frame_render::span_segment_hash;
use super::*;
use crate::timeline::PositionBinding;

impl Timeline {
    /// Whether every node in the subtree is active from `t = 0` (`first_seen_ms == 0`).
    ///
    /// A static subtree containing a node declared after `#0s` is blank or partial
    /// before its `first_seen_ms`, so caching its `t = 0` encoding under a
    /// time-independent key would poison later frames.
    pub(super) fn subtree_active_from_origin(&self, id: EntityId) -> bool {
        if !self.world.exists(id) {
            return true;
        }
        if self.world.meta(id).first_seen_ms != 0 {
            return false;
        }
        self.world
            .hierarchy(id)
            .children
            .iter()
            .all(|&child| self.subtree_active_from_origin(child))
    }

    /// Whether every node in `id`'s subtree has already appeared by `time_ms` (`first_seen_ms <= time_ms`).
    pub(super) fn subtree_all_active_by(&self, id: EntityId, time_ms: u64) -> bool {
        if !self.world.exists(id) {
            return true;
        }
        if self.world.meta(id).first_seen_ms > time_ms {
            return false;
        }
        self.world
            .hierarchy(id)
            .children
            .iter()
            .all(|&child| self.subtree_all_active_by(child, time_ms))
    }

    /// Whether the subtree can reach the backend (content or backdrop filters). Such
    /// encodings are not self-contained when effects use pending composites.
    pub(super) fn subtree_has_effect_scope(&self, id: EntityId) -> bool {
        if !self.world.exists(id) {
            return false;
        }
        if self.world.caps(id).is_effect_scope() {
            return true;
        }
        self.world
            .hierarchy(id)
            .children
            .iter()
            .any(|&child| self.subtree_has_effect_scope(child))
    }
}

impl Timeline {
    /// Whether `id` is an unisolated generic container shell whose own transform and own
    /// paint (if any) are time-invariant from `t = 0`, emitting no `Push`/`Pop` wrapper
    /// around its children so leading/trailing static child runs can extend root `StaticSpanHint`s.
    pub(super) fn is_unisolated_static_shell_node(&self, id: EntityId, time_ms: u64) -> bool {
        if !self.world.exists(id) || self.world.hierarchy(id).children.is_empty() {
            return false;
        }
        let meta = self.world.meta(id);
        if meta.first_seen_ms != 0 || !meta.visible {
            return false;
        }
        let caps = self.world.caps(id);
        if caps.child_processing != animatix_core::caps::ChildProcessingKind::Generic
            || caps.plot_geometry
            || caps.is_effect_scope()
        {
            return false;
        }
        let geom = self.world.geometry(id);
        if geom.isolate_opacity || geom.projection.as_ref().is_some_and(|g| g.is_space()) {
            return false;
        }
        if self.world.spatial_role(id) == animatix_core::spatial::SpatialRole::Boolean
            || self.world.effects(id).is_some()
            || self.track_blend_mode(id, time_ms).is_some()
            || self.world.style(id).extras().is_some_and(|e| e.blend.is_some())
            || self.world.coordinate_frame.contains(id)
        {
            return false;
        }
        self.node_own_is_static(id)
    }

    /// Evaluate an unisolated static-shell container node while keeping `root_span_state`
    /// open so its leading and trailing static child runs propagate into root `StaticSpanHint`s.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn evaluate_static_shell_node(
        &self,
        node_id: EntityId,
        parent_transform: kurbo::Affine,
        parent_opacity: f32,
        layout_positions: &crate::timeline::layout::LayoutPositions,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        let before_shell = out.scene.draws().len();
        let (global_transform, global_opacity) = self.render_actor_node_by_id(
            node_id,
            parent_transform,
            parent_opacity,
            layout_positions,
            allow_pending_composites,
            frame,
            out,
        );
        let after_shell = out.scene.draws().len();
        if after_shell > before_shell {
            let seg_hash = span_segment_hash(
                Some(node_id),
                usize::MAX,
                1,
                u64::from(node_id.0),
                0,
                crate::timeline::caches::norm_f32_bits(global_opacity),
                (global_transform != kurbo::Affine::IDENTITY)
                    .then(|| crate::timeline::caches::affine_bits_norm(global_transform)),
            );
            self.eval_caches.record_root_span_segment(
                before_shell,
                after_shell,
                seg_hash,
                self.eval_caches.active_root_camera_identity(),
            );
        }
        self.render_node_children_by_id(
            node_id,
            global_transform,
            global_opacity,
            allow_pending_composites,
            frame,
            out,
        );
    }

    pub(super) fn is_ancestor_opacity_static(&self, node_id: EntityId) -> bool {
        let mut cursor = Some(node_id);
        let max_steps = self.world.tracks.len().max(1);
        let mut steps = 0usize;
        while let Some(id) = cursor {
            steps += 1;
            if steps > max_steps || !self.world.exists(id) {
                return false;
            }
            if self.world.label(id).is_some_and(|l| self.is_targeted_by_modifier(l)) {
                return false;
            }
            if self
                .world
                .style(id)
                .opacity
                .as_ref()
                .is_some_and(|track| track.keyframes.len() > 1)
            {
                return false;
            }
            if self.world.geometry(id).isolate_opacity {
                break;
            }
            cursor = self.world.hierarchy(id).parent;
        }
        true
    }

    pub(super) fn is_ancestor_transform_static(&self, node_id: EntityId) -> bool {
        let mut cursor = Some(node_id);
        let max_steps = self.world.tracks.len().max(1);
        let mut steps = 0usize;
        while let Some(id) = cursor {
            steps += 1;
            if steps > max_steps || !self.world.exists(id) {
                return false;
            }
            if !self.is_transform_static(id)
                || self.world.label(id).is_some_and(|l| self.is_targeted_by_modifier(l))
            {
                return false;
            }
            let parent = self.world.hierarchy(id).parent;
            if let Some(pid) = parent
                && self.is_dynamic_layout_container(pid)
            {
                return false;
            }
            cursor = parent;
        }
        true
    }

    /// Whether `id`'s static subtree can be recorded in container-local coordinates
    /// (`parent_transform = Affine::IDENTITY`) and replayed via `Scene::append(..., Some(outer))`.
    pub(super) fn subtree_is_parent_covariant(
        &self,
        id: EntityId,
        parent_size_is_static: bool,
    ) -> bool {
        if !self.world.exists(id) {
            return true;
        }
        let geom = self.world.geometry(id);
        if geom.isolate_opacity
            || geom.projection.as_ref().is_some_and(|g| g.is_space())
            || self.world.snapshots.contains(id)
            || self.world.style(id).extras().is_some_and(|e| e.blend.is_some())
        {
            return false;
        }
        if let Some(track) = geom.position_binding.as_ref() {
            match track.evaluate_copy(0) {
                PositionBinding::Absolute | PositionBinding::ContainerPercent { .. } => {},
                PositionBinding::ScenePercent { .. } | PositionBinding::AxisPercent { .. } => {
                    let basis = self.parent_percent_basis(id, 0);
                    if !parent_size_is_static || basis[0].is_none() || basis[1].is_none() {
                        return false;
                    }
                },
                PositionBinding::SceneAnchor { .. }
                | PositionBinding::ContainerDefault { .. }
                | PositionBinding::RelativeTo { .. } => return false,
            }
        }
        self.world
            .hierarchy(id)
            .children
            .iter()
            .all(|&child| self.subtree_is_parent_covariant(child, true))
    }

    pub(super) fn subtree_is_frustum_cullable(&self, id: EntityId) -> bool {
        let caps = self.world.caps(id);
        if matches!(
            caps.shape,
            Some(crate::timeline::ShapeKind::Line | crate::timeline::ShapeKind::Arrow)
        ) || caps.is_plot_curve()
            || self.world.snapshots.contains(id)
            || self.world.geometry(id).projection.is_some()
        {
            return false;
        }
        self.world
            .hierarchy(id)
            .children
            .iter()
            .all(|&c| self.subtree_is_frustum_cullable(c))
    }

    /// When a static child inside a dynamic layout container is positioned purely
    /// via `layout_positions`, returns the translation delta `(lx - authored.x, ly - authored.y)`
    /// needed to replay a layout-independent local-space `StaticRunEntry` at its
    /// current frame slot.
    pub(super) fn layout_local_replay_delta(
        &self,
        cid: EntityId,
        layout_positions: &crate::timeline::layout::LayoutPositions,
        time_ms: u64,
    ) -> Option<kurbo::Vec2> {
        let &[lx, ly] = layout_positions.get_by_id(cid)?;
        let geo = self.world.geometry(cid);
        if geo.placement_mode.get(time_ms, crate::timeline::PlacementMode::LayoutManaged)
            != crate::timeline::PlacementMode::LayoutManaged
        {
            return None;
        }
        if geo.position_binding.is_some()
            && !matches!(
                geo.position_binding.get(time_ms, PositionBinding::Absolute),
                PositionBinding::Absolute
            )
        {
            return None;
        }
        let authored = geo.position.get(time_ms, [0.0, 0.0]);
        Some(kurbo::Vec2::new(f64::from(lx - authored[0]), f64::from(ly - authored[1])))
    }

    #[inline]
    pub(super) fn is_expensive_static_child(&self, id: EntityId) -> bool {
        !self.world.hierarchy(id).children.is_empty()
            || self.world.caps(id).text.is_some()
            || self.world.svg_payload(id).is_some()
            || self.world.spatial_role(id) == animatix_core::spatial::SpatialRole::Boolean
    }
}
