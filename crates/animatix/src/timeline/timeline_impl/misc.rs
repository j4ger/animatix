use crate::timeline::*;

impl Timeline {
    /// Physical pixels per canvas unit used when baking local raster content.
    /// Direct evaluation and native-size outputs start at one.
    pub fn raster_scale(&self) -> f64 {
        self.eval_caches.raster_scale.get().unwrap_or(1.0)
    }

    /// Set the target sampling density before evaluating an output. Layout,
    /// anchors and vector paths are always expressed in logical canvas units.
    pub fn set_raster_scale(&self, scale: f64) {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        if self.raster_scale() != scale {
            self.eval_caches.raster_scale.set(Some(scale));
            self.eval_caches.frame_cache.borrow_mut().take();
            self.eval_caches.static_subtree_cache.borrow_mut().clear();
            self.eval_caches.spatial_rasters.borrow_mut().clear();
        }
    }

    /// Select renderer-owned depth layers for capable presentation backends.
    ///
    /// Defaults to `false`. Headless callers and benchmarks evaluating
    /// `Space3D` without a renderer should call `set_gpu_spatial(true)` or
    /// pass [`SpatialDepthMode::Gpu`] if they want to measure or emit GPU
    /// `SpatialLayer` encoding instead of CPU reference rasterization.
    pub fn set_gpu_spatial(&self, enabled: bool) {
        if self.eval_caches.gpu_spatial.replace(enabled) != enabled {
            self.eval_caches.frame_cache.borrow_mut().take();
            self.eval_caches.static_subtree_cache.borrow_mut().clear();
        }
    }

    /// Set the sampling multiplier for Space3D during presentation.
    /// Vector layout and the rest of the canvas retain the target density.
    pub fn set_spatial_quality(&self, quality: f64) {
        let quality = if quality.is_finite() {
            quality.clamp(0.25, 1.)
        } else {
            1.
        };
        if self.eval_caches.spatial_quality.get().unwrap_or(1.) != quality {
            self.eval_caches.spatial_quality.set(Some(quality));
            self.eval_caches.frame_cache.borrow_mut().take();
            self.eval_caches.static_subtree_cache.borrow_mut().clear();
            self.eval_caches.spatial_rasters.borrow_mut().clear();
        }
    }

    pub(in crate::timeline) fn spatial_raster_scale(&self) -> f64 {
        self.raster_scale() * self.spatial_quality()
    }

    pub(in crate::timeline) fn spatial_quality(&self) -> f64 {
        self.eval_caches.spatial_quality.get().unwrap_or(1.)
    }

    /// Whether the timeline contains any local model spaces.
    #[inline]
    pub fn uses_spatial_raster(&self) -> bool {
        self.scene_capabilities().contains(SceneCapabilities::HAS_SPATIAL_RASTER)
    }

    /// Invalidate the cached frame, forcing the next evaluation to rebuild it.
    pub fn invalidate_frame_cache(&self) {
        // Every in-place mutation of this document funnels through here, which
        // makes this the one place a driver can learn that the pixels at a given
        // time may now differ. `FrameSignature` carries the value so a raster
        // dedup cannot serve a stale frame after an edit.
        self.eval_caches.content_epoch.set(self.eval_caches.content_epoch.get() + 1);
        // All per-frame caches (including the recycled scene buffer, the static
        // flags, the env plan and lazy scene flags) reset in O(1) in one place.
        self.eval_caches.clear();
        self.layout_children_cache.borrow_mut().clear();
        self.layout_engine.invalidate_cache();
        // Drop the pooled frame environment: timeline mutation may change the
        // injected key set (referenced roots, variable tracks, modifiers), and
        // every mutation funnels through here, so this single line restores
        // fresh-build semantics for the env pool.
        *self.env_pool.borrow_mut() = None;
        // Shape memos (vector-path Arc sharing, the polygon centroid, the
        // `shape_type` switch verdict and the shape-command memo) key on one
        // World epoch: every mutation funnels through this invalidation, so the
        // single bump is the whole memo-invalidation point (no per-entity loop).
        self.world.bump_shape_epoch();
    }

