//! Frame encoding: background fill, then root subtrees (with static-run coalescing).

use std::hash::{Hash, Hasher};

use super::frame::FrameEvaluation;
use super::*;
use crate::scene::StaticSpanHint;
use crate::timeline::caches::{
    DeterministicHasher, RootSpanState, StaticRunEntry, StaticRunKey, affine_bits_norm,
    hash_entity_slice, norm_f32_bits, norm_f64_bits,
};
use crate::timeline::{ConnectorEndpoint, PositionBinding, TrackAccessor};

#[derive(Clone, Copy)]
enum StaticSpanKind {
    Prefix = 0,
    Suffix = 1,
}

/// Hash one contiguous static segment (at root level or inside an unisolated static-shell container)
/// for deterministic `StaticSpanHint` signatures.
pub(super) fn span_segment_hash(
    parent: Option<EntityId>,
    first_idx: usize,
    len: usize,
    ordered_entities_hash: u64,
    layout_hash: u64,
    opacity_bits: u32,
    outer_affine_bits: Option<[u64; 6]>,
) -> u64 {
    let mut h = DeterministicHasher::new();
    match parent {
        Some(id) => {
            h.write_u8(1);
            h.write_u32(id.0);
        },
        None => h.write_u8(0),
    }
    h.write_usize(first_idx);
    h.write_usize(len);
    h.write_word(ordered_entities_hash);
    h.write_word(layout_hash);
    h.write_u32(opacity_bits);
    outer_affine_bits.hash(&mut h);
    h.finish()
}

