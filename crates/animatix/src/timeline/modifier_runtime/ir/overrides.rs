//! Typed per-frame property overrides keyed by `EntityId` and `PropertyId`.
//!
//! `FrameOverrides` replaces per-frame `HashMap<String, HashMap<String, Value>>`
//! allocations with a dense `EntityId`-indexed vector, an O(1) `PropertyId`
//! presence bitmask, inline `SmallVec` storage, and an O(dirty) `clear()` that
//! retains inner buffer and `String` key capacities across frames.

use std::collections::HashMap;

use animatix_core::property::{PROPERTY_DESCRIPTORS, PropertyId, descriptor_id};
use smallvec::SmallVec;

use super::ModifierOverrides;
use super::eval::FrameOverridesSource;
use crate::timeline::{EntityId, Timeline, Value, World};

const INLINE_MASK_BITS: usize = 256;

/// Resolve a property name to its canonical [`PropertyId`] when it is a
/// built-in property descriptor.
#[inline]
pub(crate) fn resolve_property_id(name: &str) -> Option<PropertyId> {
    descriptor_id(name)
}

/// Resolve a [`PropertyId`] back to its canonical `&'static str` name in O(1).
#[inline]
pub(crate) fn property_name_by_id(id: PropertyId) -> Option<&'static str> {
    PROPERTY_DESCRIPTORS.get(id.0 as usize).map(|d| d.name)
}

/// Per-entity property overrides for a single frame.
#[derive(Clone, Debug, Default)]
pub(crate) struct EntityOverrides {
    mask: [u64; 4],
    entries: SmallVec<[(PropertyId, Value); 4]>,
    extra: Vec<(String, Option<Value>)>,
    active_extra: usize,
    dirty: bool,
}

impl EntityOverrides {
    /// Returns `true` when no properties are overridden for this entity.
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.active_extra == 0
    }

    /// Number of overridden properties (built-in plus non-registry).
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.entries.len() + self.active_extra
    }

    /// O(1) bitmask presence test for built-in properties (`PropertyId < 256`),
    /// falling back to a linear scan for higher IDs.
    #[inline]
    pub(crate) fn has_property_id(&self, id: PropertyId) -> bool {
        let idx = id.0 as usize;
        if idx < INLINE_MASK_BITS {
            (self.mask[idx >> 6] & (1u64 << (idx & 63))) != 0
        } else {
            self.entries.iter().any(|(pid, _)| *pid == id)
        }
    }

    /// Return `true` if any bit in `mask` is active on this entity.
    #[inline]
    #[allow(dead_code)] // Used by Wave 2 scene_eval integration to short-circuit transform checks.
    pub(crate) fn has_any_mask(&self, mask: [u64; 4]) -> bool {
        ((self.mask[0] & mask[0])
            | (self.mask[1] & mask[1])
            | (self.mask[2] & mask[2])
            | (self.mask[3] & mask[3]))
            != 0
    }

    /// O(1)-guarded lookup by canonical [`PropertyId`].
    #[inline]
    pub(crate) fn get_by_id(&self, id: PropertyId) -> Option<&Value> {
        if !self.has_property_id(id) {
            return None;
        }
        self.entries.iter().find_map(|(pid, val)| (*pid == id).then_some(val))
    }

    /// String-keyed lookup checking built-in [`PropertyId`] entries first and
    /// falling back to non-registry keys when present.
    #[inline]
    #[allow(dead_code)] // Forward-looking helper for Wave 2 RenderFrame/EvaluateCtx integration.
    pub(crate) fn get(&self, prop: &str) -> Option<&Value> {
        if let Some(id) = resolve_property_id(prop)
            && let Some(val) = self.get_by_id(id)
        {
            return Some(val);
        }
        if self.active_extra > 0 {
            return self
                .extra
                .iter()
                .find_map(|(key, val)| (key == prop).then_some(val.as_ref()).flatten());
        }
        None
    }

    /// Return `true` if `prop` is overridden on this entity.
    #[inline]
    #[allow(dead_code)] // Forward-looking compatibility helper for Wave 2 scene_eval integration.
    pub(crate) fn contains_key(&self, prop: &str) -> bool {
        self.get(prop).is_some()
    }

    /// Insert or update an override on this entity.
    ///
    /// Pass `Some(id)` for built-in properties (resolved via [`resolve_property_id`])
    /// and `None` for non-registry keys (e.g. `view.azimuth_deg`, extension keys).
    pub(crate) fn set(&mut self, prop_id: Option<PropertyId>, prop_name: &str, value: Value) {
        if let Some(id) = prop_id {
            if self.has_property_id(id) {
                for (pid, slot) in &mut self.entries {
                    if *pid == id {
                        *slot = value;
                        return;
                    }
                }
            }
            let idx = id.0 as usize;
            if idx < INLINE_MASK_BITS {
                self.mask[idx >> 6] |= 1u64 << (idx & 63);
            }
            self.entries.push((id, value));
            return;
        }

        for (key, slot) in &mut self.extra {
            if key == prop_name {
                if slot.is_none() {
                    self.active_extra += 1;
                }
                *slot = Some(value);
                return;
            }
        }
        self.active_extra += 1;
        self.extra.push((prop_name.to_owned(), Some(value)));
    }

    /// Reset active entries for reuse while preserving heap allocations and
    /// `extra` string keys.
    fn clear(&mut self) {
        self.mask = [0; 4];
        self.entries.clear();
        if self.active_extra > 0 {
            for (_, slot) in &mut self.extra {
                *slot = None;
            }
            self.active_extra = 0;
        }
        self.dirty = false;
    }
}