    /// Lightweight invalidation for pointer/pose interaction ticks.
    ///
    /// Bumps `content_epoch` and drops only `frame_cache` and `transform_cache`,
    /// preserving structural caches and the last-painted `hit_regions` so rapid
    /// same-frame `pointermove` + `click` sequences never wipe hit targets.
    pub fn invalidate_interaction_frame(&self) {
        self.eval_caches.content_epoch.set(self.eval_caches.content_epoch.get() + 1);
        self.eval_caches.frame_cache.borrow_mut().take();
        self.eval_caches.transform_cache.borrow_mut().clear();
    }

    /// The document's mutation epoch, current for this timeline. Two reads with
    /// no mutation between them return the same value; any edit that invalidates
    /// the scene cache also moves this, which is what makes it safe to name a
    /// rendered frame by it (`frame_signature::FrameSignature`).
    ///
    /// Note it is per-`Timeline`, not global: a newly built document restarts at
    /// 0, so a driver that can swap documents needs its own generation counter
    /// alongside it.
    pub fn content_epoch(&self) -> u64 {
        self.eval_caches.content_epoch.get()
    }

    /// Returns a reference to the audio segments collected during build.
    pub fn audio_segments(&self) -> &[AudioSegment] {
        &self.audio_segments
    }

    /// Look up the clip declared by an Audio actor.
    pub fn audio_segment_for_actor(&self, actor: EntityId) -> Option<&AudioSegment> {
        self.audio_segments.iter().find(|segment| segment.actor_id == Some(actor))
    }

    /// Return runtime diagnostics produced during the most recent frame
    /// evaluation (modifier errors, etc.). Empty if evaluation succeeded
    /// without issues.
    pub fn runtime_diagnostics(&self) -> Vec<crate::diagnostics::Diagnostic> {
        self.eval_caches.runtime_diagnostics.borrow().clone()
    }

    /// Clear runtime diagnostics. Called automatically at the start of each
    /// `evaluate()` call.
    pub fn clear_runtime_diagnostics(&self) {
        self.eval_caches.runtime_diagnostics.borrow_mut().clear();
    }

    /// Returns the name of the currently active colorscheme.
    pub fn colorscheme_name(&self) -> &str {
        &self.colorscheme.name
    }

    /// Returns the configured named export preset, if any.
    pub fn export_preset(&self) -> Option<&str> {
        self.export_preset.as_deref()
    }

    /// Returns the authored logical canvas size, if configured.
    pub fn configured_canvas_size(&self) -> Option<(u32, u32)> {
        self.canvas_size
    }

    /// Returns the logical dimensions used to lay out the document.
    pub fn canvas_dimensions(&self) -> crate::timeline::SceneDimensions {
        self.canvas_size.map_or_else(Default::default, |(width, height)| {
            crate::timeline::SceneDimensions { width, height }
        })
    }

    /// Returns the appropriate default color for a primitive type and property,
    /// based on the current colorscheme.
    pub fn get_default_color(
        &self,
        primitive: &dyn crate::primitives::Primitive,
        caps: &ActorCaps,
        property: &str,
    ) -> Option<[f32; 4]> {
        self.colorscheme.default_color_for_primitive(primitive, caps, property)
    }

