//! `EvalCaches`: per-frame evaluation caches and their plot/primitive bookkeeping.

use super::{BoundsTable, DebugRenderOptions, EntityId, EvalCaches, HitRegion, SceneDimensions};

static NEXT_TIMELINE_INSTANCE_ID: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(1);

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

/// Geometry payload for the direct-to-`Scene` shape fast path (no `Vec<VelloPath>` or `Vec<RenderCommand>`).
pub(crate) enum DirectShapeGeometry {
    /// Axis-aligned rectangle emitted via `Scene::fill_rect` / `Scene::stroke_rect`.
    Rect(kurbo::Rect),
    /// Shared memoized path (e.g. `RoundedRect` or `Ellipse`) emitted via `Scene::fill_path` / `Scene::stroke_path`.
    Path(std::sync::Arc<kurbo::BezPath>),
}

/// Direct-to-`Scene` shape draw handed off from `evaluate_behavior_commands` to `draw_node_commands`.
pub(crate) struct DirectShapeDraw {
    pub(crate) geometry: DirectShapeGeometry,
    pub(crate) local_bounds: kurbo::Rect,
    pub(crate) fill: Option<peniko::Color>,
    pub(crate) stroke: Option<(peniko::Color, f32)>,
}

/// Cache key for a coalesced contiguous run of `>= 2` static root subtrees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct StaticRunKey {
    pub(crate) first_root_idx: usize,
    pub(crate) len: usize,
    pub(crate) dimensions: SceneDimensions,
    pub(crate) collect_items: bool,
    pub(crate) debug_options: DebugRenderOptions,
    /// Background RGBA bits when `first_root_idx == 0` (the background `FillRect`
    /// is merged as draw 0 of the cached run scene).
    pub(crate) bg_bits: Option<[u32; 4]>,
    /// Camera full affine bits when any root in the run has a non-identity camera transform.
    pub(crate) camera_affine_bits: Option<[u64; 6]>,
}

/// Cached output of a coalesced contiguous static root run.
pub(crate) struct StaticRunEntry {
    pub(crate) scene: crate::scene::Scene,
    pub(crate) bounds: Vec<(u32, kurbo::Rect)>,
    pub(crate) items: Vec<crate::timeline::scene_program::SceneItem>,
    pub(crate) hit_regions: Vec<HitRegion<EntityId>>,
}

/// Map of coalesced static root runs, cleared by `EvalCaches::clear()`.
pub(crate) type StaticRunCache =
    std::cell::RefCell<std::collections::HashMap<StaticRunKey, StaticRunEntry>>;

impl BoundsTable {
    /// Reuse `out` to collect `(slot, bounds)` pairs for recorded entries from `written[from..]`.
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
    ) -> std::sync::Arc<crate::timeline::plot::PreSampledParametricCurve>
    where
        F: FnOnce() -> crate::timeline::plot::PreSampledParametricCurve,
    {
        self.clear_fast_plot_programs_if_stale();
        if let Some(existing) = self.pre_sampled_parametric.borrow().get(&node_id)
            && existing.covers(d_start, d_end)
        {
            return std::sync::Arc::clone(existing);
        }
        let built = std::sync::Arc::new(build());
        self.pre_sampled_parametric
            .borrow_mut()
            .insert(node_id, std::sync::Arc::clone(&built));
        built
    }

    /// Retrieve or compile a fast plot program for `key = (body_pointer, kind_or_arity)`.
    pub(crate) fn get_or_compile_fast_plot<F>(
        &self,
        key: (usize, usize),
        compile: F,
    ) -> Option<std::sync::Arc<crate::timeline::plot::FastPlotProgram>>
    where
        F: FnOnce() -> Option<crate::timeline::plot::FastPlotProgram>,
    {
        self.clear_fast_plot_programs_if_stale();
        if let Some(entry) = self.fast_plot_programs.borrow().get(&key) {
            return entry.clone();
        }
        let compiled = compile().map(std::sync::Arc::new);
        self.fast_plot_programs.borrow_mut().insert(key, compiled.clone());
        compiled
    }
}

impl Clone for EvalCaches {
    fn clone(&self) -> Self {
        Self::default()
    }
}
