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
    #[cfg(test)]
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

    /// Iterate active `(property_name, value)` pairs without allocating.
    pub(crate) fn for_each(&self, mut f: impl FnMut(&str, &Value)) {
        for (prop_id, val) in &self.entries {
            if let Some(name) = property_name_by_id(*prop_id) {
                f(name, val);
            }
        }
        if self.active_extra > 0 {
            for (name, val_opt) in &self.extra {
                if let Some(val) = val_opt {
                    f(name, val);
                }
            }
        }
    }

    /// String-keyed lookup checking built-in [`PropertyId`] entries first and
    /// falling back to non-registry keys when present.
    #[inline]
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
    pub(crate) fn get(&self, prop: &str) -> Option<&Value> {
        if self.active == 0 {
            return None;
        }
        self.entries
            .iter()
            .find_map(|(key, val)| (key == prop).then_some(val.as_ref()).flatten())
    }

    /// Iterate active `(property_name, value)` pairs without allocating.
    pub(crate) fn for_each(&self, mut f: impl FnMut(&str, &Value)) {
        if self.active == 0 {
            return;
        }
        for (key, val_opt) in &self.entries {
            if let Some(val) = val_opt {
                f(key, val);
            }
        }
    }

    #[inline]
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

#[derive(Clone, Copy, Debug)]
enum NodeOverridesInner<'a> {
    Entity(&'a EntityOverrides),
    Extra(&'a ExtraTargetOverrides),
    Map(&'a HashMap<String, Value>),
}

/// Borrowed view over a single target's per-frame overrides (entity slot,
/// non-entity target such as `"camera"`, or legacy string-keyed map).
#[derive(Clone, Copy, Debug)]
pub struct NodeOverrides<'a>(NodeOverridesInner<'a>);

impl<'a> From<&'a EntityOverrides> for NodeOverrides<'a> {
    #[inline]
    fn from(value: &'a EntityOverrides) -> Self {
        Self(NodeOverridesInner::Entity(value))
    }
}

impl<'a> From<&'a ExtraTargetOverrides> for NodeOverrides<'a> {
    #[inline]
    fn from(value: &'a ExtraTargetOverrides) -> Self {
        Self(NodeOverridesInner::Extra(value))
    }
}

impl<'a> From<&'a HashMap<String, Value>> for NodeOverrides<'a> {
    #[inline]
    fn from(value: &'a HashMap<String, Value>) -> Self {
        Self(NodeOverridesInner::Map(value))
    }
}

impl<'a> NodeOverrides<'a> {
    /// Wrap a legacy string-keyed map.
    #[inline]
    pub fn from_map(map: &'a HashMap<String, Value>) -> Self {
        Self(NodeOverridesInner::Map(map))
    }

    /// Look up `prop` by name, using O(1) descriptor id lookup on `Entity`.
    #[inline]
    pub fn get(&self, prop: &str) -> Option<&'a Value> {
        match self.0 {
            NodeOverridesInner::Entity(entity) => entity.get(prop),
            NodeOverridesInner::Extra(extra) => extra.get(prop),
            NodeOverridesInner::Map(map) => map.get(prop),
        }
    }

    /// Look up `prop_name` using a pre-resolved [`PropertyId`] when available.
    #[inline]
    pub(crate) fn get_by_id(&self, id: Option<PropertyId>, prop_name: &str) -> Option<&'a Value> {
        match self.0 {
            NodeOverridesInner::Entity(entity) => id.and_then(|pid| entity.get_by_id(pid)),
            NodeOverridesInner::Extra(extra) => extra.get(prop_name),
            NodeOverridesInner::Map(map) => map.get(prop_name),
        }
    }

    /// Return `true` if `prop` is overridden.
    #[inline]
    pub fn contains_key(&self, prop: &str) -> bool {
        self.get(prop).is_some()
    }

    /// Return `true` if any bit in `mask` is active (conservative `true` for
    /// non-entity/map views that do not maintain a bitmask).
    #[inline]
    pub(crate) fn has_any_mask(&self, mask: [u64; 4]) -> bool {
        match self.0 {
            NodeOverridesInner::Entity(entity) => entity.has_any_mask(mask),
            NodeOverridesInner::Extra(extra) => !extra.is_empty(),
            NodeOverridesInner::Map(map) => !map.is_empty(),
        }
    }

    /// Iterate active `(property_name, value)` pairs without allocating.
    pub(crate) fn for_each(&self, mut f: impl FnMut(&str, &Value)) {
        match self.0 {
            NodeOverridesInner::Entity(entity) => entity.for_each(&mut f),
            NodeOverridesInner::Extra(extra) => extra.for_each(&mut f),
            NodeOverridesInner::Map(map) => {
                for (k, v) in map {
                    f(k, v);
                }
            },
        }
    }
}