    /// Compute the world-space affine transform for a given actor at the given time.
    ///
    /// Walks the scene-graph from the root to the target actor, accumulating
    /// position (resolved through `resolve_bound_position`), rotation, scale,
    /// and motion offset — exactly matching the renderer's transform chain.
    pub fn actor_world_affine(
        &self,
        label: &str,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
    ) -> Option<kurbo::Affine> {
        let Some(target_id) = self.world.get_id(label) else {
            let (owner_label, slot) = label.rsplit_once(".faces.")?;
            let owner_id = self.world.get_id(owner_label)?;
            let face_local = self.virtual_face_local_affine(
                owner_id,
                slot,
                time_ms,
                crate::timeline::modifiers::FrameOverridesRef::Empty,
            )?;
            let owner_affine = self.actor_world_affine(owner_label, time_ms, scene_dimensions)?;
            return Some(owner_affine * face_local);
        };
        let path = self.find_path_ids_to_actor(target_id)?;

        let mut parent_transform = kurbo::Affine::IDENTITY;
        let mut current_layout_positions: Arc<layout::LayoutPositions> =
            layout::empty_layout_positions();

        for node_id in path {
            let placement_mode = self
                .world
                .geometry(node_id)
                .placement_mode
                .get(time_ms, PlacementMode::LayoutManaged);
            let mut base_position = self.world.geometry(node_id).position.get(time_ms, [0.0, 0.0]);

            if !current_layout_positions.is_empty()
                && let Some(layout_pos) = current_layout_positions.get_by_id(node_id)
                && placement_mode == PlacementMode::LayoutManaged
            {
                base_position = *layout_pos;
            }

            let motion_offset = self.world.geometry(node_id).motion_offset.get(time_ms, [0.0, 0.0]);
            let rotation = self.world.geometry(node_id).rotation.get(time_ms, 0.0) as f64;
            let scale = self.world.geometry(node_id).scale.get(time_ms, 1.0) as f64;
            let own_linear = self
                .spatial_local_affine(
                    node_id,
                    time_ms,
                    crate::timeline::modifiers::FrameOverridesRef::Empty,
                )
                .unwrap_or(kurbo::Affine::IDENTITY)
                * kurbo::Affine::rotate(rotation)
                * kurbo::Affine::scale(scale);
            let position = self.resolve_entity_position(
                node_id,
                base_position,
                time_ms,
                parent_transform,
                own_linear,
                scene_dimensions,
                crate::timeline::modifiers::FrameOverridesRef::Empty,
            );

            parent_transform = parent_transform
                * kurbo::Affine::translate((
                    position[0] as f64 + motion_offset[0] as f64,
                    position[1] as f64 + motion_offset[1] as f64
                        - self.elevation(node_id, time_ms, None),
                ))
                * own_linear;

            // Compute layout positions for this node's children (needed for next iteration)
            if self.is_dynamic_layout_container(node_id) {
                current_layout_positions = self.compute_animated_layout(node_id, time_ms);
            } else if !current_layout_positions.is_empty() {
                current_layout_positions = layout::empty_layout_positions();
            }
        }

        Some(parent_transform)
    }

    /// Find the path of entity IDs from a root node down to `target` in O(depth)
    /// by walking `hierarchy(id).parent` upward. Returns `None` if `target` is
    /// not attached to a root or a cycle is encountered.
    pub(crate) fn find_path_ids_to_actor(&self, target: EntityId) -> Option<Vec<EntityId>> {
        if !self.world.exists(target) {
            return None;
        }
        let mut path = Vec::new();
        let mut current = target;
        let max_depth = self.world.tracks.len();
        loop {
            path.push(current);
            if path.len() > max_depth {
                return None;
            }
            match self.world.hierarchy(current).parent {
                Some(parent) => current = parent,
                None => {
                    if !*self.world.is_root.get(current) {
                        return None;
                    }
                    path.reverse();
                    return Some(path);
                },
            }
        }
    }

    /// Find the path of actor labels from a root node down to `target` in O(depth).
    #[allow(dead_code)] // Retained for label-boundary callers/tests; hot paths use `find_path_ids_to_actor`.
    pub(crate) fn find_path_to_actor(&self, target: &str) -> Option<Vec<String>> {
        let target_id = self.world.get_id(target)?;
        let ids = self.find_path_ids_to_actor(target_id)?;
        ids.into_iter().map(|id| self.world.label(id).map(str::to_string)).collect()
    }
}