/// Non-entity target overrides (such as `"camera"` or `"scene"`), retaining
/// target label and property `String` keys across frames.
#[derive(Clone, Debug)]
pub(crate) struct ExtraTargetOverrides {
    label: String,
    dirty: bool,
    active: usize,
    entries: SmallVec<[(String, Option<Value>); 4]>,
}

impl ExtraTargetOverrides {
    fn new(label: &str) -> Self {
        Self {
            label: label.to_owned(),
            dirty: false,
            active: 0,
            entries: SmallVec::new(),
        }
    }

    #[inline]
    #[allow(dead_code)] // Forward-looking helper for Wave 2 RenderFrame/EvaluateCtx integration.
    pub(crate) fn get(&self, prop: &str) -> Option<&Value> {
        if self.active == 0 {
            return None;
        }
        self.entries
            .iter()
            .find_map(|(key, val)| (key == prop).then_some(val.as_ref()).flatten())
    }

    #[inline]
    #[allow(dead_code)] // Forward-looking helper for Wave 2 RenderFrame/EvaluateCtx integration.
    pub(crate) fn len(&self) -> usize {
        self.active
    }

    #[inline]
    #[allow(dead_code)] // Forward-looking helper for Wave 2 RenderFrame/EvaluateCtx integration.
    pub(crate) fn is_empty(&self) -> bool {
        self.active == 0
    }

    fn set(&mut self, prop: &str, value: Value) {
        self.dirty = true;
        for (key, slot) in &mut self.entries {
            if key == prop {
                if slot.is_none() {
                    self.active += 1;
                }
                *slot = Some(value);
                return;
            }
        }
        self.active += 1;
        self.entries.push((prop.to_owned(), Some(value)));
    }

    fn clear(&mut self) {
        self.dirty = false;
        self.active = 0;
        for (_, slot) in &mut self.entries {
            *slot = None;
        }
    }
}

/// Compatibility view over either an entity override slot or a non-entity target.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)] // Forward-looking compatibility view for Wave 2 RenderFrame integration.
pub(crate) enum TargetOverrides<'a> {
    Entity(&'a EntityOverrides),
    Extra(&'a ExtraTargetOverrides),
}

impl<'a> TargetOverrides<'a> {
    #[inline]
    #[allow(dead_code)] // Forward-looking compatibility helper for Wave 2 RenderFrame integration.
    pub(crate) fn get(&self, prop: &str) -> Option<&'a Value> {
        match self {
            Self::Entity(entity) => entity.get(prop),
            Self::Extra(extra) => extra.get(prop),
        }
    }

    #[inline]
    #[allow(dead_code)] // Compatibility helper alongside `get` for Wave 2 consumers.
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Entity(entity) => entity.len(),
            Self::Extra(extra) => extra.len(),
        }
    }

    #[inline]
    #[allow(dead_code)] // Compatibility helper alongside `get` for Wave 2 consumers.
    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Self::Entity(entity) => entity.is_empty(),
            Self::Extra(extra) => extra.is_empty(),
        }
    }
}

/// Pooled per-frame property overrides keyed densely by [`EntityId`].
#[derive(Clone, Debug, Default)]
pub(crate) struct FrameOverrides {
    entities: Vec<EntityOverrides>,
    dirty_entities: Vec<EntityId>,
    extra_targets: Vec<ExtraTargetOverrides>,
    dirty_extra_targets: bool,
}

