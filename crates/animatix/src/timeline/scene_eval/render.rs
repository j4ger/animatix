//! Node rendering and child recursion.

use super::*;

/// Full-surface fallback when a tight clip cannot be proven correct.
#[inline]
fn unbounded_blend_layer_rect() -> kurbo::Rect {
    kurbo::Rect::new(-1.0e9, -1.0e9, 1.0e9, 1.0e9)
}

/// Whether a rect is usable as a clip: all coordinates finite and positive
/// area. Non-finite or degenerate bounds must never reach `push_layer`.
#[inline]
fn blend_rect_usable(r: kurbo::Rect) -> bool {
    r.x0.is_finite()
        && r.y0.is_finite()
        && r.x1.is_finite()
        && r.y1.is_finite()
        && r.width() > 0.0
        && r.height() > 0.0
}

/// Clip and effect scopes can paint outside the recorded world-space
/// bounds; do not derive tight blend clips for them.
fn blend_node_is_special(caps: animatix_core::caps::ActorCaps, has_effects: bool) -> bool {
    caps.is_effect_scope()
        || caps.child_processing == animatix_core::caps::ChildProcessingKind::Mask
        || has_effects
}

/// World-space bounds match the layer clip space only for an identity
/// parent transform. Fall back instead of inverting a possibly singular affine.
#[inline]
fn affine_is_identity(a: kurbo::Affine) -> bool {
    const EPS: f64 = 1.0e-9;
    let c = a.as_coeffs();
    (c[0] - 1.0).abs() < EPS
        && c[1].abs() < EPS
        && c[2].abs() < EPS
        && (c[3] - 1.0).abs() < EPS
        && c[4].abs() < EPS
        && c[5].abs() < EPS
}

impl Timeline {
    /// Whether `node_id` carries a `z_index` track.
    #[inline]
    pub(crate) fn has_z_index_track(&self, node_id: EntityId) -> bool {
        self.world.exists(node_id)
            && self.world.style(node_id).extras().is_some_and(|e| e.z_index.is_some())
    }

    /// Evaluate the integer sibling stacking order (`z_index`) for `node_id` at `time_ms`.
    /// Defaults to `0`; finite frame overrides take precedence over keyframed tracks.
    pub(crate) fn effective_z_index(
        &self,
        node_id: EntityId,
        time_ms: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> i32 {
        if let Some(val) =
            overrides.get_by_id(&self.world, node_id).and_then(|props| props.get("z_index"))
        {
            let num = val.as_num();
            if num.is_finite() {
                return num.round() as i32;
            }
        }
        if !self.world.exists(node_id) {
            return 0;
        }
        self.world
            .style(node_id)
            .extras()
            .and_then(|e| e.z_index.as_deref())
            .map_or(0, |track| {
                let v = track.evaluate(time_ms);
                if v.is_finite() { v.round() as i32 } else { 0 }
            })
    }

    /// Order direct siblings by `(z_index, declaration_order)` within the same parent.
    /// Returns a zero-allocation borrow when every sibling has `z_index == 0`.
    pub(crate) fn ordered_siblings<'a>(
        &self,
        siblings: &'a [EntityId],
        time_ms: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> std::borrow::Cow<'a, [EntityId]> {
        if siblings.len() <= 1
            || (overrides.is_empty()
                && (!self.is_z_index_used()
                    || !siblings.iter().any(|&id| self.has_z_index_track(id))))
            || siblings.iter().all(|&id| self.effective_z_index(id, time_ms, overrides) == 0)
        {
            return std::borrow::Cow::Borrowed(siblings);
        }
        let mut ordered = siblings.to_vec();
        ordered.sort_by_key(|&id| self.effective_z_index(id, time_ms, overrides));
        std::borrow::Cow::Owned(ordered)
    }

    /// Check whether a filter actor can safely use zero-readback post-render compositing.
    /// This is only safe when the filter is the last child in every ancestor container
    /// (nothing renders after the filter in the scene graph).
    pub(crate) fn can_post_composite_filter(&self, node_id: EntityId) -> bool {
        self.can_post_composite_filter_at(
            node_id,
            0,
            crate::timeline::modifiers::FrameOverridesRef::Empty,
        )
    }

