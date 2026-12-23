//! `EvalCaches`: per-frame evaluation caches and their plot/primitive bookkeeping.

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use super::{BoundsTable, DebugRenderOptions, EntityId, EvalCaches, HitRegion, SceneDimensions};

static NEXT_TIMELINE_INSTANCE_ID: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(1);

pub(crate) const MAX_STATIC_RUN_CACHE_ENTRIES: usize = 1024;
pub(crate) const MAX_BOOLEAN_2D_MEMO_ENTRIES: usize = 512;

/// Process-unique identifier assigned to each [`EvalCaches`] instance so
/// [`crate::scene::StaticSpanHint`] signatures cannot collide across distinct
/// or cloned [`crate::timeline::Timeline`] documents sharing a GPU renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TimelineInstanceId(u32);

impl Default for TimelineInstanceId {
    fn default() -> Self {
        Self(NEXT_TIMELINE_INSTANCE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl TimelineInstanceId {
    #[inline]
    pub(crate) fn get(self) -> u64 {
        u64::from(self.0)
    }
}

/// Deterministic 64-bit word-mixing hasher with SplitMix64 avalanche finalizer
/// for static-run keys, static-span signatures, and 2D Boolean path digests.
pub(crate) struct DeterministicHasher(u64);

impl DeterministicHasher {
    const SEED: u64 = 0xcbf2_9ce4_8422_2325;
    const K: u64 = 0x517c_c1b7_2722_0a95;

    #[inline]
    pub(crate) fn new() -> Self {
        Self(Self::SEED)
    }

    #[inline]
    pub(crate) fn write_word(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(Self::K);
    }
}

impl Hasher for DeterministicHasher {
    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= 8 {
            let w = u64::from_le_bytes(bytes[..8].try_into().expect("8-byte chunk"));
            self.write_word(w);
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            let w = u32::from_le_bytes(bytes[..4].try_into().expect("4-byte chunk"));
            self.write_word(u64::from(w));
            bytes = &bytes[4..];
        }
        for &byte in bytes {
            self.write_word(u64::from(byte));
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.write_word(u64::from(i));
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.write_word(u64::from(i));
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.write_word(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.write_word(i as u64);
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

/// Normalize `-0.0` to `+0.0` before converting `f64` to raw IEEE-754 bits.
#[inline]
pub(crate) fn norm_f64_bits(v: f64) -> u64 {
    if v == 0.0 { 0 } else { v.to_bits() }
}

/// Normalize `-0.0` to `+0.0` before converting `f32` to raw IEEE-754 bits.
#[inline]
pub(crate) fn norm_f32_bits(v: f32) -> u32 {
    if v == 0.0 { 0 } else { v.to_bits() }
}

/// Normalized 6-coefficient bit representation of a 2D [`kurbo::Affine`].
#[inline]
pub(crate) fn affine_bits_norm(a: kurbo::Affine) -> [u64; 6] {
    a.as_coeffs().map(norm_f64_bits)
}

/// Deterministically combine two 64-bit hashes in sequence order.
#[inline]
pub(crate) fn mix_u64(a: u64, b: u64) -> u64 {
    let mut h = DeterministicHasher::new();
    h.write_word(a);
    h.write_word(b);
    h.finish()
}

/// Deterministic 64-bit hash of an ordered `[EntityId]` slice.
#[inline]
pub(crate) fn hash_entity_slice(entities: &[EntityId]) -> u64 {
    let mut h = DeterministicHasher::new();
    h.write_usize(entities.len());
    for &id in entities {
        h.write_u32(id.0);
    }
    h.finish()
}

/// Deterministic 64-bit hash of resolved dynamic layout offsets for `entities`,
/// returning `0` when `positions` is empty (plain `Group` or static layout).
#[inline]
pub(crate) fn hash_layout_slice(
    entities: &[EntityId],
    positions: &crate::timeline::layout::LayoutPositions,
) -> u64 {
    if positions.is_empty() {
        return 0;
    }
    let mut h = DeterministicHasher::new();
    h.write_usize(entities.len());
    for &id in entities {
        match positions.get_by_id(id) {
            Some(&[x, y]) => {
                h.write_u8(1);
                h.write_u32(norm_f32_bits(x));
                h.write_u32(norm_f32_bits(y));
            },
            None => h.write_u8(0),
        }
    }
    h.finish()
}

/// Fast deterministic 64-bit hash of a [`kurbo::BezPath`]'s exact `PathEl` stream.
pub(crate) fn hash_bez_path(path: &kurbo::BezPath) -> u64 {
    use kurbo::PathEl;
    let els = path.elements();
    let mut h = DeterministicHasher::new();
    h.write_usize(els.len());
    for el in els {
        match *el {
            PathEl::MoveTo(p) => {
                h.write_u8(1);
                h.write_word(norm_f64_bits(p.x));
                h.write_word(norm_f64_bits(p.y));
            },
            PathEl::LineTo(p) => {
                h.write_u8(2);
                h.write_word(norm_f64_bits(p.x));
                h.write_word(norm_f64_bits(p.y));
            },
            PathEl::QuadTo(p1, p2) => {
                h.write_u8(3);
                h.write_word(norm_f64_bits(p1.x));
                h.write_word(norm_f64_bits(p1.y));
                h.write_word(norm_f64_bits(p2.x));
                h.write_word(norm_f64_bits(p2.y));
            },
            PathEl::CurveTo(p1, p2, p3) => {
                h.write_u8(4);
                h.write_word(norm_f64_bits(p1.x));
                h.write_word(norm_f64_bits(p1.y));
                h.write_word(norm_f64_bits(p2.x));
                h.write_word(norm_f64_bits(p2.y));
                h.write_word(norm_f64_bits(p3.x));
                h.write_word(norm_f64_bits(p3.y));
            },
            PathEl::ClosePath => h.write_u8(5),
        }
    }
    h.finish()
}

/// Geometry payload for the direct-to-`Scene` shape fast path (no `Vec<VelloPath>` or `Vec<RenderCommand>`).
pub(crate) enum DirectShapeGeometry {
    /// Axis-aligned rectangle emitted via `Scene::fill_rect` / `Scene::stroke_rect`.
    Rect(kurbo::Rect),
    /// Shared memoized path (e.g. `RoundedRect` or `Ellipse`) emitted via `Scene::fill_path` / `Scene::stroke_path`.
    Path(Arc<kurbo::BezPath>),
}

/// Direct-to-`Scene` shape draw handed off from `evaluate_behavior_commands` to `draw_node_commands`.
pub(crate) struct DirectShapeDraw {
    pub(crate) geometry: DirectShapeGeometry,
    pub(crate) local_bounds: kurbo::Rect,
    pub(crate) fill: Option<peniko::Color>,
    pub(crate) stroke: Option<(peniko::Color, f32)>,
}

/// Cache key for a coalesced contiguous run of static sibling subtrees at root
/// level (`parent == None`) or inside a container (`parent == Some(host_id)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct StaticRunKey {
    pub(crate) parent: Option<EntityId>,
    pub(crate) first_idx: usize,
    pub(crate) len: usize,
    pub(crate) ordered_entities_hash: u64,
    pub(crate) layout_hash: u64,
    pub(crate) dimensions: SceneDimensions,
    pub(crate) collect_items: bool,
    pub(crate) debug_options: DebugRenderOptions,
    pub(crate) solo_active: bool,
    pub(crate) opacity_bits: u32,
    /// True when `parent.is_none()` and draw 0 of the cached run is the background `FillRect`.
    pub(crate) merge_bg: bool,
    /// Sampled scene background RGBA bits (covers merged root bg and Legend contrast).
    pub(crate) bg_bits: [u32; 4],
    /// World/camera affine bits when recorded in world space; `None` when recorded in container-local space.
    pub(crate) outer_affine_bits: Option<[u64; 6]>,
    pub(crate) gpu_spatial: bool,
    pub(crate) raster_scale_bits: Option<u64>,
    pub(crate) spatial_quality_bits: Option<u64>,
}

/// Cached output of a coalesced contiguous static sibling run.
pub(crate) struct StaticRunEntry {
    pub(crate) scene: crate::scene::Scene,
    pub(crate) bounds: Vec<(u32, kurbo::Rect)>,
    pub(crate) union_bounds: Option<kurbo::Rect>,
    pub(crate) items: Vec<crate::timeline::scene_program::SceneItem>,
    pub(crate) hit_regions: Vec<HitRegion<EntityId>>,
}

impl StaticRunEntry {
    pub(crate) fn compute_union_bounds(bounds: &[(u32, kurbo::Rect)]) -> Option<kurbo::Rect> {
        let mut iter = bounds.iter().map(|&(_, r)| r);
        let first = iter.next()?;
        Some(iter.fold(first, |acc, r| acc.union(r)))
    }
}

/// Heap-boxed map of coalesced static sibling runs, cleared by `EvalCaches::clear()`.
#[derive(Default)]
pub(crate) struct StaticRunCache(Box<RefCell<HashMap<StaticRunKey, StaticRunEntry>>>);

impl StaticRunCache {
    #[inline]
    pub(crate) fn borrow(&self) -> Ref<'_, HashMap<StaticRunKey, StaticRunEntry>> {
        self.0.borrow()
    }

    #[inline]
    pub(crate) fn borrow_mut(&self) -> RefMut<'_, HashMap<StaticRunKey, StaticRunEntry>> {
        self.0.borrow_mut()
    }

    pub(crate) fn insert_bounded(&self, key: StaticRunKey, entry: StaticRunEntry) {
        let mut map = self.0.borrow_mut();
        if map.len() >= MAX_STATIC_RUN_CACHE_ENTRIES && !map.contains_key(&key) {
            map.clear();
        }
        map.insert(key, entry);
    }
}

/// Contiguous static draw range `[start_draw..end_draw]` tracked for `StaticSpanHint`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SpanSegment {
    pub(crate) start_draw: usize,
    pub(crate) end_draw: usize,
    pub(crate) signature_hash: u64,
    pub(crate) all_identity_camera: bool,
}

/// Frame-scoped static-span tracker shared across root evaluation and unisolated
/// static-shell root containers (`Group`, `Row`, `Col`, `Grid`, `Stack`, components).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RootSpanState {
    pub(crate) seen_dynamic: bool,
    pub(crate) active_root_identity_camera: bool,
    pub(crate) blocked_depth: u32,
    pub(crate) prefix: Option<SpanSegment>,
    pub(crate) suffix: Option<SpanSegment>,
}

/// Heap-boxed hierarchical static-run state and 2D `Boolean` CSG memo cache
/// so [`Timeline`](crate::timeline::Timeline) stays well below its stack-size ceiling.
/// Per-frame memoization table for dynamic container layouts.
///
/// Active only during a single `render_frame_roots` traversal (where `time_ms`
/// and `frame.overrides` are immutable), eliminating repeated track sampling
/// and cache probing when a container's layout is queried multiple times in the
/// same frame (e.g. backdrop surface, child rendering, connectors, callouts).
#[derive(Default)]
pub(crate) struct FrameLayoutMemo {
    active: bool,
    time_ms: u64,
    slots: Vec<Option<Arc<crate::timeline::layout::LayoutPositions>>>,
    written: Vec<u32>,
}

impl FrameLayoutMemo {
    pub(crate) fn begin(&mut self, entity_count: usize, time_ms: u64) -> bool {
        if self.active {
            return false;
        }
        self.clear();
        if self.slots.len() < entity_count {
            self.slots.resize(entity_count, None);
        }
        self.time_ms = time_ms;
        self.active = true;
        true
    }

