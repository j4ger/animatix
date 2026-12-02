//! Frame encoding: background fill, then root subtrees.

use super::frame::FrameEvaluation;
use super::*;

impl Timeline {
    /// Encode the frame: background fill, then every root subtree
    /// (static-subtree fast path or full node evaluation).
    pub(super) fn render_frame_roots(
        &self,
        state: &mut FrameEvaluation<'_>,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
    ) {
        let bg = peniko::Color::new([
            state.bg_color[0],
            state.bg_color[1],
            state.bg_color[2],
            state.bg_color[3],
        ]);
        state.scene.fill(
            peniko::Fill::NonZero,
            kurbo::Affine::IDENTITY,
            bg,
            None,
            &kurbo::Rect::new(
                0.0,
                0.0,
                state.scene_dimensions.width as f64,
                state.scene_dimensions.height as f64,
            ),
        );

        let mut program_items = if state.collect_items {
            Some(Vec::new())
        } else {
            None
        };
        if self.camera.follows.end().is_some() {
            state.camera_follow_aim = self.apply_camera_follow(
                state.time_ms,
                state.scene_dimensions,
                &mut state.overrides,
                state.frame_env.as_ref(),
                state.collect_items.then_some(&mut state.camera_follow_points),
            );
        }
        let frame = crate::primitives::RenderFrame {
            time_ms: state.time_ms,
            scene_dimensions: state.scene_dimensions,
            debug_options: state.debug_options,
            overrides: &state.overrides,
            frame_env: state.frame_env.as_ref(),
            paint_omissions: state.paint_omissions,
        };
        // Sampling includes interleaved Vello encoding (see `stage::ENCODE_SCENE`).
        let _sample_stage = crate::perf::ScopedStage::new(crate::perf::stage::SAMPLE);
        {
            let mut out = crate::primitives::RenderOutputs {
                scene: &mut state.scene,
                hit_regions: &mut state.hit_regions,
                program_items: &mut program_items,
                filter_backend: &mut *filter_backend,
            };
            // Modifiers have already set camera overrides. Apply them to roots,
            // never to the background; roots have no layout parent.
            let empty_positions = crate::timeline::layout::empty_layout_positions();
            let camera = self.camera_used.get().then(|| {
                self.camera.sample(
                    state.time_ms,
                    state.scene_dimensions,
                    state.overrides.get(crate::timeline::camera::CAMERA_TARGET),
                )
            });
            // Unlike the whole-frame gate, the backend vetoes only effect roots.
            // Content-epoch changes invalidate cached roots.
            let backend_can_run = self.backend_can_run(out.filter_backend);
            // A pointer can visit an unbounded set of pixels. Persist only the
            // reusable frame and region encodings in the static-subtree cache.
            let point_pick = state.debug_options.compute_hit_regions
                && matches!(
                    state.debug_options.spatial_hits,
                    crate::timeline::SpatialHitMode::Pixel(_)
                );
            // Admit a held camera after two equal samples. Keep a single encoding
            // per root/key while it moves; compare the root affine again on lookup.
            let held = camera.is_some_and(|sample| {
                self.eval_caches.last_camera_affine.replace(Some(sample.full)) == Some(sample.full)
            });
            let base_allow_static = !point_pick
                && state.suppressed_actors.is_empty()
                && state.paint_omissions.is_empty()
                && state.transient_overrides.is_empty();
            for &root_id in self.world.root_entities() {
                if !self.world.exists(root_id) {
                    continue;
                }
                // `camera_follow: false` keeps a root subtree fixed (e.g. HUDs); nested
                // actors inherit the root transform, and nested opt-outs are
                // reported during build.
                let root_affine = camera.map_or(kurbo::Affine::IDENTITY, |camera| {
                    self.root_camera_affine(root_id, camera)
                });
                // A cached encoding cannot be re-transformed. Backend effect roots also
                // bypass it: pending filter composites live outside the cached scene.
                let root_has_effect_scope =
                    backend_can_run && self.subtree_has_effect_scope(root_id);
                let is_static = base_allow_static
                    && (camera.is_none() || held || root_affine == kurbo::Affine::IDENTITY)
                    && !root_has_effect_scope
                    && self.is_static_subtree_id(root_id);
                if is_static {
                    let cache_key =
                        (root_id, state.scene_dimensions, state.collect_items, state.debug_options);
                    self.render_static_root(
                        root_id,
                        root_affine,
                        cache_key,
                        state.collect_items,
                        state.debug_options,
                        &empty_positions,
                        &frame,
                        &mut out,
                    );
                } else {
                    // Deferred filters must be last; a late blit would otherwise cover
                    // later siblings. Use inline readback in that case.
                    let allow_pending = self.can_post_composite_filter(root_id);
                    self.evaluate_node_by_id(
                        root_id,
                        root_affine,
                        1.0,
                        &empty_positions, // shared empty: roots carry no layout parent
                        allow_pending,
                        &frame,
                        &mut out,
                    );
                }
            }
        }
        state.program_items = program_items;
    }