    pub(crate) fn can_post_composite_filter_at(
        &self,
        node_id: EntityId,
        time_ms: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> bool {
        if !self.world.exists(node_id) {
            return false;
        }
        // Walk upward via `hierarchy.parent`, verifying effective z-order at every
        // container level and root level (accounting for both tracks and `always` overrides).
        let mut current = node_id;
        let max_depth = self.world.tracks.len();
        let mut steps = 0usize;
        loop {
            steps += 1;
            if steps > max_depth {
                return false;
            }
            match self.world.hierarchy(current).parent {
                Some(parent_id) => {
                    let children = &self.world.hierarchy(parent_id).children;
                    if self.ordered_siblings(children, time_ms, overrides).last() != Some(&current)
                    {
                        return false;
                    }
                    current = parent_id;
                },
                None => {
                    let roots = self.world.root_entities();
                    return *self.world.is_root.get(current)
                        && self.ordered_siblings(roots, time_ms, overrides).last()
                            == Some(&current);
                },
            }
        }
    }

    pub(crate) fn evaluate_node_by_id(
        &self,
        node_id: EntityId,
        parent_transform: kurbo::Affine,
        parent_opacity: f32,
        layout_positions: &crate::timeline::layout::LayoutPositions,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        if !self.world.exists(node_id) {
            return;
        }
        let mix = self.track_blend_mode(node_id, frame.time_ms);
        if self.world.geometry(node_id).isolate_opacity
            && frame.time_ms >= self.world.first_seen(node_id)
        {
            self.render_isolated_group(
                node_id,
                parent_transform,
                parent_opacity,
                layout_positions,
                mix.unwrap_or(peniko::Mix::Normal),
                frame,
                out,
            );
            return;
        }
        let Some(mix) = mix else {
            self.render_node_subtree(
                node_id,
                parent_transform,
                parent_opacity,
                layout_positions,
                allow_pending_composites,
                frame,
                out,
            );
            return;
        };

        // Clip blended subtrees to provable ink bounds to avoid a full-canvas
        // composite per frame (e.g. StageFloor glows; see docs/effects.md §"layer is
        // full-surface"). Fall back if the bounds might clip visible ink.
        if !self.blend_bounds_are_safe(node_id, parent_transform) {
            tracing::debug!(
                target: "animatix::blend_bounds",
                "blend layer '{}': unbounded fallback (subtree not provably simple)",
                self.world.label(node_id).unwrap_or("")
            );
            let unbounded = unbounded_blend_layer_rect();
            out.scene.push_layer(
                peniko::Fill::NonZero,
                peniko::BlendMode::new(mix, peniko::Compose::SrcOver),
                1.0,
                parent_transform,
                &unbounded,
            );
            self.render_node_subtree(
                node_id,
                parent_transform,
                parent_opacity,
                layout_positions,
                allow_pending_composites,
                frame,
                out,
            );
            out.scene.pop_layer();
            return;
        }

        // Like Filter ROI, encode into a scratch scene before reading bounds:
        // `prepare_frame` clears the global `precise_bounds` slots each frame.
        let mut scratch = crate::scene::Scene::new();
        out.with_scene(&mut scratch, |swapped| {
            self.render_node_subtree(
                node_id,
                parent_transform,
                parent_opacity,
                layout_positions,
                allow_pending_composites,
                frame,
                swapped,
            );
        });

        // Unknown or unsafe bounds keep the full-surface layer and original
        // parent transform. A tight world-space clip uses `Affine::IDENTITY`,
        // since the gate already requires a near-identity parent transform.
        let clip = self.blend_layer_clip_rect(node_id);
        let (rect, transform) = match clip {
            Some(r) => (r, kurbo::Affine::IDENTITY),
            None => {
                tracing::debug!(
                    target: "animatix::blend_bounds",
                    "blend layer '{}': unbounded fallback (bounds unavailable or unsafe)",
                    self.world.label(node_id).unwrap_or("")
                );
                (unbounded_blend_layer_rect(), parent_transform)
            },
        };
        out.scene.push_layer(
            peniko::Fill::NonZero,
            peniko::BlendMode::new(mix, peniko::Compose::SrcOver),
            1.0,
            transform,
            &rect,
        );
        out.scene.append(&scratch, None);
        out.scene.pop_layer();
    }

    fn render_isolated_group(
        &self,
        node_id: EntityId,
        parent_transform: kurbo::Affine,
        parent_opacity: f32,
        layout_positions: &crate::timeline::layout::LayoutPositions,
        mix: peniko::Mix,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        // Keep normal layout/modifier/camera transforms; apply inherited alpha once.
        let (world_transform, alpha) = self.render_actor_node_by_id(
            node_id,
            parent_transform,
            parent_opacity,
            layout_positions,
            false,
            frame,
            out,
        );
        if alpha <= 0.0 {
            return;
        }
        let item_start = out.program_items.as_ref().map_or(0, Vec::len);
        let viewport = if self.eval_caches.capturing_subtree.get() {
            unbounded_blend_layer_rect()
        } else {
            kurbo::Rect::new(
                0.0,
                0.0,
                f64::from(frame.scene_dimensions.width),
                f64::from(frame.scene_dimensions.height),
            )
        };
        out.scene.push_layer(
            peniko::Fill::NonZero,
            peniko::BlendMode::new(mix, peniko::Compose::SrcOver),
            alpha.clamp(0.0, 1.0),
            kurbo::Affine::IDENTITY,
            &viewport,
        );
        // Force inline filter composites so descendants stay inside this layer.
        self.render_node_children_by_id(node_id, world_transform, 1.0, false, frame, out);
        out.scene.pop_layer();
        if let Some(items) = out.program_items.as_mut() {
            for item in &mut items[item_start..] {
                item.opacity *= alpha;
            }
        }
    }

    /// Draw a node and its children without adding a blend layer.
    fn render_node_subtree(
        &self,
        node_id: EntityId,
        parent_transform: kurbo::Affine,
        parent_opacity: f32,
        layout_positions: &crate::timeline::layout::LayoutPositions,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        let (global_transform, global_opacity) = self.render_actor_node_by_id(
            node_id,
            parent_transform,
            parent_opacity,
            layout_positions,
            allow_pending_composites,
            frame,
            out,
        );
        if global_opacity > 0.0
            && let Some(casters) = self.world.contact_casters.get(node_id)
        {
            self.paint_contacts(
                node_id,
                casters,
                global_transform,
                global_opacity,
                frame,
                out.scene,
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

    /// Tight clips require matching coordinate spaces (no camera and an identity
    /// parent transform) and no enclosing or nested clip/effect scopes.
    fn blend_bounds_are_safe(&self, node_id: EntityId, parent_transform: kurbo::Affine) -> bool {
        if self.is_camera_used() {
            return false;
        }
        let coeffs = parent_transform.as_coeffs();
        if !coeffs.iter().all(|c| c.is_finite()) || !affine_is_identity(parent_transform) {
            return false;
        }
        // An ancestor clip/effect invalidates the simple world-space rect.
        // Bound the parent walk in case of a corrupt tree.
        let mut cursor = self.world.hierarchy(node_id).parent;
        let mut guard = 0usize;
        while let Some(id) = cursor {
            guard += 1;
            if guard > 4096 || !self.world.exists(id) {
                return false;
            }
            if blend_node_is_special(self.world.caps(id), self.world.effects(id).is_some()) {
                return false;
            }
            cursor = self.world.hierarchy(id).parent;
        }
        !self.blend_subtree_has_special(node_id)
    }

    fn blend_subtree_has_special(&self, id: EntityId) -> bool {
        if !self.world.exists(id) {
            return true;
        }
        if blend_node_is_special(self.world.caps(id), self.world.effects(id).is_some()) {
            return true;
        }
        for &child_id in &self.world.hierarchy(id).children {
            if self.blend_subtree_has_special(child_id) {
                return true;
            }
        }
        false
    }

    /// Read the world-space bounds slots, not a label-keyed map. Return
    /// `None` if bounds are invalid or descendants extend beyond the blend node.
    fn blend_layer_clip_rect(&self, node_id: EntityId) -> Option<kurbo::Rect> {
        let label = self.world.label(node_id).unwrap_or("");
        let own = self.precise_bounds_for(label)?;
        if !blend_rect_usable(own) {
            return None;
        }
        let mut accumulated = own;
        let mut outside = false;
        for &child_id in &self.world.hierarchy(node_id).children {
            self.blend_union_bounds(child_id, own, &mut accumulated, &mut outside);
        }
        if outside {
            return None;
        }
        // Pad the clip to preserve antialiased edge pixels.
        let pad = 2.0;
        let padded = kurbo::Rect::new(
            accumulated.x0 - pad,
            accumulated.y0 - pad,
            accumulated.x1 + pad,
            accumulated.y1 + pad,
        );
        if !blend_rect_usable(padded) {
            return None;
        }
        Some(padded)
    }

    /// Union a descendant's recorded bounds into `accumulated` and flag when it
    /// is not contained by the blend node's own bounds.
    fn blend_union_bounds(
        &self,
        id: EntityId,
        own: kurbo::Rect,
        accumulated: &mut kurbo::Rect,
        outside: &mut bool,
    ) {
        if !self.world.exists(id) {
            return;
        }
        if let Some(label) = self.world.label(id)
            && let Some(rect) = self.precise_bounds_for(label)
        {
            if !blend_rect_usable(rect) {
                // Non-finite bounds require the unbounded fallback.
                *outside = true;
                return;
            }
            if rect.x0 < own.x0 || rect.y0 < own.y0 || rect.x1 > own.x1 || rect.y1 > own.y1 {
                *outside = true;
            }
            *accumulated = accumulated.union(rect);
        }
        for &child_id in &self.world.hierarchy(id).children {
            self.blend_union_bounds(child_id, own, accumulated, outside);
        }
    }

    pub(crate) fn evaluate_node(
        &self,
        node_label: &str,
        parent_transform: kurbo::Affine,
        parent_opacity: f32,
        layout_positions: &crate::timeline::layout::LayoutPositions,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        if let Some(id) = self.world.tracks.get_id(node_label) {
            self.evaluate_node_by_id(
                id,
                parent_transform,
                parent_opacity,
                layout_positions,
                allow_pending_composites,
                frame,
                out,
            );
        }
    }

    /// Sample the node's `blend:` track; `None` when it is absent or
    /// "normal" (the source-over default, no layer).
    pub(super) fn track_blend_mode(&self, id: EntityId, time_ms: u64) -> Option<peniko::Mix> {
        use crate::timeline::TrackAccessor;
        use crate::timeline::animation_track::BlendMode;

        if !self.is_blend_used() {
            return None;
        }
        self.world
            .style(id)
            .extras()
            .and_then(|e| e.blend.get(time_ms, BlendMode::Normal).to_peniko_mix())
    }

    pub(super) fn render_actor_node_by_id(
        &self,
        node_id: EntityId,
        parent_transform: kurbo::Affine,
        parent_opacity: f32,
        layout_positions: &crate::timeline::layout::LayoutPositions,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) -> (kurbo::Affine, f32) {
        if !self.world.exists(node_id) {
            return (parent_transform, parent_opacity);
        }
        self.render_actor_node_impl(
            node_id,
            parent_transform,
            parent_opacity,
            layout_positions,
            allow_pending_composites,
            frame,
            out,
        )
    }

    fn render_actor_node_impl(
        &self,
        node_id: EntityId,
        parent_transform: kurbo::Affine,
        parent_opacity: f32,
        layout_positions: &crate::timeline::layout::LayoutPositions,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) -> (kurbo::Affine, f32) {
        let node_label = self.world.label(node_id).unwrap_or("");
        let time_ms = frame.time_ms;
        let scene_dimensions = frame.scene_dimensions;
        let debug_options = frame.debug_options;
        let overrides = frame.overrides;
        let frame_env = frame.frame_env;
        let scene = &mut *out.scene;
        let hit_regions = &mut *out.hit_regions;
        let program_items = &mut *out.program_items;

        // Solo prunes unrelated subtrees; ancestors remain traversable but do
        // not draw themselves. Ordinary `visible` only hides the node itself.
        let draws_self = if self.eval_caches.solo_active.get() {
            let solo = self.eval_caches.solo.borrow();
            if !solo.is_reachable(node_id) {
                return (parent_transform, parent_opacity);
            }
            solo.is_soloed(node_id)
        } else {
            true
        };

        // Future actors are not yet pickable on the canvas (only in the layers/inspector).
        if time_ms < self.world.meta(node_id).first_seen_ms {
            for &child_id in &self.world.hierarchy(node_id).children {
                self.evaluate_node_by_id(
                    child_id,
                    parent_transform,
                    parent_opacity,
                    layout_positions,
                    allow_pending_composites,
                    frame,
                    out,
                );
            }
            return (parent_transform, parent_opacity);
        }

        let node_overrides = overrides.get_by_id(&self.world, node_id);

        let layout_pos = if !layout_positions.is_empty() {
            layout_positions.get_by_id(node_id).copied()
        } else {
            None
        };

        // Cache repeated transforms; keyframe-free entities can also reuse across times.
        let node_transform = self.cached_node_transform(
            node_id,
            time_ms,
            parent_opacity,
            parent_transform,
            scene_dimensions,
            layout_pos,
            overrides,
        );
        let half_size = node_transform.half_size;
        let opacity = node_transform.opacity;
        let local_transform = node_transform.local_transform;

        // GUI visibility hides this node, not the children that inherit its transform.
        if !self.world.meta(node_id).visible {
            return (local_transform, opacity);
        }

        // Cull only this node: even an off-screen parent can have on-screen children.
        let half_extent =
            (half_size[0].max(half_size[1]) as f64 * node_transform.scale.abs()) + 100.0;
        let coeffs = local_transform.as_coeffs();
        let is_visible = coeffs[4] + half_extent > 0.0
            && coeffs[4] - half_extent < scene_dimensions.width as f64
            && coeffs[5] + half_extent > 0.0
            && coeffs[5] - half_extent < scene_dimensions.height as f64;
        if !draws_self
            || (!is_visible
                // Endpoint-defined strokes can cross the entire viewport while
                // their layout origin and nominal size are outside it.
                && !matches!(self.world.caps(node_id).shape, Some(crate::timeline::ShapeKind::Line | crate::timeline::ShapeKind::Arrow))
                && !self.eval_caches.capturing_subtree.get()
                && !self.world.snapshots.contains(node_id)
                && !node_overrides.is_some_and(|values| {
                    values
                        .get_by_id(
                            crate::timeline::modifiers::hot_property_ids().commands,
                            "commands",
                        )
                        .is_some()
                })
                && (!self.world.caps(node_id).is_plot_curve()
                    || (program_items.is_none()
                        && self.cartesian_ink_outside_viewport(node_id, local_transform, frame))))
        {
            return (local_transform, opacity);
        }

        let needs_vector_paths =
            self.world.shape(node_id).is_some_and(|shape| shape.vector_paths.is_some())
                || !self.world.bar_data_transitions(node_id).is_empty()
                || self.world.procedural_plot(node_id).is_some();
        let mut prebuilt_heatmap_commands = None;
        let evaluated_paths;
        let vector_paths: &[VelloPath] = if needs_vector_paths {
            match self.evaluate_node_vector_paths(
                node_id,
                time_ms,
                scene_dimensions,
                overrides,
                frame_env,
            ) {
                super::actor_paths::EvaluatedNodePaths::Paths(paths) => {
                    evaluated_paths = paths;
                    &evaluated_paths
                },
                super::actor_paths::EvaluatedNodePaths::HeatmapCommands(commands) => {
                    prebuilt_heatmap_commands = Some(commands);
                    &[]
                },
            }
        } else {
            &[]
        };
        let primitive_dispatch = if let Some(commands) = prebuilt_heatmap_commands {
            Some(super::actor_behavior::EvaluatedNodeDraw::Commands(commands))
        } else if self.world.actor_type(node_id) == "Boolean"
            && self.world.geometry(node_id).projection.is_none()
        {
            Some(super::actor_behavior::EvaluatedNodeDraw::Commands(
                self.evaluate_2d_boolean_commands(node_id, frame, node_overrides),
            ))
        } else {
            self.evaluate_behavior_commands(
                node_id,
                node_label,
                frame,
                local_transform,
                opacity,
                half_size,
                node_overrides,
                vector_paths,
            )
        };
        if let Some(commands) = primitive_dispatch {
            self.draw_node_commands(
                node_id,
                node_label,
                time_ms,
                debug_options,
                local_transform,
                opacity,
                frame.paint_omissions.contains(&node_label),
                half_size,
                vector_paths,
                commands,
                scene,
                hit_regions,
                program_items,
            );
        } else if debug_options.compute_hit_regions
            && opacity > 0.0
            && self.world.emitters.get(node_id).is_some()
        {
            // An idle emitter has no ink, but its layout box remains pickable in Studio.
            let [x, y] = half_size.map(f64::from);
            let layout_box = kurbo::Rect::new(-x, -y, x, y);
            hit_regions.push(crate::timeline::HitRegion::new(
                node_id,
                transform_rect_bbox(&local_transform, layout_box),
            ));
        }

        (local_transform, opacity)
    }

    /// Evaluate the Mask `clip_shape` child and apply its local transform to the
    /// origin-centered geometry. If absent, the caller warns and uses a rectangle.
    pub(crate) fn clip_path_for_child(
        &self,
        child_id: EntityId,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<kurbo::BezPath> {
        let path = self.local_clip_path(child_id, time_ms, scene_dimensions, overrides);
        // Place the (origin-centered) clip geometry with the child's fully
        // resolved local transform — anchor/offset/rotation/scale included, not
        // just its raw position.
        let node = self.evaluate_node_transform(
            child_id,
            time_ms,
            1.0,
            kurbo::Affine::IDENTITY,
            scene_dimensions,
            None,
            overrides,
        );
        path.map(|mut path| {
            path.apply_affine(node.local_transform);
            path
        })
    }

    pub(crate) fn local_clip_path(
        &self,
        child_id: EntityId,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<kurbo::BezPath> {
        self.local_clip_path_arc(child_id, time_ms, scene_dimensions, overrides)
            .map(|path| (*path).clone())
    }

    fn local_clip_path_arc(
        &self,
        child_id: EntityId,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<std::sync::Arc<kurbo::BezPath>> {
        if self.world.actor_type(child_id) == "Boolean" {
            return self.evaluate_2d_boolean_path_arc(
                child_id,
                time_ms,
                scene_dimensions,
                overrides,
            );
        }
        use kurbo::Shape;
        let def = self.behavior_for_node(child_id, time_ms)?;
        let is_text_clip = def.caps.text.is_some();
        let is_svg_clip = def.name.as_ref() == "Svg";
        if !def.caps.is_shape && !is_text_clip && !is_svg_clip {
            return None;
        }
        let vector_paths = if def.caps.is_shape {
            self.world.shape_or_default(child_id).evaluate_vector_paths(
                self.world.style(child_id),
                time_ms,
                self.world.shape_epoch(),
            )
        } else {
            std::sync::Arc::new(Vec::new())
        };
        if def.caps.is_shape {
            self.world.begin_shape_commands(child_id);
        }
        let payload = self.world.payload(child_id);
        let ctx = crate::primitives::EvaluateCtx {
            id: child_id,
            label: self.world.label(child_id).unwrap_or(""),
            time_ms,
            time_s: time_ms as f64 / 1000.0,
            local_transform: kurbo::Affine::IDENTITY,
            opacity: 1.0,
            scene_dimensions,
            background_color: self.eval_caches.background_color.get(),
            overrides: overrides.get_by_id(&self.world, child_id),
            vector_paths: &vector_paths,
            asset_cache: &self.asset_cache,
            target_resolver: Some(self),
            legend: self.world.legend(child_id),
            world: Some(&self.world),
            highlight: self.world.highlight(child_id),
            style: self.world.style(child_id),
            shape: self.world.shape(child_id),
            geometry: self.world.geometry(child_id),
            text: self.world.text(child_id),
            property_plan: self.world.property_plan(child_id),
            caps: self.world.caps(child_id),
            payload: payload.as_ref(),
        };
        let evaluated = if is_text_clip {
            let mut text_compiler = self.text_compiler.borrow_mut();
            let mut text_ctx = crate::primitives::TextCompileCtx {
                text_compiler: &mut text_compiler,
                font_context: self.font_context.as_ref(),
            };
            def.evaluate(&ctx, Some(&mut text_ctx)).ok().flatten()
        } else {
            def.evaluate(&ctx, None).ok().flatten()
        };
        if def.caps.is_shape {
            // Consume the memo-bounds handoff so it can't leak into the next node.
            let _ = self.world.take_shape_command_bounds(child_id);
        }
        let commands = evaluated?;
        if commands.len() == 1
            && let crate::primitives::RenderCommand::Paths { paths } = &commands[0]
            && paths.len() == 1
        {
            let shared = std::sync::Arc::clone(&paths[0].path);
            if def.caps.is_shape {
                self.world.recycle_shape_commands(child_id, commands);
            }
            return (!shared.elements().is_empty()).then_some(shared);
        }
        let mut combined = kurbo::BezPath::new();
        for cmd in &commands {
            match cmd {
                crate::primitives::RenderCommand::Paths { paths } => {
                    for vp in paths {
                        combined.extend(vp.path.elements().iter().copied());
                    }
                },
                crate::primitives::RenderCommand::RoundedSurface { rect, radius, .. } => {
                    let rpath =
                        crate::primitives::surface::rounded_rect(*rect, *radius).into_path(1e-3);
                    combined.extend(rpath.elements().iter().copied());
                },
                crate::primitives::RenderCommand::Text { paths, .. } => {
                    for tp in paths.iter() {
                        if tp.opacity > 0.0 {
                            combined.extend(tp.path.elements().iter().copied());
                        }
                    }
                },
                _ => {},
            }
        }
        if def.caps.is_shape {
            self.world.recycle_shape_commands(child_id, commands);
        }
        (!combined.elements().is_empty()).then(|| std::sync::Arc::new(combined))
    }

    pub(crate) fn render_node_children_by_id(
        &self,
        node_id: EntityId,
        global_transform: kurbo::Affine,
        global_opacity: f32,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        if !self.world.exists(node_id) {
            return;
        }
        self.render_node_children_impl(
            node_id,
            global_transform,
            global_opacity,
            allow_pending_composites,
            frame,
            out,
        );
    }

    fn render_node_children_impl(
        &self,
        node_id: EntityId,
        global_transform: kurbo::Affine,
        global_opacity: f32,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        if self.world.geometry(node_id).projection.as_ref().is_some_and(|g| g.is_space()) {
            self.render_space(node_id, global_transform, global_opacity, frame, out);
            return;
        }
        if self.world.actor_type(node_id) == "Boolean" {
            return;
        }
        let time_ms = frame.time_ms;
        let child_layout_positions = if self.is_dynamic_layout_container(node_id) {
            self.compute_animated_layout_with_overrides(node_id, time_ms, frame.overrides)
        } else {
            crate::timeline::layout::empty_layout_positions()
        };
        let caps = self.world.caps(node_id);
        let overflow_clip = (caps.child_processing
            == animatix_core::caps::ChildProcessingKind::Generic
            && caps.text.is_none())
        .then(|| {
            self.generic_container_overflow_clip(
                node_id,
                time_ms,
                frame.overrides,
                child_layout_positions.container_half_size(),
            )
        })
        .flatten();
        if caps.child_processing == animatix_core::caps::ChildProcessingKind::Generic
            && !caps.plot_geometry
        {
            let hit_start = out.hit_regions.len();
            let bounds_start = self.eval_caches.precise_bounds.borrow().written.len();
            if let Some(ref clip_path) = overflow_clip {
                out.scene.push_layer(
                    peniko::Fill::NonZero,
                    peniko::BlendMode::default(),
                    1.0,
                    global_transform,
                    clip_path,
                );
            }
            self.render_generic_container_children(
                node_id,
                global_transform,
                global_opacity,
                &child_layout_positions,
                allow_pending_composites && overflow_clip.is_none(),
                frame,
                out,
            );
            if let Some(clip_path) = overflow_clip {
                out.scene.pop_layer();
                self.clip_precise_bounds_from(bounds_start, global_transform, &clip_path);
                Self::clip_hit_regions_from(
                    out.hit_regions,
                    hit_start,
                    global_transform,
                    clip_path,
                );
            }
            return;
        }

        let node_label = self.world.label(node_id).unwrap_or("");
        let mut ctx = crate::primitives::RenderChildrenCtx {
            timeline: self,
            host_id: node_id,
            node_label,
            time_ms,
            global_transform,
            global_opacity,
            scene_dimensions: frame.scene_dimensions,
            debug_options: frame.debug_options,
            overrides: frame.overrides,
            layout_positions: child_layout_positions,
            frame_env: frame.frame_env,
            allow_pending_composites,
            scene: &mut *out.scene,
            hit_regions: &mut *out.hit_regions,
            program_items: &mut *out.program_items,
            paint_omissions: frame.paint_omissions,
            filter_backend: &mut *out.filter_backend,
        };

        match caps.child_processing {
            animatix_core::caps::ChildProcessingKind::Filter => {
                self.render_filter_children_ctx(&mut ctx);
            },
            animatix_core::caps::ChildProcessingKind::Backdrop => {
                self.render_backdrop_children_ctx(&mut ctx);
            },
            animatix_core::caps::ChildProcessingKind::Mask => {
                self.render_mask_children_ctx(&mut ctx);
            },
            animatix_core::caps::ChildProcessingKind::Captions => {
                self.render_captions_children_ctx(&mut ctx);
            },
            animatix_core::caps::ChildProcessingKind::Generic => {
                if let Some(clip_path) = overflow_clip {
                    let is_generated_plot_label = |cid: EntityId| {
                        !node_label.is_empty()
                            && self.world.label(cid).is_some_and(|l| {
                                l.strip_prefix(node_label).is_some_and(|rest| {
                                    rest.starts_with("_tick_x_")
                                        || rest.starts_with("_tick_y_")
                                        || rest.starts_with("_bar_label_")
                                })
                            })
                    };
                    let all_children = &self.world.hierarchy(node_id).children;
                    let mut clipped_children = Vec::with_capacity(all_children.len());
                    let mut margin_labels = Vec::new();
                    for &cid in all_children {
                        if is_generated_plot_label(cid) {
                            margin_labels.push(cid);
                        } else {
                            clipped_children.push(cid);
                        }
                    }
                    let hit_start = ctx.hit_regions.len();
                    let bounds_start = self.eval_caches.precise_bounds.borrow().written.len();
                    ctx.scene.push_layer(
                        peniko::Fill::NonZero,
                        peniko::BlendMode::default(),
                        1.0,
                        global_transform,
                        &clip_path,
                    );
                    if !self.render_bar_captions(&mut ctx) {
                        ctx.render_children_ids(&clipped_children);
                    }
                    ctx.scene.pop_layer();
                    self.clip_precise_bounds_from(bounds_start, global_transform, &clip_path);
                    Self::clip_hit_regions_from(
                        ctx.hit_regions,
                        hit_start,
                        global_transform,
                        clip_path,
                    );
                    if !margin_labels.is_empty() {
                        ctx.render_children_ids(&margin_labels);
                    }
                } else if !self.render_bar_captions(&mut ctx) {
                    ctx.render_children_ids(&self.world.hierarchy(node_id).children);
                }
            },
        }
    }

    pub(super) fn clip_precise_bounds_from(
        &self,
        bounds_start: usize,
        global_transform: kurbo::Affine,
        clip_path: &kurbo::BezPath,
    ) {
        use kurbo::Shape;
        let world_bounds = (global_transform * clip_path.clone()).bounding_box();
        self.eval_caches
            .precise_bounds
            .borrow_mut()
            .clip_from(bounds_start, world_bounds);
    }

    fn clip_hit_regions_from<A>(
        hit_regions: &mut Vec<crate::timeline::HitRegion<A>>,
        hit_start: usize,
        global_transform: kurbo::Affine,
        clip_path: kurbo::BezPath,
    ) {
        use kurbo::Shape;
        if hit_regions.len() > hit_start {
            let world_clip = std::sync::Arc::new(global_transform * clip_path);
            let bounds = world_clip.bounding_box();
            let mut kept = hit_start;
            for i in hit_start..hit_regions.len() {
                if hit_regions[i].clip_to(bounds, &world_clip) {
                    hit_regions.swap(kept, i);
                    kept += 1;
                }
            }
            hit_regions.truncate(kept);
        }
    }

    fn generic_container_overflow_clip(
        &self,
        node_id: EntityId,
        time_ms: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        dynamic_half_size: Option<[f32; 2]>,
    ) -> Option<kurbo::BezPath> {
        use kurbo::Shape;
        let node_ov = overrides.get_by_id(&self.world, node_id);
        let is_clip = if let Some(crate::timeline::Value::Str(mode)) =
            node_ov.and_then(|ov| ov.get("overflow"))
        {
            mode == "clip"
        } else {
            let plan = self.world.property_plan(node_id);
            crate::timeline::property_registry::plan_slot_id_for_tagged("overflow")
                .and_then(|slot| {
                    crate::timeline::property_engine::read_property_plan_slot(plan, slot, time_ms)
                })
                .is_some_and(|pv| {
                    matches!(
                        pv,
                        crate::timeline::property_engine::PropertyValue::Enum(s)
                        | crate::timeline::property_engine::PropertyValue::String(s)
                        if s == "clip"
                    )
                })
        };
        if !is_clip {
            return None;
        }
        let geom = self.world.geometry(node_id);
        let mut half_size = match node_ov.and_then(|ov| ov.get("size")) {
            Some(crate::timeline::Value::Vec2([w, h])) => [(*w * 0.5) as f32, (*h * 0.5) as f32],
            _ => geom.size.get(time_ms, crate::timeline::DEFAULT_LAYOUT_HALF_SIZE),
        };
        let caps = self.world.caps(node_id);
        if caps.layout_container
            && !node_ov.is_some_and(|ov| ov.contains_key("size"))
            && let Some(measured) = dynamic_half_size.or_else(|| geom.layout_size_get(time_ms))
        {
            half_size = measured;
        }
        let (hw, hh) = (f64::from(half_size[0]), f64::from(half_size[1]));
        if let Some(cf) = self.world.coordinate_frame(node_id) {
            let [pad_l, pad_r, pad_t, pad_b] = cf.padding;
            let x0 = (-hw + pad_l).min(hw - pad_r);
            let x1 = (hw - pad_r).max(-hw + pad_l);
            let y0 = (-hh + pad_t).min(hh - pad_b);
            let y1 = (hh - pad_b).max(-hh + pad_t);
            return Some(kurbo::Rect::new(x0, y0, x1, y1).into_path(1e-3));
        }
        let rect = kurbo::Rect::new(-hw, -hh, hw, hh);
        let plan = self.world.property_plan(node_id);
        let has_backdrop = match node_ov.and_then(|ov| ov.get("backdrop")) {
            Some(crate::timeline::Value::Bool(b)) => *b,
            _ => plan.sample_bool_prop("backdrop", time_ms, false),
        };
        if caps.layout_container && has_backdrop {
            let radius = match node_ov.and_then(|ov| ov.get("backdrop_radius")) {
                Some(crate::timeline::Value::Num(r)) if r.is_finite() => *r as f32,
                _ => plan.sample_f32_prop("backdrop_radius", time_ms, 8.0),
            };
            return Some(crate::primitives::surface::rounded_rect(rect, radius).into_path(1e-3));
        }
        let corner_radius = match node_ov.and_then(|ov| ov.get("corner_radius")) {
            Some(crate::timeline::Value::Num(r)) if r.is_finite() => *r as f32,
            _ => self.world.shape_or_default(node_id).corner_radius.get(time_ms, 0.0),
        };
        if corner_radius > 0.0 {
            return Some(
                crate::primitives::surface::rounded_rect(rect, corner_radius).into_path(1e-3),
            );
        }
        Some(rect.into_path(1e-3))
    }

    fn render_bar_captions(
        &self,
        ctx: &mut crate::primitives::RenderChildrenCtx<'_, '_, '_>,
    ) -> bool {
        use crate::timeline::plot::{bar_departures_visible, bar_transition_index};

        let Some(plot) = self.world.plot_payload(ctx.host_id) else {
            return false;
        };
        let Some(captions) = &plot.bar_captions else {
            return false;
        };
        let placements = bar_transition_index(&plot.bar_data_transitions, ctx.time_ms)
            .and_then(|index| {
                let layout = captions.transitions.get(index)?;
                let progress = plot.bar_data_transitions[index].progress_at(ctx.time_ms);
                Some(if progress.is_some_and(bar_departures_visible) {
                    &layout.active
                } else {
                    &layout.settled
                })
            })
            .unwrap_or(&captions.initial);
        let parent = ctx.global_transform;
        let ordered = self.ordered_siblings(
            &self.world.hierarchy(ctx.host_id).children,
            ctx.time_ms,
            ctx.overrides,
        );
        for &child in ordered.iter() {
            if let Some(&[x, y]) = placements.get(&child) {
                ctx.global_transform = parent * kurbo::Affine::translate((x, y));
                ctx.render_child_by_id(child);
                ctx.global_transform = parent;
            } else if !captions.entities.contains(&child) {
                ctx.render_child_by_id(child);
            }
        }
        true
    }
}

enum Boolean2dOperand {
    Single(kurbo::Affine, std::sync::Arc<kurbo::BezPath>),
    Group(smallvec::SmallVec<[(kurbo::Affine, std::sync::Arc<kurbo::BezPath>); 4]>),
}

impl Timeline {
    /// Sample the `Boolean` operation (`union`, `subtract`, `intersect`) for `id`.
    pub(crate) fn boolean_op_at(
        &self,
        id: EntityId,
        time_ms: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> crate::scene::geom_kernel::BooleanOp {
        use crate::scene::geom_kernel::BooleanOp;
        let parse_op = |s: &str| match s {
            "subtract" => BooleanOp::Subtract,
            "intersect" => BooleanOp::Intersect,
            _ => BooleanOp::Union,
        };
        if let Some(node_ov) = overrides.get_by_id(&self.world, id)
            && let Some(crate::timeline::Value::Str(s)) = node_ov.get("op")
        {
            return parse_op(s);
        }
        let plan = self.world.property_plan(id);
        if let Some(slot_id) = crate::timeline::property_registry::plan_slot_id_for_tagged("op")
            && let Some(pv) =
                crate::timeline::property_engine::read_property_plan_slot(plan, slot_id, time_ms)
        {
            match pv {
                crate::timeline::property_engine::PropertyValue::Enum(s)
                | crate::timeline::property_engine::PropertyValue::String(s) => {
                    return parse_op(&s);
                },
                _ => {},
            }
        }
        BooleanOp::Union
    }

    fn collect_2d_boolean_group_operands(
        &self,
        group_id: EntityId,
        parent_affine: kurbo::Affine,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        out: &mut smallvec::SmallVec<[(kurbo::Affine, std::sync::Arc<kurbo::BezPath>); 4]>,
    ) {
        let children: smallvec::SmallVec<[EntityId; 8]> =
            self.world.hierarchy(group_id).children.iter().copied().collect();
        for child_id in children {
            if !self.world.exists(child_id)
                || time_ms < self.world.first_seen(child_id)
                || !self.world.meta(child_id).visible
            {
                continue;
            }
            let node = self.evaluate_node_transform(
                child_id,
                time_ms,
                1.0,
                kurbo::Affine::IDENTITY,
                scene_dimensions,
                None,
                overrides,
            );
            let child_affine = parent_affine * node.local_transform;
            if let Some(path) =
                self.local_clip_path_arc(child_id, time_ms, scene_dimensions, overrides)
            {
                out.push((child_affine, path));
            } else if self.world.actor_type(child_id) == "Group" {
                self.collect_2d_boolean_group_operands(
                    child_id,
                    child_affine,
                    time_ms,
                    scene_dimensions,
                    overrides,
                    out,
                );
            }
        }
    }

    /// Evaluate a 2D `Boolean` container (Canvas or Surface domain) into a shared
    /// `Arc<kurbo::BezPath>`, memoizing the CSG result by operand transforms and path digests.
    pub(crate) fn evaluate_2d_boolean_path_arc(
        &self,
        node_id: EntityId,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<std::sync::Arc<kurbo::BezPath>> {
        use crate::scene::geom_kernel::BooleanOp;
        use crate::timeline::caches::{DeterministicHasher, affine_bits_norm, hash_bez_path};
        use std::hash::Hasher;

        const BOOLEAN_2D_FLATTEN_TOL: f64 = 0.25;
        let op = self.boolean_op_at(node_id, time_ms, overrides);
        let children: smallvec::SmallVec<[EntityId; 8]> =
            self.world.hierarchy(node_id).children.iter().copied().collect();
        let mut operands: smallvec::SmallVec<[Boolean2dOperand; 8]> =
            smallvec::SmallVec::with_capacity(children.len());
        for child_id in children {
            if !self.world.exists(child_id)
                || time_ms < self.world.first_seen(child_id)
                || !self.world.meta(child_id).visible
            {
                continue;
            }
            if self.world.actor_type(child_id) == "Group" {
                let node = self.evaluate_node_transform(
                    child_id,
                    time_ms,
                    1.0,
                    kurbo::Affine::IDENTITY,
                    scene_dimensions,
                    None,
                    overrides,
                );
                let mut parts = smallvec::SmallVec::new();
                self.collect_2d_boolean_group_operands(
                    child_id,
                    node.local_transform,
                    time_ms,
                    scene_dimensions,
                    overrides,
                    &mut parts,
                );
                if !parts.is_empty() {
                    operands.push(Boolean2dOperand::Group(parts));
                }
            } else if let Some(path) =
                self.local_clip_path_arc(child_id, time_ms, scene_dimensions, overrides)
            {
                let node = self.evaluate_node_transform(
                    child_id,
                    time_ms,
                    1.0,
                    kurbo::Affine::IDENTITY,
                    scene_dimensions,
                    None,
                    overrides,
                );
                operands.push(Boolean2dOperand::Single(node.local_transform, path));
            }
        }
        if operands.is_empty() {
            return None;
        }

        let op_tag: u8 = match op {
            BooleanOp::Union => 0,
            BooleanOp::Subtract => 1,
            BooleanOp::Intersect => 2,
        };
        let mut hasher = DeterministicHasher::new();
        hasher.write_u8(op_tag);
        hasher.write_usize(operands.len());
        for operand in &operands {
            match operand {
                Boolean2dOperand::Single(affine, path) => {
                    hasher.write_u8(0);
                    for bits in affine_bits_norm(*affine) {
                        hasher.write_word(bits);
                    }
                    hasher.write_word(hash_bez_path(path));
                },
                Boolean2dOperand::Group(parts) => {
                    hasher.write_u8(1);
                    hasher.write_usize(parts.len());
                    for (affine, path) in parts {
                        for bits in affine_bits_norm(*affine) {
                            hasher.write_word(bits);
                        }
                        hasher.write_word(hash_bez_path(path));
                    }
                },
            }
        }
        let digest = hasher.finish();
        if let Some(cached) = self.eval_caches.get_boolean_2d_memo(node_id, digest) {
            return (!cached.elements().is_empty()).then_some(cached);
        }

        let materialize = |op_item: Boolean2dOperand| -> kurbo::BezPath {
            match op_item {
                Boolean2dOperand::Single(affine, path) => {
                    let mut p = (*path).clone();
                    p.apply_affine(affine);
                    p
                },
                Boolean2dOperand::Group(parts) => {
                    let mut grouped = kurbo::BezPath::new();
                    for (affine, path) in parts {
                        let mut p = (*path).clone();
                        p.apply_affine(affine);
                        grouped.extend(p.elements().iter().copied());
                    }
                    grouped
                },
            }
        };

        let mut iter = operands.into_iter().map(materialize);
        let mut acc = iter.next()?;
        for rhs in iter {
            acc = crate::scene::geom_kernel::boolean_2d(&acc, &rhs, op, BOOLEAN_2D_FLATTEN_TOL);
            if acc.elements().is_empty() {
                break;
            }
        }
        let arc = std::sync::Arc::new(acc);
        self.eval_caches
            .insert_boolean_2d_memo(node_id, digest, std::sync::Arc::clone(&arc));
        (!arc.elements().is_empty()).then_some(arc)
    }

    /// Evaluate a 2D `Boolean` container (Canvas or Surface domain) into an owned `kurbo::BezPath`.
    #[cfg(test)]
    pub(crate) fn evaluate_2d_boolean_path(
        &self,
        node_id: EntityId,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<kurbo::BezPath> {
        self.evaluate_2d_boolean_path_arc(node_id, time_ms, scene_dimensions, overrides)
            .map(|path| (*path).clone())
    }

    fn evaluate_2d_boolean_commands(
        &self,
        node_id: EntityId,
        frame: &crate::primitives::RenderFrame<'_>,
        node_overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    ) -> Vec<crate::primitives::RenderCommand> {
        let Some(path) = self.evaluate_2d_boolean_path_arc(
            node_id,
            frame.time_ms,
            frame.scene_dimensions,
            frame.overrides,
        ) else {
            return Vec::new();
        };
        let style = crate::primitives::sample_shape_style(
            self.world.style(node_id),
            self.world.caps(node_id),
            frame.time_ms,
            node_overrides,
        );
        let fill = if style.fill_opacity > 0.0 && style.color[3] > 0.0 {
            Some(peniko::Color::from_rgba8(
                (style.color[0] * 255.0) as u8,
                (style.color[1] * 255.0) as u8,
                (style.color[2] * 255.0) as u8,
                (style.color[3] * 255.0 * style.fill_opacity) as u8,
            ))
        } else {
            None
        };
        let stroke = crate::timeline::shapes::shape_stroke(style.stroke_color, style.stroke_width);
        let vp = VelloPath {
            path,
            fill,
            stroke,
            line_cap: style.line_cap,
            line_join: style.line_join,
            ..Default::default()
        };
        vec![crate::primitives::RenderCommand::Paths { paths: vec![vp] }]
    }
}