    pub(crate) fn end(&mut self) {
        self.clear();
        self.active = false;
    }

    pub(crate) fn clear(&mut self) {
        for slot in self.written.drain(..) {
            if let Some(entry) = self.slots.get_mut(slot as usize) {
                *entry = None;
            }
        }
    }

    #[inline]
    pub(crate) fn get(
        &self,
        id: EntityId,
        time_ms: u64,
    ) -> Option<Arc<crate::timeline::layout::LayoutPositions>> {
        if !self.active || self.time_ms != time_ms {
            return None;
        }
        self.slots.get(id.0 as usize)?.as_ref().map(Arc::clone)
    }

    #[inline]
    pub(crate) fn insert(
        &mut self,
        id: EntityId,
        time_ms: u64,
        pos: Arc<crate::timeline::layout::LayoutPositions>,
    ) {
        if !self.active || self.time_ms != time_ms {
            return;
        }
        let idx = id.0 as usize;
        if idx >= self.slots.len() {
            self.slots.resize(idx + 1, None);
        }
        if self.slots[idx].is_none() {
            self.written.push(id.0);
        }
        self.slots[idx] = Some(pos);
    }
}

/// RAII guard that activates and clears [`FrameLayoutMemo`] for one frame traversal.
pub(crate) struct FrameLayoutMemoGuard<'a> {
    caches: &'a EvalCaches,
    owns: bool,
}

