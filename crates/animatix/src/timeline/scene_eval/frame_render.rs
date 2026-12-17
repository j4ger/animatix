//! Frame encoding: background fill, then root subtrees (with static-run coalescing).

use std::hash::{Hash, Hasher};

use super::frame::FrameEvaluation;
use super::*;
use crate::scene::StaticSpanHint;
use crate::timeline::caches::{StaticRunEntry, StaticRunKey};

#[derive(Clone, Copy)]
enum StaticSpanKind {
    Prefix = 0,
    Suffix = 1,
}

struct SpanTracker {
    first_root_idx: usize,
    root_len: usize,
    start_draw: usize,
    end_draw: usize,
    all_identity: bool,
}

/// Deterministic 64-bit FNV-1a hasher with SplitMix64 finalizer for static-span signatures.
struct DeterministicHasher(u64);

impl DeterministicHasher {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;

    #[inline]
    fn new() -> Self {
        Self(Self::OFFSET_BASIS)
    }
}

impl Hasher for DeterministicHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    #[inline]
    fn finish(&self) -> u64 {
        let mut x = self.0;
        x ^= x >> 30;
        x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x ^= x >> 27;
        x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }
}

impl Timeline {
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
        let bg_bits = state.bg_color.map(f32::to_bits);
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
                && state.suppressed_actors.is_empty()
                && state.paint_omissions.is_empty()
                && state.transient_overrides.is_empty();

