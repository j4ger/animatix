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
        }
    }

    /// Select renderer-owned depth layers for capable presentation backends.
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

    /// Whether the timeline contains any orthographic model spaces.
    pub fn uses_spatial_raster(&self) -> bool {
        if let Some(has_spatial) = self.eval_caches.has_spatial_raster.get() {
            return has_spatial;
        }
        let has_spatial = self.world.tracks.iter().any(|(_, id)| {
            self.world
                .geometry(id)
                .projection
                .as_ref()
                .is_some_and(|model| model.is_space())
        });
        self.eval_caches.has_spatial_raster.set(Some(has_spatial));
        has_spatial
    }

    /// Invalidate the cached frame, forcing the next evaluation to rebuild it.
    pub fn invalidate_frame_cache(&self) {
        // Every in-place mutation of this document funnels through here, which
        // makes this the one place a driver can learn that the pixels at a given
        // time may now differ. `FrameSignature` carries the value so a raster
        // dedup cannot serve a stale frame after an edit.
        self.eval_caches.content_epoch.set(self.eval_caches.content_epoch.get() + 1);
        self.refresh_blend_used();
        self.refresh_camera_used();
        // All per-frame caches (including the recycled scene buffer, the static
        // flags, the env plan and the bounds registry) reset in one place.
        self.eval_caches.clear();
        self.layout_children_cache.borrow_mut().clear();
        self.layout_engine.invalidate_cache();
        // Drop the pooled frame environment: timeline mutation may change the
        // injected key set (referenced roots, variable tracks, modifiers), and
        // every mutation funnels through here, so this single line restores
        // fresh-build semantics for the env pool.
        *self.env_pool.borrow_mut() = None;
        // Per-track hot-path memos (vector-path Arc sharing) key on this
        // epoch: every mutation funnels through this invalidation, so the
        // bump is the single memo-invalidation point.
        for (_, id) in self.world.tracks.iter() {
            let Some(shape) = self.world.shape.get(id) else {
                continue;
            };
            shape.vector_paths_epoch.set(shape.vector_paths_epoch.get().wrapping_add(1));
            shape.shape_type_switches.set(None);
        }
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
        let path = self.find_path_to_actor(label)?;

        let mut parent_transform = kurbo::Affine::IDENTITY;
        let mut current_layout_positions: Arc<layout::LayoutPositions> =
            layout::empty_layout_positions();

        for node_label in &path {
            let node_id = self.world.get_id(node_label)?;

            let placement_mode = self
                .world
                .geometry(node_id)
                .placement_mode
                .get(time_ms, PlacementMode::LayoutManaged);
            let mut base_position = self.world.geometry(node_id).position.get(time_ms, [0.0, 0.0]);

            if self.dynamic_layout
                && let Some(layout_pos) = current_layout_positions.get_by_id(node_id)
                && placement_mode == PlacementMode::LayoutManaged
            {
                base_position = *layout_pos;
            }

            let binding = self
                .world
                .geometry(node_id)
                .position_binding
                .get(time_ms, PositionBinding::Absolute);
            let position =
                resolve_bound_position(binding, base_position, parent_transform, scene_dimensions);
            let motion_offset = self.world.geometry(node_id).motion_offset.get(time_ms, [0.0, 0.0]);
            let rotation = self.world.geometry(node_id).rotation.get(time_ms, 0.0) as f64;
            let scale = self.world.geometry(node_id).scale.get(time_ms, 1.0) as f64;

            parent_transform = parent_transform
                * kurbo::Affine::translate((
                    position[0] as f64 + motion_offset[0] as f64,
                    position[1] as f64 + motion_offset[1] as f64
                        - self.elevation(node_id, time_ms, None),
                ))
                * self
                    .spatial_local_affine(node_id, time_ms, None)
                    .unwrap_or(kurbo::Affine::IDENTITY)
                * kurbo::Affine::rotate(rotation)
                * kurbo::Affine::scale(scale);

            // Compute layout positions for this node's children (needed for next iteration)
            if self.dynamic_layout {
                if let Some(metadata) = self.world.container_layout.get(node_id) {
                    let layout_children = self.layout_children_for(node_id);
                    current_layout_positions = self.layout_engine.compute_layout_for_time(
                        node_id,
                        metadata,
                        &layout_children,
                        time_ms,
                        &self.world,
                    );
                } else {
                    current_layout_positions = layout::empty_layout_positions();
                }
            }
        }

        Some(parent_transform)
    }

    /// Find the path of actor labels from a root node down to `target`.
    pub(crate) fn find_path_to_actor(&self, target: &str) -> Option<Vec<String>> {
        for &root in self.world.root_entities() {
            let label = self.world.label(root)?;
            if let Some(path) = self.find_path_from(label, target) {
                return Some(path);
            }
        }
        None
    }

    pub(crate) fn find_path_from(&self, current: &str, target: &str) -> Option<Vec<String>> {
        if current == target {
            return Some(vec![current.to_string()]);
        }
        let id = self.world.get_id(current)?;
        for &child in &self.world.hierarchy(id).children {
            let Some(child_label) = self.world.label(child) else {
                continue;
            };
            if let Some(mut path) = self.find_path_from(child_label, target) {
                path.insert(0, current.to_string());
                return Some(path);
            }
        }
        None
    }
}

impl Default for Timeline {
    fn default() -> Self {
        Self::new()
    }
}
