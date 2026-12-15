//! Tier accessors (style, geometry, shape, text) and lightweight handle types
//! (`MethodTableId`, `PlanOwnership`) stored in [`World`].

use super::{EntityId, World};
use crate::timeline::animation_track::{GeometryTracks, ShapeTracks, StyleTracks, TextTracks};

/// Identifies an immutable component-method table for one expanded actor
/// instance. The handle is stored in the entity's World component slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MethodTableId(u32);

impl MethodTableId {
    /// Construct a method-table handle assigned by the build registry.
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// Return the registry key.
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Identifies the plan placement that owns a private actor.
///
/// The token is component data keyed by `EntityId`; it is not derived from or
/// looked up by the actor's label. Caller-owned actors have no ownership value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlanOwnership {
    mount_id: u64,
}

impl PlanOwnership {
    /// Create an ownership token for one mounted plan instance.
    pub(crate) const fn new(mount_id: u64) -> Self {
        Self { mount_id }
    }

    /// Return the unique plan-mount identity that owns this actor.
    pub const fn mount_id(self) -> u64 {
        self.mount_id
    }
}

impl World {
    /// Style tier for an entity.
    #[inline(always)]
    pub fn style(&self, id: EntityId) -> &StyleTracks {
        self.style.get(id)
    }

    /// Mutable style tier for an entity.
    #[inline(always)]
    pub fn style_mut(&mut self, id: EntityId) -> &mut StyleTracks {
        self.style.get_mut(id)
    }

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

    /// Precomputed or cached local-space bounding box for an entity.
    #[inline(always)]
    pub fn local_bounds(&self, id: EntityId) -> Option<kurbo::Rect> {
        self.local_bounds.get(id).map(|b| b.0)
    }

    /// Set the precomputed or cached local-space bounding box for an entity.
    pub fn set_local_bounds(&mut self, id: EntityId, bounds: kurbo::Rect) {
        self.local_bounds.insert(id, crate::timeline::LocalBoundsComponent(bounds));
    }

    /// Shape tier for an entity, when present.
    #[inline(always)]
    pub fn shape(&self, id: EntityId) -> Option<&ShapeTracks> {
        self.shape.get(id)
    }

    /// Ensure an entity has a shape tier and borrow it.
    #[inline(always)]
    pub fn ensure_shape(&mut self, id: EntityId) -> &mut ShapeTracks {
        self.shape.get_or_insert_with(id, ShapeTracks::default)
    }

    /// Shape tier for an entity, falling back to default static tracks when absent.
    #[inline(always)]
    pub fn shape_or_default(&self, id: EntityId) -> &ShapeTracks {
        self.shape.get(id).unwrap_or(&self.default_shape)
    }

    /// Text tier for an entity, when present.
    #[inline(always)]
    pub fn text(&self, id: EntityId) -> Option<&TextTracks> {
        self.text.get(id)
    }

    /// Ensure an entity has a text tier and borrow it.
    #[inline(always)]
    pub fn ensure_text(&mut self, id: EntityId) -> &mut TextTracks {
        self.text.get_or_insert_with(id, TextTracks::default)
    }

    /// Text tier for an entity, falling back to default static tracks when absent.
    #[inline(always)]
    pub fn text_or_default(&self, id: EntityId) -> &TextTracks {
        self.text.get(id).unwrap_or(&self.default_text)
    }
}
