//! Tight blend-layer clip derivation and blend-mode track sampling.

use super::*;

/// Full-surface fallback when a tight clip cannot be proven correct.
#[inline]
pub(super) fn unbounded_blend_layer_rect() -> kurbo::Rect {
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
    /// Tight clips require matching coordinate spaces (no camera and an identity
    /// parent transform) and no enclosing or nested clip/effect scopes.
    pub(super) fn blend_bounds_are_safe(
        &self,
        node_id: EntityId,
        parent_transform: kurbo::Affine,
    ) -> bool {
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
    pub(super) fn blend_layer_clip_rect(&self, node_id: EntityId) -> Option<kurbo::Rect> {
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
}