impl Default for Timeline {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for Timeline {
    fn clone(&self) -> Self {
        Self {
            world: Arc::clone(&self.world),
            background_color: self.background_color.clone(),
            env: self.env.clone(),
            block_scope: self.block_scope.clone(),
            build_loop_scopes: self.build_loop_scopes.clone(),
            build_loop_let_captures: self.build_loop_let_captures.clone(),
            build_plan_ownership: self.build_plan_ownership.clone(),
            snapshot_ids: self.snapshot_ids.clone(),
            pending_relative_bindings: self.pending_relative_bindings.clone(),
            deferred_build: self.deferred_build.clone(),
            primitive_registry: Arc::clone(&self.primitive_registry),
            behavior_registry: Arc::clone(&self.behavior_registry),
            extensions: self.extensions.clone(),
            env_base: Arc::clone(&self.env_base),
            env_pool: std::cell::RefCell::new(None),
            modifiers: self.modifiers.clone(),
            frame_written_vars: Arc::clone(&self.frame_written_vars),
            modifier_programs: self.modifier_programs.clone(),
            compiled_modifiers: self.compiled_modifiers.clone(),
            modifier_written_targets: Arc::clone(&self.modifier_written_targets),
            modifier_layout_targets: Arc::clone(&self.modifier_layout_targets),
            pose_defs: self.pose_defs.clone(),
            pose_targets: self.pose_targets.clone(),
            on_events: self.on_events.clone(),
            colorscheme: self.colorscheme.clone(),
            style_preset: self.style_preset.clone(),
            theme_catalog: self.theme_catalog.clone(),
            export_preset: self.export_preset.clone(),
            configured_bg_color: self.configured_bg_color,
            canvas_size: self.canvas_size,
            declared_duration_s: self.declared_duration_s,
            tail_seconds: self.tail_seconds,
            max_authored_marker_ms: self.max_authored_marker_ms,
            current_block_max_end_ms: self.current_block_max_end_ms,
            default_easing: self.default_easing,
            active_block_timing: self.active_block_timing,
            active_block_birth_index: self.active_block_birth_index,
            local_time_scope_end_ms: self.local_time_scope_end_ms,
            plan_clock_rate: self.plan_clock_rate,
            compiling_particle_clip: self.compiling_particle_clip,
            resolved_markers: self.resolved_markers.clone(),
            named_cues: self.named_cues.clone(),
            next_auto_color_index: self.next_auto_color_index,
            layout_children_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
            layout_engine: LayoutEngine::new(),
            has_evolve_tracks: self.has_evolve_tracks,
            seamless_loop: self.seamless_loop,
            beat_ms: self.beat_ms,
            cli_defines: self.cli_defines.clone(),
            asset_cache: Arc::clone(&self.asset_cache),
            font_context: Arc::clone(&self.font_context),
            build_quality: self.build_quality,
            default_opacity: self.default_opacity,
            camera_persistent: self.camera_persistent,
            pause_points: self.pause_points.clone(),
            text_compiler: self.text_compiler.clone(),
            eval_caches: EvalCaches::default(),
            camera: self.camera.clone(),
            modifiers_address_camera: self.modifiers_address_camera,
            modifiers_write_solo: self.modifiers_write_solo,
            modifiers_read_pointer: self.modifiers_read_pointer,
            modifiers_read_time: self.modifiers_read_time,
            variable_tracks: Arc::clone(&self.variable_tracks),
            variable_tracks_monotonic_ms: self.variable_tracks_monotonic_ms,
            runtime_input_names: self.runtime_input_names.clone(),
            runtime_input_specs: self.runtime_input_specs.clone(),
            work_input_schema: self.work_input_schema.clone(),
            effective_work_inputs: self.effective_work_inputs.clone(),
            referenced_roots: self.referenced_roots.as_ref().map(Arc::clone),
            stats_used: self.stats_used,
            is_animating_used: self.is_animating_used,
            faces_referenced: self.faces_referenced,
            declared_face_hosts: self.declared_face_hosts.clone(),
            wildcard_actors: Arc::clone(&self.wildcard_actors),
            frame_wildcard_actors: Arc::clone(&self.frame_wildcard_actors),
            has_opaque_frame_calls: self.has_opaque_frame_calls,
            referenced_properties: Arc::clone(&self.referenced_properties),
            audio_segments: self.audio_segments.clone(),
            action_events: self.action_events.clone(),
            plot_path_cache: std::collections::HashMap::new(),
            modifier_cache: self.modifier_cache.clone(),
        }
    }
}

impl Timeline {
    /// Cheaply clone this compiled `Timeline` for read-only frame evaluation on
    /// a background worker thread (continuous playback lookahead or pipelined
    /// export).
    ///
    /// Shares the immutable compiled `Arc<World>` and `Arc<variable_tracks>`
    /// (O(1) refcount bumps), starts with fresh thread-local `EvalCaches`, and
    /// **preserves `TimelineInstanceId` and `content_epoch`** so GPU
    /// `StaticSpanHint` and retained-layer caches stay warm across worker and
    /// foreground evaluations.
    pub fn clone_for_eval(&self) -> Self {
        let mut cloned = self.clone();
        cloned.eval_caches.instance_id = self.eval_caches.instance_id;
        cloned.eval_caches.content_epoch.set(self.eval_caches.content_epoch.get());
        cloned
    }