impl Timeline {
    /// Construct a [`StaticRunKey`] capturing timeline raster/spatial flags alongside run parameters.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_static_run_key(
        &self,
        parent: Option<EntityId>,
        first_idx: usize,
        len: usize,
        ordered_entities_hash: u64,
        layout_hash: u64,
        dimensions: SceneDimensions,
        collect_items: bool,
        debug_options: DebugRenderOptions,
        opacity_bits: u32,
        merge_bg: bool,
        bg_bits: [u32; 4],
        outer_affine_bits: Option<[u64; 6]>,
    ) -> StaticRunKey {
        StaticRunKey {
            parent,
            first_idx,
            len,
            ordered_entities_hash,
            layout_hash,
            dimensions,
            collect_items,
            debug_options,
            solo_active: self.eval_caches.solo_active.get(),
            opacity_bits,
            merge_bg,
            bg_bits,
            outer_affine_bits,
            gpu_spatial: self.eval_caches.gpu_spatial.get(),
            raster_scale_bits: self.eval_caches.raster_scale.get().map(norm_f64_bits),
            spatial_quality_bits: self.eval_caches.spatial_quality.get().map(norm_f64_bits),
        }
    }

    /// Replay a cached [`StaticRunEntry`], optionally transforming local draws, bounds, and items
    /// into world space by `replay_transform`.
    pub(super) fn replay_static_run_entry(
        &self,
        entry: &StaticRunEntry,
        replay_transform: Option<kurbo::Affine>,
        dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        if let (Some(xf), Some(ub)) = (replay_transform, entry.union_bounds)
            && !self.eval_caches.capturing_subtree.get()
        {
            let wb = transform_rect_bbox(&xf, ub);
            if wb.x1 + 100.0 <= 0.0
                || wb.x0 - 100.0 >= f64::from(dimensions.width)
                || wb.y1 + 100.0 <= 0.0
                || wb.y0 - 100.0 >= f64::from(dimensions.height)
            {
                return;
            }
        }
        // When `out.scene` is empty and `replay_transform` is `None` (root 0 run with merged bg),
        // `Scene::append` hits `Arc::clone` in O(1) with zero draw copying.
        out.scene.append(&entry.scene, replay_transform);
        if !entry.bounds.is_empty() {
            let mut table = self.eval_caches.precise_bounds.borrow_mut();
            if let Some(xf) = replay_transform {
                for &(slot, rect) in &entry.bounds {
                    table.write(slot, transform_rect_bbox(&xf, rect));
                }
            } else {
                for &(slot, rect) in &entry.bounds {
                    table.write(slot, rect);
                }
            }
        }
        if debug_options.compute_hit_regions && !entry.hit_regions.is_empty() {
            out.hit_regions.extend(entry.hit_regions.iter().cloned());
        }
        if let Some(items) = out.program_items.as_mut()
            && !entry.items.is_empty()
        {
            items.reserve(entry.items.len());
            if let Some(xf) = replay_transform {
                items.extend(entry.items.iter().map(|item| {
                    let mut mapped = item.clone();
                    mapped.transform = xf * mapped.transform;
                    mapped
                }));
            } else {
                items.extend(entry.items.iter().cloned());
            }
        }
    }

    /// Encode the frame: background fill, then every root subtree
    /// (coalesced static-run fast path, static-subtree fast path, or full node evaluation).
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
        let bg_bits = state.bg_color.map(norm_f32_bits);
        let bg_rect = kurbo::Rect::new(
            0.0,
            0.0,
            state.scene_dimensions.width as f64,
            state.scene_dimensions.height as f64,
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
                &mut state.frame_overrides.0,
                state.frame_env.as_ref(),
                state.collect_items.then_some(&mut state.camera_follow_points),
            );
        }
        let frame = crate::primitives::RenderFrame {
            time_ms: state.time_ms,
            scene_dimensions: state.scene_dimensions,
            debug_options: state.debug_options,
            overrides: crate::timeline::modifier_runtime::ir::FrameOverridesRef::from(
                &state.frame_overrides.0,
            ),
            frame_env: state.frame_env.as_ref(),
            paint_omissions: state.paint_omissions,
        };
        // Sampling includes interleaved Vello encoding (see `stage::ENCODE_SCENE`).
        let _sample_stage = crate::perf::ScopedStage::new(crate::perf::stage::SAMPLE);
        let prev_collecting = self.eval_caches.collecting_items.replace(state.collect_items);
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
            let camera = self.is_camera_used().then(|| {
                self.camera.sample(
                    state.time_ms,
                    state.scene_dimensions,
                    state
                        .frame_overrides
                        .0
                        .get(&self.world, crate::timeline::camera::CAMERA_TARGET),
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
                && !self.eval_caches.solo_active.get()
                && state.suppressed_actors.is_empty()
                && state.paint_omissions.is_empty()
                && state.transient_overrides.is_empty();
            let allow_container_runs = base_allow_static
                && !self.eval_caches.solo_active.get()
                && !self.eval_caches.capturing_subtree.get();
            let prev_allow_runs = self.eval_caches.replace_allow_static_runs(allow_container_runs);

            let raw_roots = self.world.root_entities();
            let ordered_roots = self.ordered_siblings(raw_roots, frame.time_ms, frame.overrides);
            self.encode_root_list(
                &ordered_roots,
                camera,
                held,
                backend_can_run,
                base_allow_static,
                bg,
                bg_bits,
                bg_rect,
                state.scene_dimensions,
                state.collect_items,
                state.debug_options,
                &empty_positions,
                &frame,
                &mut out,
            );
            self.eval_caches.replace_allow_static_runs(prev_allow_runs);
        }
        self.eval_caches.collecting_items.set(prev_collecting);
        state.program_items = program_items;
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_root_list(
        &self,
        roots: &[EntityId],
        camera: Option<crate::timeline::camera::CameraFrame>,
        held: bool,
        backend_can_run: bool,
        base_allow_static: bool,
        bg: peniko::Color,
        bg_bits: [u32; 4],
        bg_rect: kurbo::Rect,
        dimensions: SceneDimensions,
        collect_items: bool,
        debug_options: DebugRenderOptions,
        empty_positions: &crate::timeline::layout::LayoutPositions,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        let classify_root = |root_id: EntityId| -> Option<(kurbo::Affine, bool)> {
            if !self.world.exists(root_id) {
                return None;
            }
            let root_affine =
                camera.map_or(kurbo::Affine::IDENTITY, |cam| self.root_camera_affine(root_id, cam));
            let root_has_effect_scope = backend_can_run && self.subtree_has_effect_scope(root_id);
            let is_static = base_allow_static
                && (camera.is_none() || held || root_affine == kurbo::Affine::IDENTITY)
                && !root_has_effect_scope
                && self.is_static_subtree_id(root_id)
                && self.subtree_active_from_origin(root_id);
            Some((root_affine, is_static))
        };

        let allow_hints = base_allow_static
            && !self.eval_caches.solo_active.get()
            && !self.eval_caches.capturing_subtree.get();
        self.eval_caches.begin_root_spans(allow_hints);
        let mut bg_emitted = false;
        let mut idx = 0;
        while idx < roots.len() {
            let root_id = roots[idx];
            let Some((root_affine, is_static)) = classify_root(root_id) else {
                idx += 1;
                continue;
            };
            if is_static {
                let mut run_end = idx + 1;
                let mut all_identity = root_affine == kurbo::Affine::IDENTITY;
                while run_end < roots.len() {
                    match classify_root(roots[run_end]) {
                        Some((aff, true)) => {
                            all_identity &= aff == kurbo::Affine::IDENTITY;
                            run_end += 1;
                        },
                        _ => break,
                    }
                }
                let run_len = run_end - idx;
                let entities_hash = hash_entity_slice(&roots[idx..run_end]);
                let outer_affine_bits =
                    (!all_identity).then(|| camera.map(|cam| affine_bits_norm(cam.full))).flatten();
                let start_draw = out.scene.draws().len();
                if run_len >= 2 && !self.eval_caches.solo_active.get() {
                    let merge_bg = !bg_emitted;
                    let run_key = self.build_static_run_key(
                        None,
                        idx,
                        run_len,
                        entities_hash,
                        0,
                        dimensions,
                        collect_items,
                        debug_options,
                        norm_f32_bits(1.0),
                        merge_bg,
                        bg_bits,
                        outer_affine_bits,
                    );
                    self.render_static_run(
                        &roots[idx..run_end],
                        camera,
                        run_key,
                        merge_bg.then_some((bg, bg_rect)),
                        collect_items,
                        debug_options,
                        empty_positions,
                        frame,
                        out,
                    );
                    if merge_bg {
                        bg_emitted = true;
                    }
                } else {
                    if !bg_emitted {
                        out.scene.fill_rect(
                            peniko::Fill::NonZero,
                            kurbo::Affine::IDENTITY,
                            bg,
                            None,
                            bg_rect,
                        );
                        bg_emitted = true;
                    }
                    let cache_key = (root_id, dimensions, collect_items, debug_options);
                    self.render_static_root(
                        root_id,
                        root_affine,
                        cache_key,
                        collect_items,
                        debug_options,
                        empty_positions,
                        frame,
                        out,
                    );
                }
                let end_draw = out.scene.draws().len();
                let seg_hash = span_segment_hash(
                    None,
                    idx,
                    run_len,
                    entities_hash,
                    0,
                    norm_f32_bits(1.0),
                    outer_affine_bits,
                );
                self.eval_caches.record_root_span_segment(
                    start_draw,
                    end_draw,
                    seg_hash,
                    all_identity,
                );
                idx = run_end;
                continue;
            }
            if !bg_emitted {
                out.scene.fill_rect(
                    peniko::Fill::NonZero,
                    kurbo::Affine::IDENTITY,
                    bg,
                    None,
                    bg_rect,
                );
                bg_emitted = true;
            }
            self.encode_dynamic_root(
                root_id,
                root_affine,
                camera,
                held,
                backend_can_run,
                allow_hints,
                empty_positions,
                frame,
                out,
            );
            idx += 1;
        }
        if !bg_emitted {
            out.scene
                .fill_rect(peniko::Fill::NonZero, kurbo::Affine::IDENTITY, bg, None, bg_rect);
        }
        if let Some(spans) = self.eval_caches.take_root_spans() {
            self.attach_static_span_hints(
                spans,
                camera,
                dimensions,
                debug_options,
                bg_bits,
                out.scene,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_dynamic_root(
        &self,
        root_id: EntityId,
        root_affine: kurbo::Affine,
        camera: Option<crate::timeline::camera::CameraFrame>,
        held: bool,
        backend_can_run: bool,
        allow_hints: bool,
        empty_positions: &crate::timeline::layout::LayoutPositions,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        // Deferred filters must be last; a late blit would otherwise cover
        // later siblings. Use inline readback in that case.
        let allow_pending = self.can_post_composite_filter(root_id);
        let can_unwrap_shell = allow_hints
            && (camera.is_none() || held || root_affine == kurbo::Affine::IDENTITY)
            && !(backend_can_run && self.world.caps(root_id).is_effect_scope())
            && self.is_unisolated_static_shell_node(root_id, frame.time_ms);
        if can_unwrap_shell {
            self.eval_caches
                .set_active_root_camera_identity(root_affine == kurbo::Affine::IDENTITY);
            self.evaluate_static_shell_node(
                root_id,
                root_affine,
                1.0,
                empty_positions,
                allow_pending,
                frame,
                out,
            );
        } else {
            let entered = self.eval_caches.enter_dynamic_span_scope();
            self.evaluate_node_by_id(
                root_id,
                root_affine,
                1.0,
                empty_positions, // shared empty: roots carry no layout parent
                allow_pending,
                frame,
                out,
            );
            self.eval_caches.exit_dynamic_span_scope(entered);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn attach_static_span_hints(
        &self,
        spans: RootSpanState,
        camera: Option<crate::timeline::camera::CameraFrame>,
        dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        bg_bits: [u32; 4],
        scene: &mut crate::scene::Scene,
    ) {
        let camera_bits = camera.map(|cam| affine_bits_norm(cam.full));
        if let Some(prefix) = spans.prefix
            && prefix.end_draw > 0
            && prefix.end_draw <= scene.draws().len()
        {
            let signature = self.static_span_signature(
                StaticSpanKind::Prefix,
                prefix.signature_hash,
                prefix.end_draw,
                dimensions,
                debug_options,
                Some(bg_bits),
                (!prefix.all_identity_camera).then_some(camera_bits).flatten(),
            );
            scene.set_static_prefix(Some(StaticSpanHint {
                len: prefix.end_draw,
                signature,
            }));
        }
        if spans.seen_dynamic
            && let Some(suffix) = spans.suffix
            && suffix.end_draw > suffix.start_draw
            && suffix.end_draw == scene.draws().len()
        {
            let draw_len = suffix.end_draw - suffix.start_draw;
            let signature = self.static_span_signature(
                StaticSpanKind::Suffix,
                suffix.signature_hash,
                draw_len,
                dimensions,
                debug_options,
                None,
                (!suffix.all_identity_camera).then_some(camera_bits).flatten(),
            );
            scene.set_static_suffix(Some(StaticSpanHint {
                len: draw_len,
                signature,
            }));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn static_span_signature(
        &self,
        kind: StaticSpanKind,
        segments_hash: u64,
        draw_len: usize,
        dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        bg_bits: Option<[u32; 4]>,
        camera_affine_bits: Option<[u64; 6]>,
    ) -> u64 {
        let mut hasher = DeterministicHasher::new();
        (kind as u8).hash(&mut hasher);
        self.eval_caches.instance_id.get().hash(&mut hasher);
        self.content_epoch().hash(&mut hasher);
        segments_hash.hash(&mut hasher);
        draw_len.hash(&mut hasher);
        dimensions.hash(&mut hasher);
        debug_options.hash(&mut hasher);
        bg_bits.hash(&mut hasher);
        camera_affine_bits.hash(&mut hasher);
        self.eval_caches.raster_scale.get().map(norm_f64_bits).hash(&mut hasher);
        self.eval_caches.gpu_spatial.get().hash(&mut hasher);
        self.eval_caches.spatial_quality.get().map(norm_f64_bits).hash(&mut hasher);
        hasher.finish()
    }

    /// Append a cached contiguous static root run (optionally including the initial
    /// background fill), or build and cache it once on miss.
    #[allow(clippy::too_many_arguments)]
    fn render_static_run(
        &self,
        run_roots: &[EntityId],
        camera: Option<crate::timeline::camera::CameraFrame>,
        run_key: StaticRunKey,
        merged_bg: Option<(peniko::Color, kurbo::Rect)>,
        collect_items: bool,
        debug_options: DebugRenderOptions,
        empty_positions: &crate::timeline::layout::LayoutPositions,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        let mut hit = false;
        {
            let cache = self.eval_caches.static_run_cache.borrow();
            if let Some(entry) = cache.get(&run_key) {
                self.replay_static_run_entry(entry, None, run_key.dimensions, debug_options, out);
                hit = true;
            }
        }
        if hit {
            return;
        }

        let mut run_scene = crate::scene::Scene::new();
        if let Some((bg, bg_rect)) = merged_bg {
            run_scene.fill_rect(peniko::Fill::NonZero, kurbo::Affine::IDENTITY, bg, None, bg_rect);
        }
        let written_before = self.eval_caches.precise_bounds.borrow().written.len();
        let mut run_items_slot = collect_items.then(Vec::new);
        let hits_before = out.hit_regions.len();
        let prev_allow = self.eval_caches.replace_allow_static_runs(false);
        let prev_spans = self.eval_caches.suspend_root_spans();
        out.with_scene_and_items(&mut run_scene, &mut run_items_slot, |run_out| {
            for &root_id in run_roots {
                let root_affine = camera
                    .map_or(kurbo::Affine::IDENTITY, |cam| self.root_camera_affine(root_id, cam));
                let cache_key = (root_id, run_key.dimensions, collect_items, debug_options);
                self.render_static_root(
                    root_id,
                    root_affine,
                    cache_key,
                    collect_items,
                    debug_options,
                    empty_positions,
                    frame,
                    run_out,
                );
            }
        });
        self.eval_caches.restore_root_spans(prev_spans);
        self.eval_caches.replace_allow_static_runs(prev_allow);

        let run_items = run_items_slot.take().unwrap_or_default();
        if let Some(items) = out.program_items.as_mut() {
            items.reserve(run_items.len());
            items.extend(run_items.iter().cloned());
        }
        let new_hit_regions = if debug_options.compute_hit_regions {
            out.hit_regions[hits_before..].to_vec()
        } else {
            Vec::new()
        };
        out.scene.append(&run_scene, None);
        let new_bounds = self.eval_caches.precise_bounds.borrow().pairs_from(written_before);
        self.eval_caches.static_run_cache.insert_bounded(
            run_key,
            StaticRunEntry {
                scene: run_scene,
                bounds: new_bounds,
                union_bounds: None,
                items: run_items,
                hit_regions: new_hit_regions,
            },
        );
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
        let mut subtree_items_slot = collect_items.then(Vec::new);
        let subtree_hits_before = out.hit_regions.len();
        let prev_allow = self.eval_caches.replace_allow_static_runs(false);
        let prev_spans = self.eval_caches.suspend_root_spans();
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
        self.eval_caches.restore_root_spans(prev_spans);
        self.eval_caches.replace_allow_static_runs(prev_allow);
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
            || caps.time_dependent
            || caps.is_effect_scope()
        {
            return false;
        }
        let geom = self.world.geometry(id);
        if geom.isolate_opacity || geom.projection.as_ref().is_some_and(|g| g.is_space()) {
            return false;
        }
        if self.world.actor_type(id) == "Boolean"
            || self.world.effects(id).is_some()
            || self.track_blend_mode(id, time_ms).is_some()
            || self.world.style(id).extras().is_some_and(|e| e.blend.is_some())
            || self.world.coordinate_frame.contains(id)
            || self.world.contact_casters.contains(id)
            || self.world.child_order.contains(id)
            || self.world.transcript.contains(id)
            || self.world.procedural_plot(id).is_some()
            || self.world.has_any_keyframes(id)
            || self.world.label(id).is_some_and(|l| self.is_targeted_by_modifier(l))
            || self.has_relative_position_binding(id)
            || self.shell_has_external_paint_target(id)
            || self
                .world
                .shape
                .get(id)
                .is_some_and(|s| s.from_anchor.is_some() || s.to_anchor.is_some())
        {
            return false;
        }
        true
    }

    fn shell_has_external_paint_target(&self, id: EntityId) -> bool {
        let Some(extras) = self.world.geometry(id).extras() else {
            return false;
        };
        let label = self.world.label(id).unwrap_or("");
        extras
            .callout_target
            .get_or_default(0)
            .is_some_and(|target| !target.is_empty() && target != label)
            || extras.connector_from.get_or_default(0).is_some_and(|ep| {
                matches!(ep, ConnectorEndpoint::Target { actor, .. } | ConnectorEndpoint::BoundActor { actor, .. } if actor != label)
            })
            || extras.connector_to.get_or_default(0).is_some_and(|ep| {
                matches!(ep, ConnectorEndpoint::Target { actor, .. } | ConnectorEndpoint::BoundActor { actor, .. } if actor != label)
            })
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

    fn is_ancestor_opacity_static(&self, node_id: EntityId) -> bool {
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

    fn is_ancestor_transform_static(&self, node_id: EntityId) -> bool {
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
                && self.dynamic_layout
                && self.world.container_layout.get(pid).is_some()
                && !self.is_static_subtree_id(pid)
            {
                return false;
            }
            cursor = parent;
        }
        true
    }

    /// Whether `id`'s static subtree can be recorded in container-local coordinates
    /// (`parent_transform = Affine::IDENTITY`) and replayed via `Scene::append(..., Some(outer))`.
    fn subtree_is_parent_covariant(&self, id: EntityId, parent_size_is_static: bool) -> bool {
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

    fn subtree_is_frustum_cullable(&self, id: EntityId) -> bool {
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

    #[inline]
    fn is_expensive_static_child(&self, id: EntityId) -> bool {
        !self.world.hierarchy(id).children.is_empty()
            || self.world.caps(id).text.is_some()
            || self.world.svg_payload(id).is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_generic_container_children(
        &self,
        host_id: EntityId,
        global_transform: kurbo::Affine,
        global_opacity: f32,
        layout_positions: &crate::timeline::layout::LayoutPositions,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        let raw_children = &self.world.hierarchy(host_id).children;
        if raw_children.is_empty() {
            return;
        }
        let ordered = self.ordered_siblings(raw_children, frame.time_ms, frame.overrides);
        let can_cache_runs = self.eval_caches.allow_static_runs()
            && !self.world.coordinate_frame.contains(host_id)
            && global_opacity > 0.0
            && ((global_opacity - 1.0).abs() <= 1.0e-6 || self.is_ancestor_opacity_static(host_id));
        if !can_cache_runs {
            for &child_id in ordered.iter() {
                self.evaluate_node_by_id(
                    child_id,
                    global_transform,
                    global_opacity,
                    layout_positions,
                    allow_pending_composites,
                    frame,
                    out,
                );
            }
            return;
        }

        let parent_is_identity = global_transform == kurbo::Affine::IDENTITY;
        let host_size_is_static = !self.world.has_transform_keyframes(host_id)
            && !self.world.label(host_id).is_some_and(|l| self.is_targeted_by_modifier(l));
        let host_world_transform_is_static = parent_is_identity
            || (!self.is_camera_used() && self.is_ancestor_transform_static(host_id));

        let classify_child = |cid: EntityId| -> Option<(bool, bool)> {
            if !self.world.exists(cid) {
                return None;
            }
            let base_static = !self.subtree_has_effect_scope(cid)
                && self.is_static_subtree_id(cid)
                && self.subtree_all_active_by(cid, frame.time_ms);
            if !base_static {
                return Some((false, false));
            }
            let local_covariant = !frame.debug_options.compute_hit_regions
                && self.subtree_is_parent_covariant(cid, host_size_is_static);
            let eligible = local_covariant || host_world_transform_is_static;
            Some((eligible, local_covariant))
        };

        let mut idx = 0usize;
        while idx < ordered.len() {
            let child_id = ordered[idx];
            let Some((is_static, first_covariant)) = classify_child(child_id) else {
                idx += 1;
                continue;
            };
            if is_static {
                let mut run_end = idx + 1;
                let mut all_local_covariant = first_covariant;
                while run_end < ordered.len() {
                    match classify_child(ordered[run_end]) {
                        Some((true, cov)) => {
                            all_local_covariant &= cov;
                            run_end += 1;
                        },
                        _ => break,
                    }
                }
                let run_slice = &ordered[idx..run_end];
                let run_len = run_slice.len();
                let start_draw = out.scene.draws().len();
                if run_len >= 2 || self.is_expensive_static_child(child_id) {
                    self.render_container_static_run(
                        host_id,
                        idx,
                        run_slice,
                        global_transform,
                        global_opacity,
                        all_local_covariant,
                        layout_positions,
                        allow_pending_composites,
                        frame,
                        out,
                    );
                } else {
                    self.evaluate_node_by_id(
                        child_id,
                        global_transform,
                        global_opacity,
                        layout_positions,
                        allow_pending_composites,
                        frame,
                        out,
                    );
                }
                let end_draw = out.scene.draws().len();
                if self.eval_caches.root_spans_unblocked()
                    && end_draw > start_draw
                    && run_slice.iter().all(|&cid| self.subtree_active_from_origin(cid))
                {
                    let seg_hash = span_segment_hash(
                        Some(host_id),
                        idx,
                        run_len,
                        crate::timeline::caches::hash_entity_slice(run_slice),
                        crate::timeline::caches::hash_layout_slice(run_slice, layout_positions),
                        crate::timeline::caches::norm_f32_bits(global_opacity),
                        (!parent_is_identity)
                            .then(|| crate::timeline::caches::affine_bits_norm(global_transform)),
                    );
                    self.eval_caches.record_root_span_segment(
                        start_draw,
                        end_draw,
                        seg_hash,
                        self.eval_caches.active_root_camera_identity(),
                    );
                }
                idx = run_end;
                continue;
            }

            if self.eval_caches.root_spans_unblocked()
                && self.is_unisolated_static_shell_node(child_id, frame.time_ms)
            {
                self.evaluate_static_shell_node(
                    child_id,
                    global_transform,
                    global_opacity,
                    layout_positions,
                    allow_pending_composites,
                    frame,
                    out,
                );
            } else {
                let entered = self.eval_caches.enter_dynamic_span_scope();
                self.evaluate_node_by_id(
                    child_id,
                    global_transform,
                    global_opacity,
                    layout_positions,
                    allow_pending_composites,
                    frame,
                    out,
                );
                self.eval_caches.exit_dynamic_span_scope(entered);
            }
            idx += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_container_static_run(
        &self,
        host_id: EntityId,
        first_idx: usize,
        run_children: &[EntityId],
        global_transform: kurbo::Affine,
        global_opacity: f32,
        record_local: bool,
        layout_positions: &crate::timeline::layout::LayoutPositions,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        use crate::timeline::caches::{
            StaticRunEntry, affine_bits_norm, hash_entity_slice, hash_layout_slice, norm_f32_bits,
        };

        let parent_is_identity = global_transform == kurbo::Affine::IDENTITY;
        let outer_affine_bits =
            (!record_local && !parent_is_identity).then(|| affine_bits_norm(global_transform));
        let replay_transform = (record_local && !parent_is_identity).then_some(global_transform);
        let collect_items = self.eval_caches.collecting_items.get();
        let bg_bits = self.eval_caches.background_color.get().map(norm_f32_bits);
        let run_key = self.build_static_run_key(
            Some(host_id),
            first_idx,
            run_children.len(),
            hash_entity_slice(run_children),
            hash_layout_slice(run_children, layout_positions),
            frame.scene_dimensions,
            collect_items,
            frame.debug_options,
            norm_f32_bits(global_opacity),
            false,
            bg_bits,
            outer_affine_bits,
        );

        let mut hit = false;
        {
            let cache = self.eval_caches.static_run_cache.borrow();
            if let Some(entry) = cache.get(&run_key) {
                self.replay_static_run_entry(
                    entry,
                    replay_transform,
                    frame.scene_dimensions,
                    frame.debug_options,
                    out,
                );
                hit = true;
            }
        }
        if hit {
            return;
        }

        let record_transform = if record_local {
            kurbo::Affine::IDENTITY
        } else {
            global_transform
        };
        let mut run_scene = crate::scene::Scene::new();
        let written_before = self.eval_caches.precise_bounds.borrow().written.len();
        let mut run_items_slot = collect_items.then(Vec::new);
        let hits_before = out.hit_regions.len();
        let prev_allow = self.eval_caches.replace_allow_static_runs(false);
        let prev_spans = self.eval_caches.suspend_root_spans();
        let prev_capture = record_local.then(|| self.eval_caches.capturing_subtree.replace(true));
        out.with_scene_and_items(&mut run_scene, &mut run_items_slot, |run_out| {
            for &child_id in run_children {
                self.evaluate_node_by_id(
                    child_id,
                    record_transform,
                    global_opacity,
                    layout_positions,
                    allow_pending_composites,
                    frame,
                    run_out,
                );
            }
        });
        if let Some(prev) = prev_capture {
            self.eval_caches.capturing_subtree.set(prev);
        }
        self.eval_caches.restore_root_spans(prev_spans);
        self.eval_caches.replace_allow_static_runs(prev_allow);

        let local_bounds = self.eval_caches.precise_bounds.borrow().pairs_from(written_before);
        self.eval_caches.precise_bounds.borrow_mut().rollback_to(written_before);
        let new_hit_regions = if frame.debug_options.compute_hit_regions {
            out.hit_regions.split_off(hits_before)
        } else {
            Vec::new()
        };
        let union_bounds = (record_local
            && run_children.iter().all(|&c| self.subtree_is_frustum_cullable(c)))
        .then(|| StaticRunEntry::compute_union_bounds(&local_bounds))
        .flatten();
        let entry = StaticRunEntry {
            scene: run_scene,
            bounds: local_bounds,
            union_bounds,
            items: run_items_slot.take().unwrap_or_default(),
            hit_regions: new_hit_regions,
        };
        self.replay_static_run_entry(
            &entry,
            replay_transform,
            frame.scene_dimensions,
            frame.debug_options,
            out,
        );
        self.eval_caches.static_run_cache.insert_bounded(run_key, entry);
    }
}

#[cfg(test)]
mod hierarchy_cache_tests {
    use super::*;
    use crate::scene::Draw;

    fn build_amx(source: &str) -> Timeline {
        crate::timeline::tests::build_timeline(source)
    }

    #[test]
    fn root_z_index_keeps_static_run_and_span_hints_and_invalidates_on_reorder() {
        let mut source = String::from("config { canvas_size: (640, 360) }\n#0s\n");
        for i in 0..400 {
            let x = (i % 25) * 24 + 16;
            let y = (i / 25) * 20 + 16;
            source.push_str(&format!(
                "s{i}: Rect, size: (14, 14), color: (0.2, 0.4, 0.7, 1.0), at: ({x}, {y})\n"
            ));
        }
        source.push_str(
            "hero: Circle, radius: 18, color: (0.95, 0.35, 0.2, 1.0), at: (80, 180), z_index: 1\n             hud0: Rect, size: (40, 16), color: (0.9, 0.9, 0.95, 1.0), at: (560, 24), z_index: 2\n             hud1: Rect, size: (40, 16), color: (0.8, 0.85, 0.95, 1.0), at: (560, 48), z_index: 2\n             #0.1s\nhero.at = (420, 180) [0.8s]\n             #1.0s\nhero.z_index = -1\nhero.at = (540, 180) [0.5s]\n",
        );
        let tl = build_amx(&source);
        let dims = SceneDimensions {
            width: 640,
            height: 360,
        };

        let f0 = tl.evaluate_for_presentation(0.2, dims, &mut None);
        let f1 = tl.evaluate_for_presentation(0.5, dims, &mut None);
        let p0 = f0.static_prefix().expect("z_index on hero must not veto root static_prefix");
        let p1 = f1.static_prefix().expect("warm frame with z_index must preserve static_prefix");
        assert_eq!(p0, p1);
        assert_eq!(p0.len, 401, "bg + 400 static background rects");

        let suf0 = f0
            .static_suffix()
            .expect("trailing z_index: 2 static HUD roots must emit static_suffix");
        let suf1 = f1.static_suffix().expect("warm static_suffix");
        assert_eq!(suf0, suf1);
        assert_eq!(suf0.len, 2);
        assert!(
            !tl.eval_caches.static_run_cache.borrow().is_empty(),
            "StaticRunCache must populate even when roots carry z_index tracks"
        );

        // At t >= 1.0s, hero.z_index becomes -1 (moves before s0..s399):
        // static_prefix drops cleanly and s0..s399 + hud0..hud1 become static_suffix (402 draws).
        let f_reordered = tl.evaluate_for_presentation(1.2, dims, &mut None);
        assert!(
            f_reordered.static_prefix().is_none(),
            "animated z_index moving hero to front must invalidate static_prefix"
        );
        let suf_reordered = f_reordered
            .static_suffix()
            .expect("s0..s399 + hud0..hud1 behind hero must form new static_suffix");
        assert_eq!(suf_reordered.len, 402);
        assert_ne!(suf_reordered.signature, suf0.signature);
    }

    #[test]
    fn group_with_static_shapes_and_2d_booleans_caches_runs_and_propagates_prefix() {
        let mut source = String::from("config { canvas_size: (640, 360) }\n#0s\nboard: Group {\n");
        for i in 0..400 {
            let x = (i % 25) * 24 + 16;
            let y = (i / 25) * 20 + 16;
            source.push_str(&format!(
                "  s{i}: Rect, size: (12, 12), color: (0.25, 0.45, 0.75, 1.0), at: ({x}, {y})\n"
            ));
        }
        for b in 0..4 {
            let bx = 80 + b * 120;
            source.push_str(&format!(
                "  b{b}: Boolean, op: subtract, at: ({bx}, 280), color: #ee8844 {{\n                     outer{b}: Rect, size: (50, 50)\n                     hole{b}: Circle, radius: 12\n                   }}\n"
            ));
        }
        source.push_str(
            "  hero: Circle, radius: 16, color: #55cc88, at: (40, 180)\n             }\n             #0.1s\nboard.hero.at = (580, 180) [0.9s]\n",
        );
        let tl = build_amx(&source);
        let dims = SceneDimensions {
            width: 640,
            height: 360,
        };

        let cold = tl.evaluate_for_presentation(0.2, dims, &mut None);
        let computes_after_cold = tl.eval_caches.hier_eval.boolean_2d_compute_count.get();
        assert_eq!(computes_after_cold, 4, "cold frame computes 4 static 2D Booleans once");

        let prefix_cold = cold
            .static_prefix()
            .expect("unisolated static-shell root Group must propagate static_prefix");
        assert_eq!(prefix_cold.len, 405, "bg + 400 static rects + 4 static 2D Booleans");

        for step in 1..=5 {
            let t = 0.2 + f64::from(step) * 0.1;
            let warm = tl.evaluate_for_presentation(t, dims, &mut None);
            assert_eq!(
                tl.eval_caches.hier_eval.boolean_2d_compute_count.get(),
                computes_after_cold,
                "warm frame {step} must perform 0 Boolean CSG recomputes"
            );
            assert_eq!(
                warm.static_prefix(),
                Some(prefix_cold),
                "propagated root Group static_prefix must remain identical on warm frame {step}"
            );
        }
    }

    #[test]
    fn moving_group_replays_cached_local_static_children_at_updated_transform() {
        let source = "config { canvas_size: (400, 300) }
#0s
rig: Group, at: (40, 50) {
  a: Rect, size: (20, 10), stroke_width: 0, color: (0.8, 0.2, 0.2, 1.0), at: (10, 20)
  b: Boolean, op: union, color: #44aaee, at: (60, 30) {
    b0: Rect, size: (24, 24)
    b1: Circle, radius: 12, at: (10, 0)
  }
}
#0.0s
rig.at = (240, 150) [1.0s, ease: linear]
";
        let tl = build_amx(source);
        let dims = SceneDimensions {
            width: 400,
            height: 300,
        };

        let p0 =
            tl.evaluate_program_with_debug(0.0, dims, DebugRenderOptions::default(), &mut None);
        assert_eq!(tl.eval_caches.hier_eval.boolean_2d_compute_count.get(), 1);
        let a_bounds_0 = p0.precise_bounds.get("a").copied().expect("rig.a bounds at t=0");
        assert!((a_bounds_0.center().x - 50.0).abs() < 1e-3);
        assert!((a_bounds_0.center().y - 70.0).abs() < 1e-3);

        // At t = 0.5s, rig.at = (140, 100) (+100, +50 shift): cached local run must replay
        // without recomputing the Boolean child, and must not emit a false static_prefix!
        let p_mid =
            tl.evaluate_program_with_debug(0.5, dims, DebugRenderOptions::default(), &mut None);
        assert_eq!(
            tl.eval_caches.hier_eval.boolean_2d_compute_count.get(),
            1,
            "moving Group must replay cached local static run with 0 Boolean recomputes"
        );
        assert!(
            p_mid.scene.static_prefix().is_none(),
            "moving Group draws change world position every frame and must not claim static_prefix"
        );
        let a_bounds_mid = p_mid.precise_bounds.get("a").copied().expect("rig.a bounds at t=0.5");
        assert!((a_bounds_mid.center().x - 150.0).abs() < 1e-3);
        assert!((a_bounds_mid.center().y - 120.0).abs() < 1e-3);

        let rect_tx: Vec<[f64; 2]> = p_mid
            .scene
            .draws()
            .iter()
            .skip(1)
            .filter_map(|d| match d {
                Draw::FillRect { transform, .. } | Draw::Fill { transform, .. } => {
                    let c = transform.as_coeffs();
                    Some([c[4], c[5]])
                },
                _ => None,
            })
            .collect();
        assert_eq!(rect_tx.len(), 2);
        assert!((rect_tx[0][0] - 150.0).abs() < 1e-3 && (rect_tx[0][1] - 120.0).abs() < 1e-3);
        assert!((rect_tx[1][0] - 200.0).abs() < 1e-3 && (rect_tx[1][1] - 130.0).abs() < 1e-3);
    }

    #[test]
    fn standalone_moving_2d_boolean_hits_memo_and_invalidates_on_operand_motion() {
        let source = "config { canvas_size: (320, 240) }
#0s
badge: Boolean, op: subtract, at: (80, 120), color: #55cc88 {
  plate: Rect, size: (60, 60)
  punch: Circle, radius: 15, at: (0, 0)
}
#0.0s
badge.at = (220, 120) [0.5s, ease: linear]
#0.6s
badge.punch.at = (18, 0) [0.4s, ease: linear]
";
        let tl = build_amx(source);
        let dims = SceneDimensions {
            width: 320,
            height: 240,
        };

        let s0 = tl.evaluate(0.0, dims);
        assert_eq!(tl.eval_caches.hier_eval.boolean_2d_compute_count.get(), 1);
        let s1 = tl.evaluate(0.25, dims);
        let s2 = tl.evaluate(0.5, dims);
        assert_eq!(
            tl.eval_caches.hier_eval.boolean_2d_compute_count.get(),
            1,
            "translating 2D Boolean container with static operands must hit Boolean memo"
        );

        let extract_fill_path = |scene: &crate::scene::Scene| -> std::sync::Arc<kurbo::BezPath> {
            scene
                .draws()
                .iter()
                .find_map(|d| match d {
                    Draw::Fill { path, .. } => Some(std::sync::Arc::clone(path)),
                    _ => None,
                })
                .expect("Boolean Draw::Fill")
        };
        assert!(std::sync::Arc::ptr_eq(&extract_fill_path(&s0), &extract_fill_path(&s1)));
        assert!(std::sync::Arc::ptr_eq(&extract_fill_path(&s1), &extract_fill_path(&s2)));

        // Moving child operand `punch` at t=0.8s changes operand Affine digest -> recomputes CSG!
        let s3 = tl.evaluate(0.8, dims);
        assert_eq!(tl.eval_caches.hier_eval.boolean_2d_compute_count.get(), 2);
        assert!(!std::sync::Arc::ptr_eq(&extract_fill_path(&s2), &extract_fill_path(&s3)));
    }
}
