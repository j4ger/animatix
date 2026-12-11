//! `EvalCaches`: per-frame evaluation caches and their plot/primitive bookkeeping.

use super::{BoundsTable, EvalCaches};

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
            self.fast_plot_epoch.set(self.content_epoch.get());
        }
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