impl Drop for FrameLayoutMemoGuard<'_> {
    fn drop(&mut self) {
        if self.owns {
            self.caches.hier_eval.frame_layout_memo.borrow_mut().end();
        }
    }
}

#[derive(Default)]
pub(crate) struct HierarchicalEvalState {
    pub(crate) allow_static_runs: Cell<bool>,
    pub(crate) root_span_state: Cell<Option<RootSpanState>>,
    pub(crate) boolean_2d_epoch: Cell<u64>,
    pub(crate) boolean_2d_memo: RefCell<HashMap<EntityId, (u64, Arc<kurbo::BezPath>)>>,
    pub(crate) frame_layout_memo: RefCell<FrameLayoutMemo>,
    #[cfg(test)]
    pub(crate) boolean_2d_compute_count: Cell<usize>,
}

impl BoundsTable {
    /// Reuse `out` to collect `(slot, bounds)` pairs for recorded entries from `written[from..]`.
    pub(crate) fn rollback_to(&mut self, from: usize) {
        while self.written.len() > from {
            if let Some(slot) = self.written.pop() {
                self.slots[slot as usize] = None;
            }
        }
    }

    pub(super) fn fill_pairs_from(&self, from: usize, out: &mut Vec<(u32, kurbo::Rect)>) {
        out.clear();
        let count = self.written.len().saturating_sub(from);
        if out.capacity() < count {
            out.reserve(count - out.capacity());
        }
        out.extend(self.written[from..].iter().filter_map(|&slot| {
            let rect = self.slots[slot as usize]?;
            Some((slot, rect))
        }));
    }
}

