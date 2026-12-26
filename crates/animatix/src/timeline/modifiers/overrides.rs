//! Typed per-frame property overrides keyed by `EntityId` and `PropertyId`.
//!
//! `FrameOverrides` replaces per-frame `HashMap<String, HashMap<String, Value>>`
//! allocations with an L1-resident active-entity bitset, a compact `EntityId -> slot`
//! index table, pooled `EntityOverrides` slots with an O(1) `PropertyId` bitmask,
//! and an O(dirty) `clear()` that retains inner buffer and `String` key capacities
//! across frames.

use std::collections::HashMap;

use animatix_core::property::{PROPERTY_DESCRIPTORS, PropertyId, descriptor_id};
use smallvec::SmallVec;

/// Legacy string-keyed per-frame property override map.
pub type ModifierOverrides = HashMap<String, HashMap<String, Value>>;

/// Record a property override into `overrides`, avoiding string allocations when
/// keys already exist in the buffer.
#[inline]
pub(crate) fn record_override(
    overrides: &mut ModifierOverrides,
    target: &str,
    property: &str,
    value: &Value,
) {
    if let Some(inner) = overrides.get_mut(target) {
        if let Some(entry) = inner.get_mut(property) {
            *entry = value.clone();
        } else {
            inner.insert(property.to_string(), value.clone());
        }
    } else {
        let mut inner = HashMap::with_capacity(4);
        inner.insert(property.to_string(), value.clone());
        overrides.insert(target.to_string(), inner);
    }
}
use crate::timeline::{EntityId, Timeline, Value, World};

const INLINE_MASK_WORDS: usize = 6;
const INLINE_MASK_BITS: usize = INLINE_MASK_WORDS * 64;
const UNASSIGNED_SLOT: u32 = u32::MAX;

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
    mask: [u64; INLINE_MASK_WORDS],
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

    /// O(1) bitmask presence test for built-in properties (`PropertyId < INLINE_MASK_BITS`),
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
    pub(crate) fn has_any_mask(&self, mask: [u64; INLINE_MASK_WORDS]) -> bool {
        self.mask.iter().zip(mask).any(|(&a, b)| (a & b) != 0)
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
    #[inline]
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
        self.mask = [0; INLINE_MASK_WORDS];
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
    pub(crate) fn has_any_mask(&self, mask: [u64; INLINE_MASK_WORDS]) -> bool {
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
    pub(crate) pivot: Option<PropertyId>,
    pub(crate) rotation: Option<PropertyId>,
    pub(crate) scale: Option<PropertyId>,
    pub(crate) scale_x: Option<PropertyId>,
    pub(crate) scale_y: Option<PropertyId>,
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
    pub(crate) height: Option<PropertyId>,
    pub(crate) fill_opacity: Option<PropertyId>,
    pub(crate) line_cap: Option<PropertyId>,
    pub(crate) line_join: Option<PropertyId>,
    pub(crate) stroke_progress: Option<PropertyId>,
    pub(crate) stroke_start: Option<PropertyId>,
    pub(crate) stroke_end: Option<PropertyId>,
    pub(crate) start_angle: Option<PropertyId>,
    pub(crate) end_angle: Option<PropertyId>,
    pub(crate) inner_radius: Option<PropertyId>,
    pub(crate) corner_radius: Option<PropertyId>,
    pub(crate) commands: Option<PropertyId>,
    pub(crate) z_index: Option<PropertyId>,
    pub(crate) half_size_mask: [u64; INLINE_MASK_WORDS],
    pub(crate) shape_style_mask: [u64; INLINE_MASK_WORDS],
    pub(crate) transform_mask: [u64; INLINE_MASK_WORDS],
    pub(crate) stylize_mask: [u64; INLINE_MASK_WORDS],
}

pub(crate) fn is_stylize_property_id(id: PropertyId) -> bool {
    let idx = id.0 as usize;
    if idx >= INLINE_MASK_BITS {
        return false;
    }
    let mask = hot_property_ids().stylize_mask;
    (mask[idx >> 6] & (1u64 << (idx & 63))) != 0
}

fn mask_for_ids(ids: &[Option<PropertyId>]) -> [u64; INLINE_MASK_WORDS] {
    let mut mask = [0u64; INLINE_MASK_WORDS];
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
        let pivot = resolve_property_id("pivot");
        let rotation = resolve_property_id("rotation");
        let scale = resolve_property_id("scale");
        let scale_x = resolve_property_id("scale_x");
        let scale_y = resolve_property_id("scale_y");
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
        let height = resolve_property_id("height");
        let fill_opacity = resolve_property_id("fill_opacity");
        let line_cap = resolve_property_id("line_cap");
        let line_join = resolve_property_id("line_join");
        let stroke_progress = resolve_property_id("stroke_progress");
        let stroke_start = resolve_property_id("stroke_start");
        let stroke_end = resolve_property_id("stroke_end");
        let start_angle = resolve_property_id("start_angle");
        let end_angle = resolve_property_id("end_angle");
        let inner_radius = resolve_property_id("inner_radius");
        let corner_radius = resolve_property_id("corner_radius");
        let commands = resolve_property_id("commands");
        let z_index = resolve_property_id("z_index");

        HotPropertyIds {
            at,
            position,
            shift,
            pivot,
            rotation,
            scale,
            scale_x,
            scale_y,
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
            height,
            fill_opacity,
            line_cap,
            line_join,
            stroke_progress,
            stroke_start,
            stroke_end,
            start_angle,
            end_angle,
            inner_radius,
            corner_radius,
            commands,
            z_index,
            half_size_mask: mask_for_ids(&[
                size, extent, radius, radius_x, radius_y, width, height,
            ]),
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
                at, position, shift, pivot, rotation, scale, scale_x, scale_y, opacity, size,
                extent, radius, radius_x, radius_y, width, height, transform, elevation,
            ]),
            stylize_mask: mask_for_ids(&[
                resolve_property_id("render_style"),
                resolve_property_id("sketch_roughness"),
                resolve_property_id("fill_style"),
                resolve_property_id("sketch_seed"),
                resolve_property_id("sketch_passes"),
                resolve_property_id("boil_fps"),
                resolve_property_id("stroke_brush"),
                resolve_property_id("stroke_overshoot"),
                resolve_property_id("fill_offset"),
                resolve_property_id("fill_density"),
            ]),
        }
    })
}