            let raw_roots = self.world.root_entities();
            let any_root_z = raw_roots.iter().any(|&id| self.has_z_index_track(id));
            let roots = self.ordered_siblings(raw_roots, frame.time_ms, frame.overrides);
            self.encode_root_list(
                &roots,
                camera,
                held,
                backend_can_run,
                base_allow_static && !any_root_z && matches!(roots, std::borrow::Cow::Borrowed(_)),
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
        }
        self.eval_caches.collecting_items.set(prev_collecting);
        state.program_items = program_items;
    }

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

        let allow_hints = base_allow_static && !self.eval_caches.solo_active.get();
        let mut bg_emitted = false;
        let mut seen_dynamic = false;
        let mut prefix_span: Option<SpanTracker> = None;
        let mut suffix_span: Option<SpanTracker> = None;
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
                let start_draw = out.scene.draws().len();
                if run_len >= 2 {
                    let merge_bg = !bg_emitted;
                    let run_key = StaticRunKey {
                        first_root_idx: idx,
                        len: run_len,
                        dimensions,
                        collect_items,
                        debug_options,
                        bg_bits: merge_bg.then_some(bg_bits),
                        camera_affine_bits: (!all_identity)
                            .then(|| camera.map(|cam| cam.full.as_coeffs().map(f64::to_bits)))
                            .flatten(),
                    };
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
                record_static_span(
                    seen_dynamic,
                    idx,
                    run_len,
                    start_draw,
                    end_draw,
                    all_identity,
                    &mut prefix_span,
                    &mut suffix_span,
                );
                idx = run_end;
                continue;
            }
            seen_dynamic = true;
            suffix_span = None;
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
            // Deferred filters must be last; a late blit would otherwise cover
            // later siblings. Use inline readback in that case.
            let allow_pending = self.can_post_composite_filter(root_id);
            self.evaluate_node_by_id(
                root_id,
                root_affine,
                1.0,
                empty_positions, // shared empty: roots carry no layout parent
                allow_pending,
                frame,
                out,
            );
            idx += 1;
        }
        if !bg_emitted {
            out.scene
                .fill_rect(peniko::Fill::NonZero, kurbo::Affine::IDENTITY, bg, None, bg_rect);
        }
        if allow_hints {
            self.attach_static_span_hints(
                prefix_span,
                seen_dynamic.then_some(suffix_span).flatten(),
                camera,
                dimensions,
                debug_options,
                bg_bits,
                out.scene,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn attach_static_span_hints(
        &self,
        prefix_span: Option<SpanTracker>,
        suffix_span: Option<SpanTracker>,
        camera: Option<crate::timeline::camera::CameraFrame>,
        dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        bg_bits: [u32; 4],
        scene: &mut crate::scene::Scene,
    ) {
        let camera_bits = camera.map(|cam| cam.full.as_coeffs().map(f64::to_bits));
        if let Some(prefix) = prefix_span
            && prefix.end_draw > 0
            && prefix.end_draw <= scene.draws().len()
        {
            let signature = self.static_span_signature(
                StaticSpanKind::Prefix,
                prefix.first_root_idx,
                prefix.root_len,
                prefix.end_draw,
                dimensions,
                debug_options,
                Some(bg_bits),
                (!prefix.all_identity).then_some(camera_bits).flatten(),
            );
            scene.set_static_prefix(Some(StaticSpanHint {
                len: prefix.end_draw,
                signature,
            }));
        }
        if let Some(suffix) = suffix_span
            && suffix.end_draw > suffix.start_draw
            && suffix.end_draw == scene.draws().len()
        {
            let draw_len = suffix.end_draw - suffix.start_draw;
            let signature = self.static_span_signature(
                StaticSpanKind::Suffix,
                suffix.first_root_idx,
                suffix.root_len,
                draw_len,
                dimensions,
                debug_options,
                None,
                (!suffix.all_identity).then_some(camera_bits).flatten(),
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
        first_root_idx: usize,
        root_len: usize,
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
        first_root_idx.hash(&mut hasher);
        root_len.hash(&mut hasher);
        draw_len.hash(&mut hasher);
        dimensions.hash(&mut hasher);
        debug_options.hash(&mut hasher);
        bg_bits.hash(&mut hasher);
        camera_affine_bits.hash(&mut hasher);
        self.eval_caches.raster_scale.get().map(f64::to_bits).hash(&mut hasher);
        self.eval_caches.gpu_spatial.get().hash(&mut hasher);
        self.eval_caches.spatial_quality.get().map(f64::to_bits).hash(&mut hasher);
        hasher.finish()
    }

    /// Append a cached contiguous static root run (optionally including the initial
    /// background fill), or build and cache it once on miss.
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
                // When `out.scene` is empty (run starting at root 0 with merged bg),
                // `Scene::append` hits `Arc::clone` in O(1) with zero draw copying.
                out.scene.append(&entry.scene, None);
                if !entry.bounds.is_empty() {
                    let mut table = self.eval_caches.precise_bounds.borrow_mut();
                    for &(slot, rect) in &entry.bounds {
                        table.write(slot, rect);
                    }
                }
                if debug_options.compute_hit_regions && !entry.hit_regions.is_empty() {
                    out.hit_regions.extend(entry.hit_regions.iter().cloned());
                }
                if let Some(items) = out.program_items.as_mut()
                    && !entry.items.is_empty()
                {
                    items.reserve(entry.items.len());
                    items.extend(entry.items.iter().cloned());
                }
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
        let mut run_items_slot = if collect_items {
            Some(Vec::new())
        } else {
            None
        };
        let hits_before = out.hit_regions.len();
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
        self.eval_caches.static_run_cache.borrow_mut().insert(
            run_key,
            StaticRunEntry {
                scene: run_scene,
                bounds: new_bounds,
                items: run_items,
                hit_regions: new_hit_regions,
            },
        );
    }

    /// Append a cached static root, or encode it once and cache its observations.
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

    /// Whether every node in the subtree is active from `t = 0` (`first_seen_ms == 0`).
    ///
    /// A static subtree containing a node declared after `#0s` is blank or partial
    /// before its `first_seen_ms`, so caching its `t = 0` encoding under a
    /// time-independent key would poison later frames.
    fn subtree_active_from_origin(&self, id: EntityId) -> bool {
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

#[allow(clippy::too_many_arguments)]
fn record_static_span(
    seen_dynamic: bool,
    first_root_idx: usize,
    run_len: usize,
    start_draw: usize,
    end_draw: usize,
    all_identity: bool,
    prefix_span: &mut Option<SpanTracker>,
    suffix_span: &mut Option<SpanTracker>,
) {
    if !seen_dynamic {
        if let Some(prev) = prefix_span.as_mut() {
            prev.root_len = (first_root_idx + run_len) - prev.first_root_idx;
            prev.end_draw = end_draw;
            prev.all_identity &= all_identity;
        } else {
            *prefix_span = Some(SpanTracker {
                first_root_idx,
                root_len: run_len,
                start_draw: 0,
                end_draw,
                all_identity,
            });
        }
    } else if end_draw > start_draw {
        if let Some(prev) = suffix_span.as_mut()
            && prev.end_draw == start_draw
        {
            prev.root_len = (first_root_idx + run_len) - prev.first_root_idx;
            prev.end_draw = end_draw;
            prev.all_identity &= all_identity;
        } else {
            *suffix_span = Some(SpanTracker {
                first_root_idx,
                root_len: run_len,
                start_draw,
                end_draw,
                all_identity,
            });
        }
    }
}
