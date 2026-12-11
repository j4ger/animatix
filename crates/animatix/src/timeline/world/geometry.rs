//! Geometry tier accessors.

use super::{EntityId, World};
use crate::timeline::animation_track::GeometryTracks;

impl World {
    /// Geometry tier for an entity.
    #[inline(always)]
    pub fn geometry(&self, id: EntityId) -> &GeometryTracks {
        self.geometry.get(id)
    }

    /// Mutable geometry tier for an entity.
    #[inline(always)]
    pub fn geometry_mut(&mut self, id: EntityId) -> &mut GeometryTracks {
        self.geometry.get_mut(id)
    }
}

impl World {
    /// Precomputed or cached local-space bounding box for an entity.
    #[inline(always)]
    pub fn local_bounds(&self, id: EntityId) -> Option<kurbo::Rect> {
        self.local_bounds.get(id).map(|b| b.0)
    }

    /// Set the precomputed or cached local-space bounding box for an entity.
    pub fn set_local_bounds(&mut self, id: EntityId, bounds: kurbo::Rect) {
        self.local_bounds.insert(id, crate::timeline::LocalBoundsComponent(bounds));
    }
}