/// Process-constant [`PropertyId`]s and bitmasks for hot per-frame override consumers.
pub(crate) struct HotPropertyIds {
    pub(crate) at: Option<PropertyId>,
    pub(crate) position: Option<PropertyId>,
    pub(crate) shift: Option<PropertyId>,
    pub(crate) rotation: Option<PropertyId>,
    pub(crate) scale: Option<PropertyId>,
    pub(crate) opacity: Option<PropertyId>,
    pub(crate) size: Option<PropertyId>,
    pub(crate) extent: Option<PropertyId>,
    pub(crate) radius: Option<PropertyId>,
    pub(crate) radius_x: Option<PropertyId>,
    pub(crate) radius_y: Option<PropertyId>,
    pub(crate) transform: Option<PropertyId>,
    pub(crate) elevation: Option<PropertyId>,
    pub(crate) color: Option<PropertyId>,
    pub(crate) stroke: Option<PropertyId>,
    pub(crate) stroke_width: Option<PropertyId>,
    pub(crate) width: Option<PropertyId>,
    pub(crate) fill_opacity: Option<PropertyId>,
    pub(crate) line_cap: Option<PropertyId>,
    pub(crate) line_join: Option<PropertyId>,
    pub(crate) stroke_progress: Option<PropertyId>,
    pub(crate) corner_radius: Option<PropertyId>,
    pub(crate) commands: Option<PropertyId>,
    pub(crate) half_size_mask: [u64; 4],
    pub(crate) shape_style_mask: [u64; 4],
    pub(crate) transform_mask: [u64; 4],
}

fn mask_for_ids(ids: &[Option<PropertyId>]) -> [u64; 4] {
    let mut mask = [0u64; 4];
    for id in ids.iter().flatten() {
        let idx = id.0 as usize;
        if idx < INLINE_MASK_BITS {
            mask[idx >> 6] |= 1u64 << (idx & 63);
        }
    }
    mask
}

/// Return process-cached [`PropertyId`]s and property bitmasks for hot frame paths.
pub(crate) fn hot_property_ids() -> &'static HotPropertyIds {
    static IDS: std::sync::OnceLock<HotPropertyIds> = std::sync::OnceLock::new();
    IDS.get_or_init(|| {
        let at = resolve_property_id("at");
        let position = resolve_property_id("position");
        let shift = resolve_property_id("shift");
        let rotation = resolve_property_id("rotation");
        let scale = resolve_property_id("scale");
        let opacity = resolve_property_id("opacity");
        let size = resolve_property_id("size");
        let extent = resolve_property_id("extent");
        let radius = resolve_property_id("radius");
        let radius_x = resolve_property_id("radius_x");
        let radius_y = resolve_property_id("radius_y");
        let transform = resolve_property_id("transform");
        let elevation = resolve_property_id("elevation");
        let color = resolve_property_id("color");
        let stroke = resolve_property_id("stroke");
        let stroke_width = resolve_property_id("stroke_width");
        let width = resolve_property_id("width");
        let fill_opacity = resolve_property_id("fill_opacity");
        let line_cap = resolve_property_id("line_cap");
        let line_join = resolve_property_id("line_join");
        let stroke_progress = resolve_property_id("stroke_progress");
        let corner_radius = resolve_property_id("corner_radius");
        let commands = resolve_property_id("commands");

        HotPropertyIds {
            at,
            position,
            shift,
            rotation,
            scale,
            opacity,
            size,
            extent,
            radius,
            radius_x,
            radius_y,
            transform,
            elevation,
            color,
            stroke,
            stroke_width,
            width,
            fill_opacity,
            line_cap,
            line_join,
            stroke_progress,
            corner_radius,
            commands,
            half_size_mask: mask_for_ids(&[size, extent, radius, radius_x, radius_y]),
            shape_style_mask: mask_for_ids(&[
                color,
                stroke,
                stroke_width,
                width,
                fill_opacity,
                line_cap,
                line_join,
            ]),
            transform_mask: mask_for_ids(&[
                at, position, shift, rotation, scale, opacity, size, extent, radius, radius_x,
                radius_y, transform, elevation,
            ]),
        }
    })
}