impl FrameOverrides {
    /// Create an empty override buffer.
    #[allow(dead_code)] // Forward-looking constructor for Wave 2 RenderFrame integration.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Ensure the dense entity table can index `0..len` without resizing on writes.
    pub(crate) fn ensure_entities(&mut self, len: usize) {
        if self.entities.len() < len {
            self.entities.resize_with(len, EntityOverrides::default);
        }
    }

    /// Return `true` when no entity or extra target has active overrides.
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.dirty_entities.is_empty() && !self.dirty_extra_targets
    }

    /// O(dirty) reset that retains `entities`, `SmallVec`, and `String` key capacity.
    pub(crate) fn clear(&mut self) {
        for id in self.dirty_entities.drain(..) {
            if let Some(entry) = self.entities.get_mut(id.index()) {
                entry.clear();
            }
        }
        if self.dirty_extra_targets {
            for target in &mut self.extra_targets {
                if target.dirty {
                    target.clear();
                }
            }
            self.dirty_extra_targets = false;
        }
    }

    /// Return `true` if `id` has at least one active override this frame.
    #[inline]
    pub(crate) fn has_entity(&self, id: EntityId) -> bool {
        self.entities.get(id.index()).is_some_and(|entry| !entry.is_empty())
    }

    /// Borrow active overrides for `id`, or `None` when none are set.
    #[inline]
    #[allow(dead_code)] // Forward-looking O(1) accessor for Wave 2 RenderFrame/EvaluateCtx integration.
    pub(crate) fn get_by_id(&self, id: EntityId) -> Option<&EntityOverrides> {
        self.entities.get(id.index()).filter(|entry| !entry.is_empty())
    }

    /// Write an override directly to `id` with an optional pre-resolved [`PropertyId`].
    pub(crate) fn set_by_id(
        &mut self,
        id: EntityId,
        prop_id: Option<PropertyId>,
        prop_name: &str,
        value: Value,
    ) {
        if !id.is_valid() {
            return;
        }
        let idx = id.index();
        if idx >= self.entities.len() {
            self.entities.resize_with(idx + 1, EntityOverrides::default);
        }
        let entry = &mut self.entities[idx];
        if !entry.dirty {
            entry.dirty = true;
            self.dirty_entities.push(id);
        }
        entry.set(prop_id, prop_name, value);
    }

    /// Write an override by authored label against `timeline`.
    #[allow(dead_code)] // Convenience wrapper over `set_by_world_label` for Timeline-scoped callers.
    pub(crate) fn set_by_label(
        &mut self,
        timeline: &Timeline,
        label: &str,
        prop: &str,
        value: Value,
    ) {
        self.set_by_world_label(&timeline.world, label, prop, value);
    }

    /// Write an override by authored label against `world`, falling back to
    /// `extra_targets` for non-entity targets such as `"camera"`.
    pub(crate) fn set_by_world_label(
        &mut self,
        world: &World,
        label: &str,
        prop: &str,
        value: Value,
    ) {
        let prop_id = resolve_property_id(prop);
        if let Some(id) = world.get_id(label) {
            self.set_by_id(id, prop_id, prop, value);
        } else {
            self.set_extra_target(label, prop, value);
        }
    }

    fn set_extra_target(&mut self, label: &str, prop: &str, value: Value) {
        self.dirty_extra_targets = true;
        for target in &mut self.extra_targets {
            if target.label == label {
                target.set(prop, value);
                return;
            }
        }
        let mut target = ExtraTargetOverrides::new(label);
        target.set(prop, value);
        self.extra_targets.push(target);
    }

    /// Compatibility label lookup across both world entities and non-entity targets.
    #[inline]
    #[allow(dead_code)] // Forward-looking compatibility accessor for Wave 2 integration.
    pub(crate) fn get(&self, world: &World, label: &str) -> Option<TargetOverrides<'_>> {
        if let Some(id) = world.get_id(label) {
            return self.get_by_id(id).map(TargetOverrides::Entity);
        }
        self.get_extra(label).map(TargetOverrides::Extra)
    }

    /// Borrow active overrides for a non-entity target (e.g. `"camera"`).
    #[inline]
    pub(crate) fn get_extra(&self, label: &str) -> Option<&ExtraTargetOverrides> {
        if !self.dirty_extra_targets {
            return None;
        }
        self.extra_targets
            .iter()
            .find(|target| target.dirty && target.active > 0 && target.label == label)
    }

    fn contains_target_label(&self, world: &World, label: &str) -> bool {
        if let Some(id) = world.get_id(label) {
            return self.has_entity(id);
        }
        self.get_extra(label).is_some()
    }

    /// Synchronize active overrides into a legacy `ModifierOverrides` map while
    /// retaining existing target maps and property `String` keys for zero-alloc
    /// steady-state frames.
    pub(crate) fn fill_legacy_map(&self, world: &World, out: &mut ModifierOverrides) {
        if self.is_empty() {
            out.clear();
            return;
        }
        let written_targets = self.write_into_legacy_map(world, out, true);
        if out.len() > written_targets {
            out.retain(|label, _| self.contains_target_label(world, label));
        }
    }

    /// Merge active overrides into a legacy `ModifierOverrides` map without
    /// discarding pre-populated targets or properties (e.g. `suppressed_actors`).
    pub(crate) fn merge_into_legacy_map(&self, world: &World, out: &mut ModifierOverrides) {
        if self.is_empty() {
            return;
        }
        let _ = self.write_into_legacy_map(world, out, false);
    }

    fn write_into_legacy_map(
        &self,
        world: &World,
        out: &mut ModifierOverrides,
        prune_inner: bool,
    ) -> usize {
        let mut written_targets = 0usize;
        for &id in &self.dirty_entities {
            let Some(entry) = self.entities.get(id.index()) else {
                continue;
            };
            if entry.is_empty() {
                continue;
            }
            let Some(label) = world.label(id) else {
                continue;
            };
            written_targets += 1;
            sync_target_map(out, label, entry.len(), |inner| {
                sync_entity_entries(entry, inner, prune_inner);
            });
        }
        if self.dirty_extra_targets {
            for target in &self.extra_targets {
                if !target.dirty || target.active == 0 {
                    continue;
                }
                written_targets += 1;
                sync_target_map(out, &target.label, target.active, |inner| {
                    sync_extra_entries(target, inner, prune_inner);
                });
            }
        }
        written_targets
    }
}