    /// Evaluate a single frame and return a self-contained [`EvaluatedFrame`]
    /// carrying the encoded `Scene`, painted hit regions, and runtime
    /// diagnostics.
    pub fn evaluate_frame_bundle(
        &self,
        time_s: f64,
        dimensions: crate::timeline::SceneDimensions,
        debug_options: crate::timeline::DebugRenderOptions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
    ) -> crate::timeline::EvaluatedFrame {
        let scene = self.evaluate_with_debug(time_s, dimensions, debug_options, filter_backend);
        let hit_regions = if debug_options.compute_hit_regions {
            self.painted_hit_regions()
        } else {
            Vec::new()
        };
        let diagnostics = self.runtime_diagnostics();
        crate::timeline::EvaluatedFrame {
            scene,
            hit_regions,
            diagnostics,
        }
    }
}

#[cfg(test)]
mod clone_for_eval_tests {
    use super::*;
    use crate::timeline::{DebugRenderOptions, SceneDimensions};

    #[test]
    fn clone_for_eval_shares_arcs_preserves_instance_id_and_cow_detaches() {
        let src = r#"
let x = 10
r: Rect { size: (40, 20), color: red }
#1s
x = 20
r.at = (100, 0) [0.5s]
"#;
        let stmts = crate::test_support::parse(src);
        let mut tl = Timeline::build(&stmts);

        let worker = tl.clone_for_eval();
        let regular_clone = tl.clone();

        // Shares Arc<World> and Arc<variable_tracks>
        assert!(Arc::ptr_eq(&tl.world, &worker.world));
        assert!(Arc::ptr_eq(&tl.variable_tracks, &worker.variable_tracks));

        // Preserves TimelineInstanceId & content_epoch on clone_for_eval,
        // while regular clone gets a fresh instance_id.
        assert_eq!(tl.eval_caches.instance_id, worker.eval_caches.instance_id);
        assert_eq!(tl.content_epoch(), worker.content_epoch());
        assert_ne!(tl.eval_caches.instance_id, regular_clone.eval_caches.instance_id);

        // Evaluate bundle on worker matches main timeline
        let dims = SceneDimensions {
            width: 320,
            height: 180,
        };
        let opts = DebugRenderOptions {
            compute_hit_regions: true,
            ..Default::default()
        };
        let mut fb1 = None;
        let bundle = worker.evaluate_frame_bundle(0.5, dims, opts, &mut fb1);
        let mut fb2 = None;
        let main_scene = tl.evaluate_with_debug(0.5, dims, opts, &mut fb2);
        assert_eq!(bundle.scene.draws().len(), main_scene.draws().len());
        assert_eq!(bundle.hit_regions.len(), tl.painted_hit_regions().len());
        assert!(bundle.diagnostics.is_empty());

        // Mutating original via world_mut() CoW-detaches without affecting worker
        let worker_count_before = worker.world().tracks.len();
        let _ = tl.world_mut().spawn("extra", "Rect");
        assert!(!Arc::ptr_eq(&tl.world, &worker.world));
        assert_eq!(worker.world().tracks.len(), worker_count_before);
        assert_eq!(tl.world().tracks.len(), worker_count_before + 1);
    }
}