/// Unified read-only view of frame overrides across typed [`FrameOverrides`]
/// and legacy [`ModifierOverrides`] callers.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum FrameOverridesRef<'a> {
    #[default]
    Empty,
    Typed(&'a FrameOverrides),
    Legacy(&'a ModifierOverrides),
}

impl<'a> From<&'a FrameOverrides> for FrameOverridesRef<'a> {
    #[inline]
    fn from(value: &'a FrameOverrides) -> Self {
        if value.is_empty() {
            Self::Empty
        } else {
            Self::Typed(value)
        }
    }
}

impl<'a> From<&'a ModifierOverrides> for FrameOverridesRef<'a> {
    #[inline]
    fn from(value: &'a ModifierOverrides) -> Self {
        if value.is_empty() {
            Self::Empty
        } else {
            Self::Legacy(value)
        }
    }
}

impl<'a> FrameOverridesRef<'a> {
    /// Convert a [`FrameOverridesSource`] into a [`FrameOverridesRef`].
    #[inline]
    pub(crate) fn from_source(source: FrameOverridesSource<'a>) -> Self {
        match source {
            FrameOverridesSource::Legacy(map) => Self::from(map),
            FrameOverridesSource::Typed(typed) => Self::from(typed),
        }
    }

    /// Return `true` when there are no overrides for any target.
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Typed(typed) => typed.is_empty(),
            Self::Legacy(map) => map.is_empty(),
        }
    }

    /// Return `true` if entity `id` has at least one active override.
    #[inline]
    pub(crate) fn has_entity(&self, world: &World, id: EntityId) -> bool {
        match self {
            Self::Empty => false,
            Self::Typed(typed) => typed.has_entity(id),
            Self::Legacy(map) => {
                !map.is_empty() && world.label(id).is_some_and(|label| map.contains_key(label))
            },
        }
    }

    /// Borrow overrides for entity `id` in O(1) when backed by [`FrameOverrides`].
    #[inline]
    pub(crate) fn get_by_id(&self, world: &World, id: EntityId) -> Option<NodeOverrides<'a>> {
        match self {
            Self::Empty => None,
            Self::Typed(typed) => typed.get_by_id(id).map(NodeOverrides::from),
            Self::Legacy(map) => {
                if map.is_empty() {
                    None
                } else {
                    world.label(id).and_then(|label| map.get(label)).map(NodeOverrides::from)
                }
            },
        }
    }

    /// Borrow overrides by authored target label (including non-entity targets
    /// such as `"camera"` or `"scene"`).
    #[inline]
    pub(crate) fn get(&self, world: &World, label: &str) -> Option<NodeOverrides<'a>> {
        match self {
            Self::Empty => None,
            Self::Typed(typed) => typed.get(world, label),
            Self::Legacy(map) => map.get(label).map(NodeOverrides::from),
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
    #[cfg(test)]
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
    pub(crate) fn get(&self, world: &World, label: &str) -> Option<NodeOverrides<'_>> {
        if let Some(id) = world.get_id(label) {
            return self.get_by_id(id).map(NodeOverrides::from);
        }
        self.get_extra(label).map(NodeOverrides::from)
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

    #[cfg(test)]
    fn contains_target_label(&self, world: &World, label: &str) -> bool {
        if let Some(id) = world.get_id(label) {
            return self.has_entity(id);
        }
        self.get_extra(label).is_some()
    }

    /// Synchronize active overrides into a legacy `ModifierOverrides` map while
    /// retaining existing target maps and property `String` keys for zero-alloc
    /// steady-state frames.
    #[cfg(test)]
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

    #[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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