impl EvalCaches {
    /// Whether container-level `StaticRunCache` is active for the current evaluation.
    #[inline]
    pub(crate) fn allow_static_runs(&self) -> bool {
        self.hier_eval.allow_static_runs.get()
    }

    /// Replace `allow_static_runs`, returning the previous flag.
    #[inline]
    pub(crate) fn replace_allow_static_runs(&self, allow: bool) -> bool {
        self.hier_eval.allow_static_runs.replace(allow)
    }

    /// Initialize or disable root-level `StaticSpanHint` tracking for the current frame.
    #[inline]
    pub(crate) fn begin_root_spans(&self, enabled: bool) {
        self.hier_eval.root_span_state.set(enabled.then(RootSpanState::default));
    }

    /// Take the completed root-level `StaticSpanHint` tracker at the end of `encode_root_list`.
    #[inline]
    pub(crate) fn take_root_spans(&self) -> Option<RootSpanState> {
        self.hier_eval.root_span_state.take()
    }

    /// Temporarily suspend and return `root_span_state` (e.g. while recording an inner static run).
    #[inline]
    pub(crate) fn suspend_root_spans(&self) -> Option<RootSpanState> {
        self.hier_eval.root_span_state.take()
    }

    /// Restore a previously suspended `root_span_state`.
    #[inline]
    pub(crate) fn restore_root_spans(&self, state: Option<RootSpanState>) {
        self.hier_eval.root_span_state.set(state);
    }

    /// Whether root-span tracking is currently active and not inside a dynamic/isolated scope.
    #[inline]
    pub(crate) fn root_spans_unblocked(&self) -> bool {
        self.hier_eval.root_span_state.get().is_some_and(|s| s.blocked_depth == 0)
    }

    /// Record whether the currently evaluating root uses an identity camera transform.
    #[inline]
    pub(crate) fn set_active_root_camera_identity(&self, is_identity: bool) {
        if let Some(mut s) = self.hier_eval.root_span_state.get() {
            s.active_root_identity_camera = is_identity;
            self.hier_eval.root_span_state.set(Some(s));
        }
    }

    /// Read whether the currently evaluating root uses an identity camera transform.
    #[inline]
    pub(crate) fn active_root_camera_identity(&self) -> bool {
        self.hier_eval
            .root_span_state
            .get()
            .is_none_or(|s| s.active_root_identity_camera)
    }

    /// Mark entry into a dynamic or Push/Pop-isolated subtree, freezing `prefix` and clearing `suffix`.
    #[inline]
    pub(crate) fn enter_dynamic_span_scope(&self) -> bool {
        let Some(mut s) = self.hier_eval.root_span_state.get() else {
            return false;
        };
        s.seen_dynamic = true;
        s.suffix = None;
        s.blocked_depth += 1;
        self.hier_eval.root_span_state.set(Some(s));
        true
    }

