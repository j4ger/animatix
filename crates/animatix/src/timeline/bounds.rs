//! Dense per-frame precise-bounds storage (`BoundsTable`).

/// Dense per-frame precise-bounds storage (entity-id indexed).
///
/// `slots` is indexed directly by `EntityId.index()`; `written` lists this
/// frame's slots so clear, stash, and restore are flat `Vec<(u32, kurbo::Rect)>`
/// work — no string keys or hashing.
#[derive(Default)]
pub(super) struct BoundsTable {
    pub(super) slots: Vec<Option<kurbo::Rect>>,
    pub(super) written: Vec<u32>,
}

impl BoundsTable {
    /// Record bounds for `slot`, appending to [`Self::written`] on first write.
    pub(super) fn write(&mut self, slot: u32, rect: kurbo::Rect) {
        let index = slot as usize;
        if index >= self.slots.len() {
            // Only reachable if tracks changed without `invalidate_frame_cache`
            // (every public mutator funnels through it). Log rather than panic.
            tracing::warn!("bounds slot {slot} outside registry; bounds dropped for this frame");
            return;
        }
        if self.slots[index].is_none() {
            self.written.push(slot);
        }
        self.slots[index] = Some(rect);
    }

    /// Clear the current frame's entries. Sparse: touches only written slots.
    pub(super) fn clear_frame(&mut self) {
        for &slot in &self.written {
            self.slots[slot as usize] = None;
        }
        self.written.clear();
    }

    /// `(slot, bounds)` pairs for recorded entries from `written[from..]`. Pre-sized
    /// so the frame-end stash is one allocation.
    pub(super) fn pairs_from(&self, from: usize) -> Vec<(u32, kurbo::Rect)> {
        let mut pairs = Vec::with_capacity(self.written.len() - from);
        pairs.extend(self.written[from..].iter().filter_map(|&slot| {
            let rect = self.slots[slot as usize]?;
            Some((slot, rect))
        }));
        pairs
    }

    /// Intersect bounds recorded at or after `from` with `clip_bounds`, clearing
    /// slots that fall completely outside the active clip region.
    pub(super) fn clip_from(&mut self, from: usize, clip_bounds: kurbo::Rect) {
        if from >= self.written.len() {
            return;
        }
        for &slot in &self.written[from..] {
            if let Some(rect) = self.slots[slot as usize] {
                let clipped = rect.intersect(clip_bounds);
                self.slots[slot as usize] =
                    (clipped.width() > 0.0 && clipped.height() > 0.0).then_some(clipped);
            }
        }
    }

    /// Discard any bounds written since `from` without allocating.
    pub(super) fn rollback_from(&mut self, from: usize) {
        for slot in self.written.drain(from..) {
            if let Some(entry) = self.slots.get_mut(slot as usize) {
                *entry = None;
            }
        }
    }
}