fn sync_target_map(
    out: &mut ModifierOverrides,
    label: &str,
    expected_len: usize,
    populate: impl FnOnce(&mut HashMap<String, Value>),
) {
    if let Some(inner) = out.get_mut(label) {
        populate(inner);
    } else {
        let mut inner = HashMap::with_capacity(expected_len.max(4));
        populate(&mut inner);
        out.insert(label.to_owned(), inner);
    }
}

fn sync_entity_entries(entry: &EntityOverrides, inner: &mut HashMap<String, Value>, prune: bool) {
    let mut written = 0usize;
    for (prop_id, val) in &entry.entries {
        let Some(prop_name) = property_name_by_id(*prop_id) else {
            continue;
        };
        written += 1;
        upsert_legacy_prop(inner, prop_name, val);
    }
    if entry.active_extra > 0 {
        for (prop_name, val_opt) in &entry.extra {
            let Some(val) = val_opt else {
                continue;
            };
            written += 1;
            upsert_legacy_prop(inner, prop_name, val);
        }
    }
    if prune && inner.len() > written {
        inner.retain(|prop, _| entry.get(prop).is_some());
    }
}

fn sync_extra_entries(
    target: &ExtraTargetOverrides,
    inner: &mut HashMap<String, Value>,
    prune: bool,
) {
    let mut written = 0usize;
    for (prop_name, val_opt) in &target.entries {
        let Some(val) = val_opt else {
            continue;
        };
        written += 1;
        upsert_legacy_prop(inner, prop_name, val);
    }
    if prune && inner.len() > written {
        inner.retain(|prop, _| target.get(prop).is_some());
    }
}

#[inline]
fn upsert_legacy_prop(inner: &mut HashMap<String, Value>, prop_name: &str, val: &Value) {
    if let Some(slot) = inner.get_mut(prop_name) {
        *slot = val.clone();
    } else {
        inner.insert(prop_name.to_owned(), val.clone());
    }
}

/// Unified write target implemented by both legacy [`ModifierOverrides`] and
/// typed [`FrameOverrides`], keeping modifier execution paths single-sourced.
pub(crate) trait OverrideSink {
    fn record_resolved(
        &mut self,
        world: Option<&World>,
        entity: Option<EntityId>,
        label: &str,
        prop_id: Option<PropertyId>,
        prop_name: &str,
        value: &Value,
    );

    fn as_frame_overrides_source(&self) -> FrameOverridesSource<'_>;
}

impl OverrideSink for ModifierOverrides {
    #[inline]
    fn record_resolved(
        &mut self,
        _world: Option<&World>,
        _entity: Option<EntityId>,
        label: &str,
        _prop_id: Option<PropertyId>,
        prop_name: &str,
        value: &Value,
    ) {
        super::exec::record_override(self, label, prop_name, value);
    }