/// Read-only view over a frame's typed [`FrameOverrides`] (or [`Self::Empty`]).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum FrameOverridesRef<'a> {
    #[default]
    Empty,
    Typed(&'a FrameOverrides),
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

impl<'a> FrameOverridesRef<'a> {
    /// Return `true` when there are no overrides for any target.
    #[inline(always)]
    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Typed(typed) => typed.is_empty(),
        }
    }

    /// Return `true` when at least one entity has an active `z_index` override this frame.
    #[inline(always)]
    pub(crate) fn has_z_index(&self) -> bool {
        match self {
            Self::Empty => false,
            Self::Typed(typed) => typed.has_z_index(),
        }
    }

    /// Return `true` if entity `id` has at least one active override.
    #[inline(always)]
    pub(crate) fn has_entity(&self, _world: &World, id: EntityId) -> bool {
        match self {
            Self::Empty => false,
            Self::Typed(typed) => typed.has_entity(id),
        }
    }

    /// Borrow overrides for entity `id` in O(1).
    #[inline(always)]
    pub(crate) fn get_by_id(&self, _world: &World, id: EntityId) -> Option<NodeOverrides<'a>> {
        match self {
            Self::Empty => None,
            Self::Typed(typed) => typed.get_by_id(id).map(NodeOverrides::from),
        }
    }

    /// Borrow overrides by authored target label (including non-entity targets
    /// such as `"camera"` or `"scene"`).
    #[inline]
    pub(crate) fn get(&self, world: &World, label: &str) -> Option<NodeOverrides<'a>> {
        match self {
            Self::Empty => None,
            Self::Typed(typed) => typed.get(world, label),
        }
    }
}

/// Pooled per-frame property overrides keyed densely by [`EntityId`].
#[derive(Clone, Debug, Default)]
pub struct FrameOverrides {
    /// 1 bit per `EntityId::index()` marking active entity overrides this frame.
    active_words: Vec<u64>,
    /// Compact `EntityId::index() -> slot` lookup (`UNASSIGNED_SLOT` until first write).
    entity_slots: Vec<u32>,
    /// Pooled override slots allocated only for entities that actually receive overrides.
    slots: Vec<EntityOverrides>,
    /// `(EntityId, slot)` pairs dirtied this frame for O(dirty) `clear()`.
    dirty_entities: Vec<(EntityId, u32)>,
    extra_targets: Vec<ExtraTargetOverrides>,
    dirty_extra_targets: bool,
    has_z_index: bool,
}