    /// Append a cached static root, or encode it once and cache its observations.
    #[allow(clippy::too_many_arguments)]
    fn render_static_root(
        &self,
        root_id: EntityId,
        root_affine: kurbo::Affine,
        cache_key: (EntityId, SceneDimensions, bool, DebugRenderOptions),
        collect_items: bool,
        debug_options: DebugRenderOptions,
        empty_positions: &crate::timeline::layout::LayoutPositions,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        let mut hit = false;
        {
            let cache = self.eval_caches.static_subtree_cache.borrow();
            if let Some((affine, cached_scene, cached_bounds, cached_items, cached_hit_regions)) =
                cache.get(&cache_key)
                && *affine == root_affine
            {
                out.scene.append(cached_scene, None);
                if !cached_bounds.is_empty() {
                    let mut table = self.eval_caches.precise_bounds.borrow_mut();
                    for &(slot, rect) in cached_bounds {
                        table.write(slot, rect);
                    }
                }
                if debug_options.compute_hit_regions && !cached_hit_regions.is_empty() {
                    out.hit_regions.extend(cached_hit_regions.iter().cloned());
                }
                if let Some(items) = out.program_items.as_mut()
                    && !cached_items.is_empty()
                {
                    items.reserve(cached_items.len());
                    items.extend(cached_items.iter().cloned());
                }
                hit = true;
            }
        }
        if hit {
            return;
        }
        let mut temp_scene = crate::scene::Scene::new();
        // Newly written bounds slots belong to this subtree.
        let subtree_written_before = self.eval_caches.precise_bounds.borrow().written.len();
        let mut subtree_items_slot = if collect_items {
            Some(Vec::new())
        } else {
            None
        };
        let subtree_hits_before = out.hit_regions.len();
        out.with_scene_and_items(&mut temp_scene, &mut subtree_items_slot, |temp_out| {
            self.evaluate_node_by_id(
                root_id,
                root_affine,
                1.0,
                empty_positions,
                true,
                frame,
                temp_out,
            );
        });
        let subtree_items = subtree_items_slot.take().unwrap_or_default();
        if let Some(items) = out.program_items.as_mut() {
            items.extend(subtree_items.iter().cloned());
        }
        let new_hit_regions: Vec<crate::timeline::HitRegion<EntityId>> =
            if debug_options.compute_hit_regions {
                out.hit_regions[subtree_hits_before..].to_vec()
            } else {
                Vec::new()
            };
        out.scene.append(&temp_scene, None);
        let new_bounds: Vec<(u32, kurbo::Rect)> =
            self.eval_caches.precise_bounds.borrow().pairs_from(subtree_written_before);
        self.eval_caches.static_subtree_cache.borrow_mut().insert(
            cache_key,
            (root_affine, temp_scene, new_bounds, subtree_items, new_hit_regions),
        );
    }

    /// Whether the subtree can reach the backend (content or backdrop filters). Such
    /// encodings are not self-contained when effects use pending composites.
    fn subtree_has_effect_scope(&self, id: EntityId) -> bool {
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