    /// Exit a dynamic or Push/Pop-isolated subtree entered via [`Self::enter_dynamic_span_scope`].
    #[inline]
    pub(crate) fn exit_dynamic_span_scope(&self, entered: bool) {
        if entered && let Some(mut s) = self.hier_eval.root_span_state.get() {
            s.blocked_depth = s.blocked_depth.saturating_sub(1);
            self.hier_eval.root_span_state.set(Some(s));
        }
    }

    /// Append a contiguous static draw segment `[start_draw..end_draw]` to `prefix` or `suffix`.
    pub(crate) fn record_root_span_segment(
        &self,
        start_draw: usize,
        end_draw: usize,
        seg_hash: u64,
        all_identity_camera: bool,
    ) {
        let Some(mut s) = self.hier_eval.root_span_state.get() else {
            return;
        };
        if s.blocked_depth > 0 || end_draw <= start_draw {
            return;
        }
        if !s.seen_dynamic {
            if let Some(mut prev) = s.prefix {
                if prev.end_draw == start_draw {
                    prev.end_draw = end_draw;
                    prev.signature_hash = mix_u64(prev.signature_hash, seg_hash);
                    prev.all_identity_camera &= all_identity_camera;
                    s.prefix = Some(prev);
                } else {
                    s.seen_dynamic = true;
                    s.suffix = Some(SpanSegment {
                        start_draw,
                        end_draw,
                        signature_hash: seg_hash,
                        all_identity_camera,
                    });
                }
            } else if start_draw <= 1 {
                s.prefix = Some(SpanSegment {
                    start_draw: 0,
                    end_draw,
                    signature_hash: seg_hash,
                    all_identity_camera,
                });
            } else {
                s.seen_dynamic = true;
                s.suffix = Some(SpanSegment {
                    start_draw,
                    end_draw,
                    signature_hash: seg_hash,
                    all_identity_camera,
                });
            }
        } else if let Some(mut prev) = s.suffix
            && prev.end_draw == start_draw
        {
            prev.end_draw = end_draw;
            prev.signature_hash = mix_u64(prev.signature_hash, seg_hash);
            prev.all_identity_camera &= all_identity_camera;
            s.suffix = Some(prev);
        } else {
            s.suffix = Some(SpanSegment {
                start_draw,
                end_draw,
                signature_hash: seg_hash,
                all_identity_camera,
            });
        }
        self.hier_eval.root_span_state.set(Some(s));
    }

    fn clear_boolean_2d_memo_if_stale(&self) {
        let epoch = self.content_epoch.get();
        if self.hier_eval.boolean_2d_epoch.get() != epoch {
            self.hier_eval.boolean_2d_memo.borrow_mut().clear();
            self.hier_eval.boolean_2d_epoch.set(epoch);
        }
    }

    /// Look up a memoized 2D `Boolean` result for `(node_id, digest)`.
    #[inline]
    pub(crate) fn get_boolean_2d_memo(
        &self,
        node_id: EntityId,
        digest: u64,
    ) -> Option<Arc<kurbo::BezPath>> {
        self.clear_boolean_2d_memo_if_stale();
        let memo = self.hier_eval.boolean_2d_memo.borrow();
        let (cached_digest, path) = memo.get(&node_id)?;
        (*cached_digest == digest).then(|| Arc::clone(path))
    }

    /// Store a memoized 2D `Boolean` result for `(node_id, digest)`.
    pub(crate) fn insert_boolean_2d_memo(
        &self,
        node_id: EntityId,
        digest: u64,
        path: Arc<kurbo::BezPath>,
    ) {
        self.clear_boolean_2d_memo_if_stale();
        #[cfg(test)]
        self.hier_eval
            .boolean_2d_compute_count
            .set(self.hier_eval.boolean_2d_compute_count.get() + 1);
        let mut memo = self.hier_eval.boolean_2d_memo.borrow_mut();
        if memo.len() >= MAX_BOOLEAN_2D_MEMO_ENTRIES && !memo.contains_key(&node_id) {
            memo.clear();
        }
        memo.insert(node_id, (digest, path));
    }