    #[inline]
    fn as_frame_overrides_source(&self) -> FrameOverridesSource<'_> {
        FrameOverridesSource::Legacy(self)
    }
}

impl OverrideSink for FrameOverrides {
    #[inline]
    fn record_resolved(
        &mut self,
        world: Option<&World>,
        entity: Option<EntityId>,
        label: &str,
        prop_id: Option<PropertyId>,
        prop_name: &str,
        value: &Value,
    ) {
        if let Some(id) = entity {
            self.set_by_id(id, prop_id, prop_name, value.clone());
        } else if let Some(id) = world.and_then(|w| w.get_id(label)) {
            self.set_by_id(id, prop_id, prop_name, value.clone());
        } else {
            self.set_extra_target(label, prop_name, value.clone());
        }
    }

    #[inline]
    fn as_frame_overrides_source(&self) -> FrameOverridesSource<'_> {
        FrameOverridesSource::Typed(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_retains_entity_buffers_smallvec_spill_and_string_keys() {
        let mut overrides = FrameOverrides::new();
        overrides.ensure_entities(16);
        let id = EntityId(3);

        // Exceed inline SmallVec(4) capacity to force a heap spill, plus extra string key.
        let props = ["at", "size", "rotation", "scale", "opacity", "color"];
        for (i, prop) in props.iter().enumerate() {
            let pid = resolve_property_id(prop).unwrap();
            overrides.set_by_id(id, Some(pid), prop, Value::Num(i as f64));
        }
        overrides.set_by_id(id, None, "view.azimuth_deg", Value::Num(45.0));
        overrides.set_extra_target("camera", "at", Value::Vec2([1.0, 2.0]));
        assert_eq!(overrides.dirty_entities, vec![id]);

        let entities_ptr = overrides.entities.as_ptr();
        let entities_cap = overrides.entities.capacity();
        let entries_ptr = overrides.entities[id.index()].entries.as_ptr();
        let entries_cap = overrides.entities[id.index()].entries.capacity();
        let extra_key_ptr = overrides.entities[id.index()].extra[0].0.as_ptr();
        let extra_target_label_ptr = overrides.extra_targets[0].label.as_ptr();
        let extra_target_prop_ptr = overrides.extra_targets[0].entries[0].0.as_ptr();

        overrides.clear();
        assert!(overrides.is_empty());
        assert!(overrides.dirty_entities.is_empty());
        assert_eq!(overrides.entities.as_ptr(), entities_ptr);
        assert_eq!(overrides.entities.capacity(), entities_cap);

        // Rewrite on frame 2: every buffer and String key allocation is reused in place.
        for (i, prop) in props.iter().enumerate() {
            let pid = resolve_property_id(prop).unwrap();
            overrides.set_by_id(id, Some(pid), prop, Value::Num((i + 10) as f64));
        }
        overrides.set_by_id(id, None, "view.azimuth_deg", Value::Num(90.0));
        overrides.set_extra_target("camera", "at", Value::Vec2([3.0, 4.0]));

        assert_eq!(overrides.entities[id.index()].entries.as_ptr(), entries_ptr);
        assert_eq!(overrides.entities[id.index()].entries.capacity(), entries_cap);
        assert_eq!(overrides.entities[id.index()].extra[0].0.as_ptr(), extra_key_ptr);
        assert_eq!(overrides.extra_targets[0].label.as_ptr(), extra_target_label_ptr);
        assert_eq!(overrides.extra_targets[0].entries[0].0.as_ptr(), extra_target_prop_ptr);
        assert_eq!(
            overrides.get_by_id(id).unwrap().get("view.azimuth_deg"),
            Some(&Value::Num(90.0))
        );
        assert_eq!(
            overrides.get_extra("camera").unwrap().get("at"),
            Some(&Value::Vec2([3.0, 4.0]))
        );
    }

    #[test]
    fn high_property_ids_above_mask_bits_work_via_entries_fallback() {
        let mut overrides = FrameOverrides::new();
        let id = EntityId(0);
        let high = PropertyId(300);
        overrides.set_by_id(id, Some(high), "future_prop", Value::Bool(true));
        let ent = overrides.get_by_id(id).unwrap();
        assert!(ent.has_property_id(high));
        assert_eq!(ent.get_by_id(high), Some(&Value::Bool(true)));
        overrides.set_by_id(id, Some(high), "future_prop", Value::Bool(false));
        assert_eq!(overrides.get_by_id(id).unwrap().get_by_id(high), Some(&Value::Bool(false)));
    }
}