impl FrameOverrides {
    /// Create an empty override buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ensure the active bitset and slot index cover `0..len` without resizing on writes.
    #[inline]
    pub(crate) fn ensure_entities(&mut self, len: usize) {
        let words = len.div_ceil(64);
        if self.active_words.len() < words {
            self.active_words.resize(words, 0);
        }
        if self.entity_slots.len() < len {
            self.entity_slots.resize(len, UNASSIGNED_SLOT);
        }
    }

    /// Return `true` when no entity or extra target has active overrides.
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.dirty_entities.is_empty() && !self.dirty_extra_targets
    }

    /// Return `true` when at least one target received a `z_index` override this frame.
    #[inline(always)]
    pub(crate) fn has_z_index(&self) -> bool {
        self.has_z_index
    }

    /// Number of targets (entities and non-entity targets) with active overrides.
    pub fn len(&self) -> usize {
        let extra = if self.dirty_extra_targets {
            self.extra_targets.iter().filter(|t| t.dirty && t.active > 0).count()
        } else {
            0
        };
        self.dirty_entities.len() + extra
    }

    /// Iterate active target override views without allocating.
    pub fn values(&self) -> impl Iterator<Item = NodeOverrides<'_>> {
        let entities = self.dirty_entities.iter().filter_map(|&(_, slot)| {
            self.slots.get(slot as usize).filter(|e| !e.is_empty()).map(NodeOverrides::from)
        });
        let extras = self
            .extra_targets
            .iter()
            .filter(|t| self.dirty_extra_targets && t.dirty && t.active > 0)
            .map(NodeOverrides::from);
        entities.chain(extras)
    }

    /// O(dirty) reset that retains slot assignments, `SmallVec`, and `String` key capacity.
    pub fn clear(&mut self) {
        for (id, slot) in self.dirty_entities.drain(..) {
            let idx = id.index();
            if let Some(word) = self.active_words.get_mut(idx >> 6) {
                *word = 0;
            }
            if let Some(entry) = self.slots.get_mut(slot as usize) {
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
        self.has_z_index = false;
    }

    /// Return `true` if `id` has at least one active override this frame (single bit test).
    #[inline(always)]
    pub(crate) fn has_entity(&self, id: EntityId) -> bool {
        let idx = id.index();
        self.active_words
            .get(idx >> 6)
            .is_some_and(|&word| (word & (1u64 << (idx & 63))) != 0)
    }

    /// Borrow active overrides for `id`, or `None` when none are set.
    #[inline(always)]
    pub(crate) fn get_by_id(&self, id: EntityId) -> Option<&EntityOverrides> {
        if !self.has_entity(id) {
            return None;
        }
        let slot = *self.entity_slots.get(id.index())?;
        self.slots.get(slot as usize).filter(|entry| !entry.is_empty())
    }

    /// Write an override directly to `id` with an optional pre-resolved [`PropertyId`].
    #[inline]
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
        if idx >= self.entity_slots.len() {
            self.ensure_entities(idx + 1);
        }
        let mut slot = self.entity_slots[idx];
        if slot == UNASSIGNED_SLOT {
            slot = self.slots.len() as u32;
            self.slots.push(EntityOverrides::default());
            self.entity_slots[idx] = slot;
        }
        let entry = &mut self.slots[slot as usize];
        if !entry.dirty {
            entry.dirty = true;
            self.active_words[idx >> 6] |= 1u64 << (idx & 63);
            self.dirty_entities.push((id, slot));
        }
        if match prop_id {
            Some(pid) => Some(pid) == hot_property_ids().z_index,
            None => prop_name == "z_index",
        } {
            self.has_z_index = true;
        }
        entry.set(prop_id, prop_name, value);
    }

    /// Write an override by authored label against `timeline`.
    pub fn set_by_label(&mut self, timeline: &Timeline, label: &str, prop: &str, value: Value) {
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

    pub(crate) fn set_extra_target(&mut self, label: &str, prop: &str, value: Value) {
        if prop == "z_index" {
            self.has_z_index = true;
        }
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

    /// Label lookup across both world entities and non-entity targets (e.g. `"camera"`).
    #[inline]
    pub fn get(&self, world: &World, label: &str) -> Option<NodeOverrides<'_>> {
        if let Some(id) = world.get_id(label) {
            return self.get_by_id(id).map(NodeOverrides::from);
        }
        self.get_extra(label).map(NodeOverrides::from)
    }

    /// Borrow active overrides for `label` in `timeline` (entities and non-entity targets).
    #[inline]
    pub fn get_for(&self, timeline: &Timeline, label: &str) -> Option<NodeOverrides<'_>> {
        self.get(&timeline.world, label)
    }

    /// Look up a single overridden property value on `label` in `timeline`.
    #[inline]
    pub fn get_value(&self, timeline: &Timeline, label: &str, prop: &str) -> Option<&Value> {
        self.get(&timeline.world, label)?.get(prop)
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
}

/// Write target implemented by [`FrameOverrides`] and standalone [`ModifierOverrides`]
/// callers (`execute_modifier_ir`).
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

    #[inline]
    fn record_resolved_owned(
        &mut self,
        world: Option<&World>,
        entity: Option<EntityId>,
        label: &str,
        prop_id: Option<PropertyId>,
        prop_name: &str,
        value: Value,
    ) {
        self.record_resolved(world, entity, label, prop_id, prop_name, &value);
    }

    fn as_frame_overrides_ref(&self) -> FrameOverridesRef<'_>;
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
        record_override(self, label, prop_name, value);
    }

    #[inline]
    fn as_frame_overrides_ref(&self) -> FrameOverridesRef<'_> {
        FrameOverridesRef::Empty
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
        self.record_resolved_owned(world, entity, label, prop_id, prop_name, value.clone());
    }

    #[inline]
    fn record_resolved_owned(
        &mut self,
        world: Option<&World>,
        entity: Option<EntityId>,
        label: &str,
        prop_id: Option<PropertyId>,
        prop_name: &str,
        value: Value,
    ) {
        if let Some(id) = entity {
            self.set_by_id(id, prop_id, prop_name, value);
        } else if let Some(id) = world.and_then(|w| w.get_id(label)) {
            self.set_by_id(id, prop_id, prop_name, value);
        } else {
            self.set_extra_target(label, prop_name, value);
        }
    }

    #[inline]
    fn as_frame_overrides_ref(&self) -> FrameOverridesRef<'_> {
        FrameOverridesRef::from(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_retains_pooled_slots_smallvec_spill_and_string_keys() {
        let mut overrides = FrameOverrides::new();
        overrides.ensure_entities(600);
        // Pre-sizing 600 entities must NOT pre-allocate 600 EntityOverrides slots.
        assert_eq!(overrides.slots.len(), 0);
        let id = EntityId(3);

        // Exceed inline SmallVec(4) capacity to force a heap spill, plus extra string key.
        let props = ["at", "size", "rotation", "scale", "opacity", "color"];
        for (i, prop) in props.iter().enumerate() {
            let pid = resolve_property_id(prop).unwrap();
            overrides.set_by_id(id, Some(pid), prop, Value::Num(i as f64));
        }
        overrides.set_by_id(id, None, "view.azimuth_deg", Value::Num(45.0));
        overrides.set_extra_target("camera", "at", Value::Vec2([1.0, 2.0]));
        assert_eq!(overrides.slots.len(), 1);
        assert_eq!(overrides.dirty_entities, vec![(id, 0)]);

        let slots_ptr = overrides.slots.as_ptr();
        let slots_cap = overrides.slots.capacity();
        let entries_ptr = overrides.slots[0].entries.as_ptr();
        let entries_cap = overrides.slots[0].entries.capacity();
        let extra_key_ptr = overrides.slots[0].extra[0].0.as_ptr();
        let extra_target_label_ptr = overrides.extra_targets[0].label.as_ptr();
        let extra_target_prop_ptr = overrides.extra_targets[0].entries[0].0.as_ptr();

        overrides.clear();
        assert!(overrides.is_empty());
        assert!(!overrides.has_entity(id));
        assert!(overrides.dirty_entities.is_empty());
        assert_eq!(overrides.slots.as_ptr(), slots_ptr);
        assert_eq!(overrides.slots.capacity(), slots_cap);

        // Rewrite on frame 2: every buffer, slot assignment, and String key is reused in place.
        for (i, prop) in props.iter().enumerate() {
            let pid = resolve_property_id(prop).unwrap();
            overrides.set_by_id(id, Some(pid), prop, Value::Num((i + 10) as f64));
        }
        overrides.set_by_id(id, None, "view.azimuth_deg", Value::Num(90.0));
        overrides.set_extra_target("camera", "at", Value::Vec2([3.0, 4.0]));

        assert_eq!(overrides.slots.len(), 1);
        assert_eq!(overrides.slots[0].entries.as_ptr(), entries_ptr);
        assert_eq!(overrides.slots[0].entries.capacity(), entries_cap);
        assert_eq!(overrides.slots[0].extra[0].0.as_ptr(), extra_key_ptr);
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