    /// Activate the per-frame layout memo for the duration of the returned guard.
    #[inline]
    pub(crate) fn enter_frame_layout_memo(
        &self,
        entity_count: usize,
        time_ms: u64,
    ) -> FrameLayoutMemoGuard<'_> {
        let owns = self.hier_eval.frame_layout_memo.borrow_mut().begin(entity_count, time_ms);
        FrameLayoutMemoGuard { caches: self, owns }
    }

    /// Look up a dynamic container layout already computed during the current frame.
    #[inline]
    pub(crate) fn get_frame_layout(
        &self,
        id: EntityId,
        time_ms: u64,
    ) -> Option<Arc<crate::timeline::layout::LayoutPositions>> {
        self.hier_eval.frame_layout_memo.borrow().get(id, time_ms)
    }

    /// Store a dynamic container layout for reuse within the current frame.
    #[inline]
    pub(crate) fn insert_frame_layout(
        &self,
        id: EntityId,
        time_ms: u64,
        pos: Arc<crate::timeline::layout::LayoutPositions>,
    ) {
        self.hier_eval.frame_layout_memo.borrow_mut().insert(id, time_ms, pos);
    }

    /// Clear any pending direct-to-`Scene` shape handoff slot.
    #[inline]
    pub(crate) fn clear_pending_direct_shape(&self) {
        self.pending_direct_shape.borrow_mut().take();
    }

    /// Publish a direct-to-`Scene` shape draw for `id` to be consumed by `draw_node_commands`.
    #[inline]
    pub(crate) fn set_pending_direct_shape(&self, id: EntityId, draw: DirectShapeDraw) {
        *self.pending_direct_shape.borrow_mut() = Some((id, draw));
    }

    /// Consume the pending direct-to-`Scene` shape draw if it belongs to `id`.
    #[inline]
    pub(crate) fn take_pending_direct_shape(&self, id: EntityId) -> Option<DirectShapeDraw> {
        let mut slot = self.pending_direct_shape.borrow_mut();
        match slot.as_ref() {
            Some((owner, _)) if *owner == id => slot.take().map(|(_, draw)| draw),
            _ => None,
        }
    }

    /// Ensure `precise_bounds.slots` is sized to `world.tracks.len()`.
    /// Slots are indexed directly by `EntityId.index()` — no label cloning.
    pub(super) fn ensure_bounds_registry(&self, world: &crate::timeline::World) {
        let len = world.tracks.len();
        let mut table = self.precise_bounds.borrow_mut();
        if table.slots.len() < len {
            table.slots.resize(len, None);
        }
    }

    /// Clear the fast plot programs cache if the timeline mutation epoch has advanced.
    pub(crate) fn clear_fast_plot_programs_if_stale(&self) {
        if self.fast_plot_epoch.get() != self.content_epoch.get() {
            self.fast_plot_programs.borrow_mut().clear();
            self.pre_sampled_parametric.borrow_mut().clear();
            self.fast_plot_epoch.set(self.content_epoch.get());
        }
    }

    /// Retrieve a cached pre-sampled parametric curve covering `[d_start, d_end]`,
    /// or build and cache one via `build`.
    pub(crate) fn get_or_build_presampled_parametric<F>(
        &self,
        node_id: EntityId,
        d_start: f64,
        d_end: f64,
        build: F,
    ) -> Arc<crate::timeline::plot::PreSampledParametricCurve>
    where
        F: FnOnce() -> crate::timeline::plot::PreSampledParametricCurve,
    {
        self.clear_fast_plot_programs_if_stale();
        if let Some(existing) = self.pre_sampled_parametric.borrow().get(&node_id)
            && existing.covers(d_start, d_end)
        {
            return Arc::clone(existing);
        }
        let built = Arc::new(build());
        self.pre_sampled_parametric.borrow_mut().insert(node_id, Arc::clone(&built));
        built
    }

    /// Retrieve or compile a fast plot program for `key = (body_pointer, kind_or_arity)`.
    pub(crate) fn get_or_compile_fast_plot<F>(
        &self,
        key: (usize, usize),
        compile: F,
    ) -> Option<Arc<crate::timeline::plot::FastPlotProgram>>
    where
        F: FnOnce() -> Option<crate::timeline::plot::FastPlotProgram>,
    {
        self.clear_fast_plot_programs_if_stale();
        if let Some(entry) = self.fast_plot_programs.borrow().get(&key) {
            return entry.clone();
        }
        let compiled = compile().map(Arc::new);
        self.fast_plot_programs.borrow_mut().insert(key, compiled.clone());
        compiled
    }
}

impl Clone for EvalCaches {
    fn clone(&self) -> Self {
        Self::default()
    }
}
