//! Layout engine cache and per-container position computation.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};

use smallvec::SmallVec;

use super::positions::LayoutPositions;
use super::{
    ChildExtent, DEFAULT_GRID_COLS, compute_stack_layout_results, definite_linear_cross_size,
    sampled_container_size,
};
use crate::timeline::property_track::TrackAccessor;
use crate::timeline::taffy_layout::{
    ChildSizeSpec, SizeConstraints, TaffyLayoutResult, compute_taffy_grid_layout,
    compute_taffy_grid_layout_with_specs, compute_taffy_linear_layout_with_specs,
};
use crate::timeline::{
    ContainerLayoutChild, ContainerMetadata, LayoutEngine, LayoutType, PlacementMode,
};

const MAX_LAYOUT_CACHE_ENTRIES: usize = 64;
const FX_SEED: u64 = 0x517c_c1b7_2722_0a95;

#[derive(Default)]
struct LayoutFxHasher {
    hash: u64,
}

impl LayoutFxHasher {
    #[inline]
    fn add_to_hash(&mut self, i: u64) {
        self.hash = (self.hash.rotate_left(5) ^ i).wrapping_mul(FX_SEED);
    }
}

impl Hasher for LayoutFxHasher {
    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= 8 {
            self.add_to_hash(u64::from_ne_bytes(bytes[..8].try_into().expect("8-byte slice")));
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            self.add_to_hash(
                u32::from_ne_bytes(bytes[..4].try_into().expect("4-byte slice")) as u64
            );
            bytes = &bytes[4..];
        }
        for &b in bytes {
            self.add_to_hash(b as u64);
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add_to_hash(i as u64);
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add_to_hash(i as u64);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add_to_hash(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add_to_hash(i as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }
}

type LayoutFxBuildHasher = BuildHasherDefault<LayoutFxHasher>;

/// Cached layout computation result for a single container.
///
/// Positions are shared through an `Arc` so a cache hit hands back a refcount
/// bump instead of cloning the whole per-child `EntityId`-keyed map.
#[derive(Clone, Debug)]
pub(crate) struct LayoutCacheEntry {
    /// Precomputed FxHash of `key` for $O(1)$ eviction cleanup.
    key_hash: u64,
    /// Dynamic key compared by exact slice equality.
    key: LayoutDynKey,
    /// Cached output positions.
    positions: std::sync::Arc<LayoutPositions>,
    /// Monotonic access stamp for bounded LRU eviction.
    last_used: u64,
}

/// Per-frame dynamic layout inputs for one container, compared by exact value.
///
/// These inputs vary between frames: the container size and child layout sizes,
/// baselines, and optional dynamic constraints. Everything else (container
/// identity, metadata strings, child membership/order) is fixed at build time
/// and implied by the per-container cache bucket this key lives in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LayoutDynKey {
    /// Container dimensions used for alignment and relative child sizes.
    container_size: [u32; 2],
    /// Child size/placement fingerprints, in admitted order.
    fingerprints: Vec<([u32; 2], u8)>,
    /// Baseline alignment values (bit representation), in admitted order.
    baselines: Vec<u32>,
    /// Per-child constraint bit snapshots when any child defines constraints.
    constraints: Vec<[u32; 4]>,
}

impl LayoutDynKey {
    #[inline]
    fn matches(
        &self,
        container_size: [u32; 2],
        fingerprints: &[([u32; 2], u8)],
        baselines: &[u32],
        constraints: &[[u32; 4]],
    ) -> bool {
        self.container_size == container_size
            && self.fingerprints == fingerprints
            && self.baselines == baselines
            && self.constraints == constraints
    }

    fn from_slices(
        container_size: [u32; 2],
        fingerprints: &[([u32; 2], u8)],
        baselines: &[u32],
        constraints: &[[u32; 4]],
    ) -> Self {
        Self {
            container_size,
            fingerprints: fingerprints.to_vec(),
            baselines: baselines.to_vec(),
            constraints: constraints.to_vec(),
        }
    }

    fn overwrite_from(
        &mut self,
        container_size: [u32; 2],
        fingerprints: &[([u32; 2], u8)],
        baselines: &[u32],
        constraints: &[[u32; 4]],
    ) {
        self.container_size = container_size;
        self.fingerprints.clear();
        self.fingerprints.extend_from_slice(fingerprints);
        self.baselines.clear();
        self.baselines.extend_from_slice(baselines);
        self.constraints.clear();
        self.constraints.extend_from_slice(constraints);
    }
}

fn hash_dyn_inputs(
    container_size: [u32; 2],
    fingerprints: &[([u32; 2], u8)],
    baselines: &[u32],
    constraints: &[[u32; 4]],
) -> u64 {
    let mut hasher = LayoutFxHasher::default();
    container_size.hash(&mut hasher);
    fingerprints.len().hash(&mut hasher);
    for &(size, mode) in fingerprints {
        size.hash(&mut hasher);
        mode.hash(&mut hasher);
    }
    baselines.len().hash(&mut hasher);
    for &b in baselines {
        b.hash(&mut hasher);
    }
    constraints.len().hash(&mut hasher);
    for &c in constraints {
        c.hash(&mut hasher);
    }
    hasher.finish()
}

/// Per-container cache bucket: bounded $O(1)$ dynamic cache plus the static
/// fast-path result when all layout inputs are time-invariant.
#[derive(Clone, Debug)]
pub(crate) struct LayoutContainerCache {
    /// Bounded cache entries (at most `MAX_LAYOUT_CACHE_ENTRIES`).
    entries: Vec<LayoutCacheEntry>,
    /// FxHash index mapping key hash to slot indices in `entries`.
    index: HashMap<u64, SmallVec<[u8; 2]>, LayoutFxBuildHasher>,
    /// Monotonic tick for LRU eviction inside `entries`.
    access_tick: u64,
    /// If the size and baseline tracks are static, serve the same positions
    /// every frame and skip per-child track sampling.
    static_result: Option<std::sync::Arc<LayoutPositions>>,
    /// Whether the fast path above has been validated for this bucket.
    inputs_are_static: bool,
}

impl LayoutContainerCache {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::with_hasher(LayoutFxBuildHasher::default()),
            access_tick: 0,
            static_result: None,
            inputs_are_static: false,
        }
    }

    fn find_slot(
        &self,
        hash: u64,
        container_size: [u32; 2],
        fingerprints: &[([u32; 2], u8)],
        baselines: &[u32],
        constraints: &[[u32; 4]],
    ) -> Option<usize> {
        let slots = self.index.get(&hash)?;
        slots.iter().copied().map(usize::from).find(|&slot| {
            self.entries[slot]
                .key
                .matches(container_size, fingerprints, baselines, constraints)
        })
    }

    fn get_and_touch(
        &mut self,
        hash: u64,
        container_size: [u32; 2],
        fingerprints: &[([u32; 2], u8)],
        baselines: &[u32],
        constraints: &[[u32; 4]],
    ) -> Option<std::sync::Arc<LayoutPositions>> {
        let slot = self.find_slot(hash, container_size, fingerprints, baselines, constraints)?;
        self.access_tick += 1;
        self.entries[slot].last_used = self.access_tick;
        Some(std::sync::Arc::clone(&self.entries[slot].positions))
    }

    fn insert_bounded(
        &mut self,
        hash: u64,
        container_size: [u32; 2],
        fingerprints: &[([u32; 2], u8)],
        baselines: &[u32],
        constraints: &[[u32; 4]],
        positions: std::sync::Arc<LayoutPositions>,
    ) {
        self.access_tick += 1;
        let tick = self.access_tick;
        if let Some(slot) =
            self.find_slot(hash, container_size, fingerprints, baselines, constraints)
        {
            self.entries[slot].positions = positions;
            self.entries[slot].last_used = tick;
            return;
        }

        if self.entries.len() < MAX_LAYOUT_CACHE_ENTRIES {
            let slot = self.entries.len() as u8;
            self.entries.push(LayoutCacheEntry {
                key_hash: hash,
                key: LayoutDynKey::from_slices(
                    container_size,
                    fingerprints,
                    baselines,
                    constraints,
                ),
                positions,
                last_used: tick,
            });
            self.index.entry(hash).or_default().push(slot);
            return;
        }

        let evict_slot = self
            .entries
            .iter()
            .enumerate()
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(idx, _)| idx)
            .unwrap_or(0);
        let old_hash = self.entries[evict_slot].key_hash;
        if let Some(slots) = self.index.get_mut(&old_hash) {
            slots.retain(|s| usize::from(*s) != evict_slot);
            if slots.is_empty() {
                self.index.remove(&old_hash);
            }
        }
        let entry = &mut self.entries[evict_slot];
        entry.key_hash = hash;
        entry.key.overwrite_from(container_size, fingerprints, baselines, constraints);
        entry.positions = positions;
        entry.last_used = tick;
        self.index.entry(hash).or_default().push(evict_slot as u8);
    }
}

/// Reusable scratch buffers for probing and computing layout without per-frame heap churn.
#[derive(Default)]
struct LayoutScratch {
    fingerprints: Vec<([u32; 2], u8)>,
    baseline_bits: Vec<u32>,
    baselines: Vec<f32>,
    constraint_bits: Vec<[u32; 4]>,
    admitted_ids: Vec<crate::timeline::EntityId>,
    child_extents: Vec<ChildExtent>,
    size_specs: Vec<Option<ChildSizeSpec>>,
    constraints: Vec<SizeConstraints>,
}

impl LayoutScratch {
    fn clear_probe(&mut self) {
        self.fingerprints.clear();
        self.baseline_bits.clear();
        self.baselines.clear();
        self.constraint_bits.clear();
        self.admitted_ids.clear();
        self.child_extents.clear();
    }

    fn clear_miss(&mut self) {
        self.size_specs.clear();
        self.constraints.clear();
    }
}

thread_local! {
    static LAYOUT_SCRATCH: std::cell::RefCell<LayoutScratch> =
        std::cell::RefCell::new(LayoutScratch::default());
}

fn with_layout_scratch<R>(f: impl FnOnce(&mut LayoutScratch) -> R) -> R {
    LAYOUT_SCRATCH.with(|cell| {
        if let Ok(mut scratch) = cell.try_borrow_mut() {
            f(&mut scratch)
        } else {
            let mut fallback = LayoutScratch::default();
            f(&mut fallback)
        }
    })
}

fn f32_bits(v: f32) -> u32 {
    v.to_bits()
}
impl LayoutEngine {
    /// Create a new layout engine with an empty cache.
    pub fn new() -> Self {
        Self {
            cache: std::cell::RefCell::new(std::collections::HashMap::new()),
        }
    }

    /// Invalidate the layout cache (e.g. after a timeline rebuild).
    pub fn invalidate_cache(&self) {
        self.cache.borrow_mut().clear();
    }
    #[cfg(test)]
    pub(crate) fn compute_positions(
        metadata: &ContainerMetadata,
        children: &[ChildExtent],
    ) -> Vec<[f32; 2]> {
        Self::compute_positions_with_baselines(metadata, children, &[])
    }

    /// Like `compute_positions` but supports baseline alignment.
    /// `child_baselines` are per-child baseline offsets from text center (f32).
    /// Empty slice means no baseline info available.
    #[cfg(test)]
    pub(crate) fn compute_positions_with_baselines(
        metadata: &ContainerMetadata,
        children: &[ChildExtent],
        child_baselines: &[f32],
    ) -> Vec<[f32; 2]> {
        Self::compute_positions_with_specs(
            metadata,
            children,
            child_baselines,
            &[],
            &[],
            [0.0, 0.0],
        )
    }

    /// Like `compute_positions_with_baselines` but supports size specs and constraints.
    #[cfg(test)]
    pub(crate) fn compute_positions_with_specs(
        metadata: &ContainerMetadata,
        children: &[ChildExtent],
        child_baselines: &[f32],
        size_specs: &[Option<ChildSizeSpec>],
        constraints: &[SizeConstraints],
        parent_content_size: [f32; 2],
    ) -> Vec<[f32; 2]> {
        Self::compute_layout_with_specs(
            metadata,
            children,
            child_baselines,
            size_specs,
            constraints,
            parent_content_size,
            None,
        )
        .into_iter()
        .map(|r| r.position)
        .collect()
    }

    /// Computes both positions and resolved sizes with size specs and constraints.
    pub(crate) fn compute_layout_with_specs(
        metadata: &ContainerMetadata,
        children: &[ChildExtent],
        child_baselines: &[f32],
        size_specs: &[Option<ChildSizeSpec>],
        constraints: &[SizeConstraints],
        parent_content_size: [f32; 2],
        cross_size: Option<f32>,
    ) -> Vec<TaffyLayoutResult> {
        Self::compute_layout_output_with_specs(
            metadata,
            children,
            child_baselines,
            size_specs,
            constraints,
            parent_content_size,
            cross_size,
        )
        .0
    }

    fn compute_layout_output_with_specs(
        metadata: &ContainerMetadata,
        children: &[ChildExtent],
        child_baselines: &[f32],
        size_specs: &[Option<ChildSizeSpec>],
        constraints: &[SizeConstraints],
        parent_content_size: [f32; 2],
        cross_size: Option<f32>,
    ) -> (Vec<TaffyLayoutResult>, Option<[f32; 2]>) {
        let is_row = metadata.layout_type == LayoutType::Row;
        let is_col = metadata.layout_type == LayoutType::Col;
        let is_stack = metadata.layout_type == LayoutType::Stack;
        let is_grid = metadata.layout_type == LayoutType::Grid;

        if !is_row && !is_col && !is_stack && !is_grid {
            return (Vec::new(), None);
        }

        if is_stack {
            let positions = compute_stack_layout_results(
                children,
                &metadata.align,
                parent_content_size,
                metadata.padding,
            );
            let mut max_w = 0.0_f32;
            let mut max_h = 0.0_f32;
            for child in children {
                if child.placement_mode == PlacementMode::LayoutManaged {
                    max_w = max_w.max(child.half_size[0] * 2.0);
                    max_h = max_h.max(child.half_size[1] * 2.0);
                }
            }
            let stack_size = [
                max_w + metadata.padding[0] + metadata.padding[2],
                max_h + metadata.padding[1] + metadata.padding[3],
            ];
            (positions, Some(stack_size))
        } else if is_grid {
            let cols = metadata.cols.unwrap_or(DEFAULT_GRID_COLS).max(1);
            let output = if size_specs.is_empty() && constraints.is_empty() {
                compute_taffy_grid_layout(children, metadata.gap, metadata.padding, cols)
            } else {
                compute_taffy_grid_layout_with_specs(
                    children,
                    metadata.gap,
                    metadata.padding,
                    cols,
                    size_specs,
                    constraints,
                    parent_content_size,
                )
            };
            (output.positions, Some(output.container_size))
        } else {
            let output = compute_taffy_linear_layout_with_specs(
                children,
                metadata.layout_type,
                metadata.gap,
                metadata.padding,
                &metadata.align,
                child_baselines,
                &metadata.vertical_align,
                size_specs,
                constraints,
                parent_content_size,
                cross_size,
            );
            (output.positions, Some(output.container_size))
        }
    }

    /// Resolve one child's live layout half-size, incorporating `Counter`
    /// digit-count arithmetic (O(1)) and `always` frame overrides (`size`,
    /// `value`, `text`, `font_size`, etc.) before falling back to `layout_size`.
    pub(crate) fn resolve_child_half_size(
        child_id: crate::timeline::EntityId,
        time_ms: u64,
        world: &crate::timeline::World,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        font_context: Option<&crate::renderer::text::FontContext>,
        highlight_palette: Option<&crate::renderer::text::HighlightPalette>,
    ) -> (Option<[f32; 2]>, bool) {
        use crate::timeline::Value;
        use crate::timeline::property_engine::PropertyValue;
        use crate::timeline::property_registry::ActorField;

        let node_ov = overrides.get_by_id(world, child_id);
        if let Some(ov) = node_ov {
            let mut size_ov: Option<[f32; 2]> = match ov.get("size").or_else(|| ov.get("extent")) {
                Some(Value::Vec2([w, h])) if w.is_finite() && h.is_finite() => {
                    Some([(*w as f32).abs() * 0.5, (*h as f32).abs() * 0.5])
                },
                Some(Value::Num(s)) if s.is_finite() => {
                    let half = (*s as f32).abs() * 0.5;
                    Some([half, half])
                },
                _ => None,
            };
            if let Some(Value::Num(r)) = ov.get("radius")
                && r.is_finite()
            {
                let half = (*r as f32).abs();
                size_ov = Some([half, half]);
            }
            let has_rx = matches!(ov.get("radius_x"), Some(Value::Num(v)) if v.is_finite());
            let has_ry = matches!(ov.get("radius_y"), Some(Value::Num(v)) if v.is_finite());
            if has_rx || has_ry {
                let mut base = size_ov.unwrap_or_else(|| {
                    world.geometry(child_id).layout_size.get(time_ms, [0.0, 0.0])
                });
                if let Some(Value::Num(rx)) = ov.get("radius_x")
                    && rx.is_finite()
                {
                    base[0] = (*rx as f32).abs();
                }
                if let Some(Value::Num(ry)) = ov.get("radius_y")
                    && ry.is_finite()
                {
                    base[1] = (*ry as f32).abs();
                }
                size_ov = Some(base);
            }
            if let Some(half) = size_ov {
                return (Some(half), true);
            }
        }

        // Live Counter half-size in O(1) without regenerating glyph paths.
        if let Some(text) = world.text(child_id)
            && let Some(data) = text.counter_data.as_ref()
        {
            let has_override = node_ov.is_some();
            let value = match node_ov.and_then(|ov| ov.get("value")) {
                Some(Value::Num(n)) if n.is_finite() => *n as f32,
                _ => {
                    match world.read_property_value(child_id, ActorField::Tagged("value"), time_ms)
                    {
                        Some(PropertyValue::F32(n)) => n,
                        _ => data.initial_value,
                    }
                },
            };
            let decimals = match node_ov.and_then(|ov| ov.get("decimals")) {
                Some(Value::Num(n)) if n.is_finite() => (*n).clamp(0.0, 9.0) as u32,
                _ => match world.read_property_value(
                    child_id,
                    ActorField::Tagged("decimals"),
                    time_ms,
                ) {
                    Some(PropertyValue::U32(n)) => n,
                    _ => data.decimals,
                },
            };
            let use_comma = match node_ov.and_then(|ov| ov.get("comma")) {
                Some(Value::Bool(b)) => *b,
                _ => {
                    match world.read_property_value(child_id, ActorField::Tagged("comma"), time_ms)
                    {
                        Some(PropertyValue::Bool(b)) => b,
                        _ => data.use_comma,
                    }
                },
            };
            let roll = match node_ov.and_then(|ov| ov.get("roll")) {
                Some(Value::Bool(b)) => *b,
                _ => match world.read_property_value(child_id, ActorField::Tagged("roll"), time_ms)
                {
                    Some(PropertyValue::Bool(b)) => b,
                    _ => true,
                },
            };
            let prefix_width = node_ov.and_then(|ov| ov.get("prefix")).and_then(|v| match v {
                Value::Str(s) if s != &data.prefix_text => font_context
                    .and_then(|fc| {
                        crate::primitives::counter::compile_counter_affix(s, data, fc).ok()
                    })
                    .map(|(_, w)| w),
                _ => None,
            });
            let suffix_width = node_ov.and_then(|ov| ov.get("suffix")).and_then(|v| match v {
                Value::Str(s) if s != &data.suffix_text => font_context
                    .and_then(|fc| {
                        crate::primitives::counter::compile_counter_affix(s, data, fc).ok()
                    })
                    .map(|(_, w)| w),
                _ => None,
            });
            let mut half = crate::primitives::counter::counter_half_size(
                data,
                value,
                decimals,
                use_comma,
                roll,
                prefix_width,
                suffix_width,
            );
            let font_size = match node_ov.and_then(|ov| ov.get("font_size")) {
                Some(Value::Num(n)) if n.is_finite() && *n > 0.0 => *n as f32,
                _ => text.font_size.get(time_ms, data.font_size),
            };
            if data.font_size > 0.0 && (font_size - data.font_size).abs() > 1e-3 {
                let scale = font_size / data.font_size;
                half[0] *= scale;
                half[1] *= scale;
            }
            return (Some(half), true || has_override);
        }

        // Live Text/Math/Code size when an `always` override changes text content or typography.
        if let Some(ov) = node_ov
            && let Some(text) = world.text(child_id)
            && let Some(fc) = font_context
            && (ov.contains_key("text")
                || ov.contains_key("code")
                || ov.contains_key("font_size")
                || ov.contains_key("font_family")
                || ov.contains_key("font_weight")
                || ov.contains_key("font_style")
                || ov.contains_key("line_height")
                || ov.contains_key("letter_spacing")
                || ov.contains_key("word_spacing")
                || ov.contains_key("text_max_width")
                || ov.contains_key("text_align")
                || ov.contains_key("overflow")
                || ov.contains_key("language"))
        {
            let kind = match world.actor_type(child_id) {
                "Math" => crate::renderer::text::TextKind::Math,
                "Code" => crate::renderer::text::TextKind::Code,
                _ => crate::renderer::text::TextKind::Text,
            };
            let default_size = crate::renderer::text::default_font_size(kind);
            use std::borrow::Cow;
            let content: Cow<'_, str> = match ov.get("text").or_else(|| ov.get("code")) {
                Some(Value::Str(s)) => Cow::Borrowed(s.as_str()),
                _ => Cow::Owned(text.text_content.get(time_ms, String::new())),
            };
            let font_family_cow: Cow<'_, str> = match ov.get("font_family") {
                Some(Value::Str(s)) => Cow::Borrowed(s.as_str()),
                _ => Cow::Owned(text.font_family.get(time_ms, String::new())),
            };
            let font_family = if font_family_cow.is_empty() {
                crate::renderer::text::DEFAULT_FONT_FAMILY
            } else {
                font_family_cow.as_ref()
            };
            let font_size = match ov.get("font_size") {
                Some(Value::Num(n)) if n.is_finite() && *n > 0.0 => *n as f32,
                _ => text.font_size.get(time_ms, default_size),
            };
            let font_weight = match ov.get("font_weight") {
                Some(Value::Num(n)) if n.is_finite() => *n as f32,
                Some(Value::Str(s)) => crate::renderer::text::parse_font_weight(s),
                _ => text.font_weight.get(time_ms, 400.0),
            };
            let font_style: Cow<'_, str> = match ov.get("font_style") {
                Some(Value::Str(s)) => Cow::Borrowed(s.as_str()),
                _ => Cow::Owned(text.font_style.get(time_ms, "normal".to_string())),
            };
            let line_height = match ov.get("line_height") {
                Some(Value::Num(n)) if n.is_finite() => *n as f32,
                _ => text.line_height.get(time_ms, 1.2),
            };
            let letter_spacing = match ov.get("letter_spacing") {
                Some(Value::Num(n)) if n.is_finite() => *n as f32,
                _ => text.letter_spacing.get(time_ms, 0.0),
            };
            let word_spacing = match ov.get("word_spacing") {
                Some(Value::Num(n)) if n.is_finite() => *n as f32,
                _ => text.word_spacing.get(time_ms, 0.0),
            };
            let max_width = match ov.get("text_max_width") {
                Some(Value::Num(n)) if n.is_finite() => *n as f32,
                _ => text.text_max_width.get(time_ms, 0.0),
            };
            let text_align: Cow<'_, str> = match ov.get("text_align") {
                Some(Value::Str(s)) => Cow::Borrowed(s.as_str()),
                _ => Cow::Owned(text.text_align.get(time_ms, "left".to_string())),
            };
            let overflow: Cow<'_, str> = match ov.get("overflow") {
                Some(Value::Str(s)) => Cow::Borrowed(s.as_str()),
                _ => Cow::Owned(text.overflow.get(time_ms, "visible".to_string())),
            };
            let language: Cow<'_, str> = match ov.get("language") {
                Some(Value::Str(s)) => Cow::Borrowed(s.as_str()),
                _ => Cow::Owned(text.language.get(time_ms, String::new())),
            };
            let color =
                crate::primitives::styling::override_color(ov, "color").unwrap_or_else(|| {
                    world.style(child_id).color.get(time_ms, crate::timeline::DEFAULT_WHITE)
                });
            let request = crate::renderer::text::TextCompileRequest {
                code: text.code_options,
                kind,
                content: content.as_ref(),
                language: language.as_ref(),
                palette: highlight_palette,
                style: crate::renderer::text::TextStyle {
                    font_family,
                    font_size,
                    font_weight,
                    font_style: font_style.as_ref(),
                    line_height,
                    letter_spacing,
                    word_spacing,
                    color,
                },
                max_width,
                max_lines: None,
                text_align: text_align.as_ref(),
                overflow: overflow.as_ref(),
            };
            if let Ok(compiled) = crate::renderer::text::compile_text_cached(&request, fc) {
                return (Some(compiled.half_size), true);
            }
        }

        (world.geometry(child_id).layout_size_get(time_ms), false)
    }

    fn sample_dynamic_inputs(
        container_id: crate::timeline::EntityId,
        geometry: &crate::timeline::animation_track::GeometryTracks,
        metadata: &ContainerMetadata,
        layout_children: &[ContainerLayoutChild],
        time_ms: u64,
        world: &crate::timeline::World,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        font_context: Option<&crate::renderer::text::FontContext>,
        highlight_palette: Option<&crate::renderer::text::HighlightPalette>,
        scratch: &mut LayoutScratch,
    ) -> ([f32; 2], bool) {
        scratch.clear_probe();
        let (parent_content_size, container_size_overridden) =
            match overrides.get_by_id(world, container_id).and_then(|ov| ov.get("size")) {
                Some(crate::timeline::Value::Vec2([w, h])) if w.is_finite() && h.is_finite() => {
                    ([(*w as f32).abs(), (*h as f32).abs()], true)
                },
                Some(crate::timeline::Value::Num(s)) if s.is_finite() => {
                    let v = (*s as f32).abs();
                    ([v, v], true)
                },
                _ => (sampled_container_size(geometry, time_ms), false),
            };
        let mut inputs_are_static = !container_size_overridden
            && geometry
                .layout_size
                .as_ref()
                .or(geometry.size.as_ref())
                .is_none_or(|track| track.is_effectively_static());
        let default_constraints = [0, f32_bits(f32::INFINITY), 0, f32_bits(f32::INFINITY)];

        for child in layout_children {
            let child_id = child.id;
            let child_geo = world.geometry(child_id);
            inputs_are_static &=
                child_geo.layout_size.as_ref().is_none_or(|track| track.is_effectively_static());
            let has_constraints = child_geo.min_width.is_some()
                || child_geo.min_height.is_some()
                || child_geo.max_height.is_some()
                || child_geo.max_item_width.is_some();
            if has_constraints {
                inputs_are_static &= child_geo
                    .min_width
                    .as_deref()
                    .is_none_or(|t| t.is_effectively_static())
                    && child_geo.min_height.as_deref().is_none_or(|t| t.is_effectively_static())
                    && child_geo.max_height.as_deref().is_none_or(|t| t.is_effectively_static())
                    && child_geo
                        .max_item_width
                        .as_deref()
                        .is_none_or(|t| t.is_effectively_static());
            }
            let (half_size, is_dynamic_size) = Self::resolve_child_half_size(
                child_id,
                time_ms,
                world,
                overrides,
                font_context,
                highlight_palette,
            );
            if is_dynamic_size {
                inputs_are_static = false;
            }
            if let Some(half_size) = half_size {
                scratch.admitted_ids.push(child_id);
                scratch.child_extents.push(ChildExtent {
                    half_size,
                    placement_mode: child.placement_mode,
                });
                scratch.fingerprints.push((half_size.map(f32_bits), child.placement_mode as u8));
                if metadata.vertical_align == "baseline" {
                    let text = world.text_or_default(child_id);
                    inputs_are_static &=
                        text.baseline.as_ref().is_none_or(|track| track.is_effectively_static());
                    let baseline = text.baseline_get(time_ms);
                    scratch.baselines.push(baseline);
                    scratch.baseline_bits.push(f32_bits(baseline));
                }
                if has_constraints {
                    if scratch.constraint_bits.is_empty() && scratch.fingerprints.len() > 1 {
                        scratch
                            .constraint_bits
                            .resize(scratch.fingerprints.len() - 1, default_constraints);
                    }
                    let min_w = child_geo.min_width.get(time_ms, 0.0);
                    let min_h = child_geo.min_height.get(time_ms, 0.0);
                    let max_h = child_geo.max_height.get(time_ms, f32::INFINITY);
                    let max_w = child_geo.max_item_width.get(time_ms, f32::INFINITY);
                    scratch.constraint_bits.push([
                        f32_bits(min_w),
                        f32_bits(max_w),
                        f32_bits(min_h),
                        f32_bits(max_h),
                    ]);
                } else if !scratch.constraint_bits.is_empty() {
                    scratch.constraint_bits.push(default_constraints);
                }
            }
        }
        (parent_content_size, inputs_are_static)
    }

    fn compute_layout_miss(
        geometry: &crate::timeline::animation_track::GeometryTracks,
        metadata: &ContainerMetadata,
        parent_content_size: [f32; 2],
        world: &crate::timeline::World,
        scratch: &mut LayoutScratch,
    ) -> std::sync::Arc<LayoutPositions> {
        scratch.clear_miss();
        let has_any_constraints = !scratch.constraint_bits.is_empty();
        for (i, &child_id) in scratch.admitted_ids.iter().enumerate() {
            let child_geo = world.geometry(child_id);
            scratch
                .size_specs
                .push(child_geo.size_spec.map(|spec| spec.measured_dimensions()));
            if has_any_constraints {
                let [min_w_bits, max_w_bits, min_h_bits, max_h_bits] = scratch.constraint_bits[i];
                let min_w = f32::from_bits(min_w_bits);
                let max_w = f32::from_bits(max_w_bits);
                let min_h = f32::from_bits(min_h_bits);
                let max_h = f32::from_bits(max_h_bits);
                scratch.constraints.push(SizeConstraints {
                    min_width: if min_w > 0.0 { Some(min_w) } else { None },
                    max_width: if !max_w.is_infinite() && !max_w.is_nan() {
                        Some(max_w)
                    } else {
                        None
                    },
                    min_height: if min_h > 0.0 { Some(min_h) } else { None },
                    max_height: if !max_h.is_infinite() && !max_h.is_nan() {
                        Some(max_h)
                    } else {
                        None
                    },
                });
            }
        }
        let cross_size = definite_linear_cross_size(
            metadata.layout_type,
            geometry.size_spec,
            parent_content_size,
        );
        let (positions, computed_container_size) = Self::compute_layout_output_with_specs(
            metadata,
            &scratch.child_extents,
            &scratch.baselines,
            &scratch.size_specs,
            &scratch.constraints,
            parent_content_size,
            cross_size,
        );

        let mut result = LayoutPositions::new();
        if let Some([cw, ch]) = computed_container_size {
            let width_fixed = geometry.size_spec.is_some_and(|spec| {
                !matches!(spec.width, crate::timeline::taffy_layout::SizeSpec::Auto)
            });
            let height_fixed = geometry.size_spec.is_some_and(|spec| {
                !matches!(spec.height, crate::timeline::taffy_layout::SizeSpec::Auto)
            });
            let resolved_w = if width_fixed && parent_content_size[0] > 0.0 {
                parent_content_size[0]
            } else {
                cw
            };
            let resolved_h = if height_fixed && parent_content_size[1] > 0.0 {
                parent_content_size[1]
            } else {
                ch
            };
            if resolved_w.is_finite()
                && resolved_h.is_finite()
                && resolved_w > 0.0
                && resolved_h > 0.0
            {
                result.set_container_half_size([resolved_w * 0.5, resolved_h * 0.5]);
            }
        }
        for (i, extent) in scratch.child_extents.iter().enumerate() {
            if extent.placement_mode == PlacementMode::LayoutManaged {
                result.insert_id(scratch.admitted_ids[i], positions[i].position);
            }
        }
        std::sync::Arc::new(result)
    }

    /// Computes layout positions for all children of a container at a specific time.
    /// Returns positions keyed by child entity id.
    ///
    /// Uses a bounded per-container FxHash cache keyed on children's layout sizes.
    /// Probing the cache on a hit reuses pooled scratch buffers and allocates nothing.
    pub fn compute_layout_for_time(
        &self,
        container_id: crate::timeline::EntityId,
        metadata: &ContainerMetadata,
        layout_children: &[ContainerLayoutChild],
        time_ms: u64,
        world: &crate::timeline::World,
    ) -> std::sync::Arc<LayoutPositions> {
        self.compute_layout_for_time_with_overrides(
            container_id,
            metadata,
            layout_children,
            time_ms,
            world,
            crate::timeline::modifiers::FrameOverridesRef::Empty,
            None,
            None,
        )
    }

    /// Computes layout positions for all children of a container at a specific time,
    /// incorporating live `Counter` dimensions and `always` frame overrides.
    pub(crate) fn compute_layout_for_time_with_overrides(
        &self,
        container_id: crate::timeline::EntityId,
        metadata: &ContainerMetadata,
        layout_children: &[ContainerLayoutChild],
        time_ms: u64,
        world: &crate::timeline::World,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        font_context: Option<&crate::renderer::text::FontContext>,
        highlight_palette: Option<&crate::renderer::text::HighlightPalette>,
    ) -> std::sync::Arc<LayoutPositions> {
        if matches!(overrides, crate::timeline::modifiers::FrameOverridesRef::Empty) {
            // Static layout inputs can serve the first computed result
            // directly and skip per-child track sampling.
            let cache = self.cache.borrow();
            if let Some(bucket) = cache.get(&container_id)
                && bucket.inputs_are_static
                && let Some(positions) = &bucket.static_result
            {
                return std::sync::Arc::clone(positions);
            }
        }

        with_layout_scratch(|scratch| {
            let geometry = world.geometry(container_id);
            let (parent_content_size, inputs_are_static) = Self::sample_dynamic_inputs(
                container_id,
                geometry,
                metadata,
                layout_children,
                time_ms,
                world,
                overrides,
                font_context,
                highlight_palette,
                scratch,
            );
            let container_size = parent_content_size.map(f32_bits);
            let hash = hash_dyn_inputs(
                container_size,
                &scratch.fingerprints,
                &scratch.baseline_bits,
                &scratch.constraint_bits,
            );

            {
                let mut cache = self.cache.borrow_mut();
                if let Some(bucket) = cache.get_mut(&container_id)
                    && let Some(positions) = bucket.get_and_touch(
                        hash,
                        container_size,
                        &scratch.fingerprints,
                        &scratch.baseline_bits,
                        &scratch.constraint_bits,
                    )
                {
                    return positions;
                }
            }

            let positions =
                Self::compute_layout_miss(geometry, metadata, parent_content_size, world, scratch);

            let mut cache = self.cache.borrow_mut();
            let bucket = cache.entry(container_id).or_insert_with(LayoutContainerCache::new);
            bucket.insert_bounded(
                hash,
                container_size,
                &scratch.fingerprints,
                &scratch.baseline_bits,
                &scratch.constraint_bits,
                std::sync::Arc::clone(&positions),
            );
            if inputs_are_static {
                bucket.inputs_are_static = true;
                bucket.static_result = Some(std::sync::Arc::clone(&positions));
            }

            positions
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::easing::Easing;
    use crate::timeline::{Timeline, World};

    #[test]
    fn static_fast_path_hits_for_t0_declared_children() {
        let mut world = World::new();
        let container = world.spawn("row", "Row");
        let c1 = world.spawn("c1", "Text");
        let c2 = world.spawn("c2", "Text");

        world
            .geometry
            .get_mut(container)
            .ensure_layout_size([100.0, 25.0])
            .add_keyframe(0, [100.0, 25.0], Easing::Linear);
        world.geometry.get_mut(c1).ensure_layout_size([40.0, 15.0]).add_keyframe(
            0,
            [40.0, 15.0],
            Easing::Linear,
        );
        world.geometry.get_mut(c2).ensure_layout_size([30.0, 10.0]).add_keyframe(
            0,
            [30.0, 10.0],
            Easing::Linear,
        );
        world.ensure_text(c1);
        world.ensure_text(c2);
        world
            .text
            .get_mut(c1)
            .unwrap()
            .baseline
            .ensure(0.0)
            .add_keyframe(0, -6.0, Easing::Linear);
        world
            .text
            .get_mut(c2)
            .unwrap()
            .baseline
            .ensure(0.0)
            .add_keyframe(0, -3.0, Easing::Linear);

        let metadata = ContainerMetadata {
            layout_type: LayoutType::Row,
            gap: [10.0, 0.0],
            padding: [0.0; 4],
            align: "center".to_string(),
            vertical_align: "baseline".to_string(),
            cols: None,
            child_order: vec![c1, c2],
        };
        let layout_children = vec![
            ContainerLayoutChild {
                id: c1,
                placement_mode: PlacementMode::LayoutManaged,
            },
            ContainerLayoutChild {
                id: c2,
                placement_mode: PlacementMode::LayoutManaged,
            },
        ];

        let engine = LayoutEngine::new();
        let first =
            engine.compute_layout_for_time(container, &metadata, &layout_children, 0, &world);
        {
            let cache = engine.cache.borrow();
            let bucket = cache.get(&container).expect("container bucket populated");
            assert!(
                bucket.inputs_are_static,
                "#0s-declared children should trigger static fast path"
            );
            assert!(bucket.static_result.is_some());
            assert_eq!(bucket.entries.len(), 1);
        }

        let second =
            engine.compute_layout_for_time(container, &metadata, &layout_children, 1500, &world);
        assert!(std::sync::Arc::ptr_eq(&first, &second));
        assert_eq!(engine.cache.borrow().get(&container).unwrap().entries.len(), 1);
    }

    #[test]
    fn static_fast_path_hits_for_t0_amx_scene() {
        let (ast, errors) = animatix_syntax::parser::parse_source(
            r#"
config { canvas_size: (640, 360) }
#0s
row: Row, at: (320, 180), gap: 12 {
  left: Rect, size: (60, 40)
  right: Rect, size: (80, 40)
}
"#,
        );
        assert!(errors.is_empty(), "{errors:?}");
        let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let timeline = report.output;
        let row_id = timeline.get_entity_id("row").unwrap();
        let dims = crate::timeline::SceneDimensions {
            width: 640,
            height: 360,
        };
        timeline.evaluate_with_debug(0.0, dims, Default::default(), &mut None);
        timeline.evaluate_with_debug(1.0, dims, Default::default(), &mut None);

        // Per-container dynamic layout analysis skips completely static containers
        // during frame evaluation so they incur zero layout-engine overhead.
        assert!(!timeline.is_dynamic_layout_container(row_id));
        assert!(timeline.layout_engine.cache.borrow().get(&row_id).is_none());

        // Direct layout queries still populate and hit the static fast path.
        let _ = timeline.compute_animated_layout(row_id, 0);
        let _ = timeline.compute_animated_layout(row_id, 1000);
        let cache = timeline.layout_engine.cache.borrow();
        let bucket = cache.get(&row_id).expect("row layout cache exists");
        assert!(bucket.inputs_are_static);
        assert!(bucket.static_result.is_some());
        assert_eq!(bucket.entries.len(), 1);
    }

    #[test]
    fn dynamic_layout_cache_eviction_is_bounded_over_200_timestamps() {
        let mut world = World::new();
        let container = world.spawn("row", "Row");
        let child = world.spawn("child", "Rect");

        let size_track = world.geometry.get_mut(child).ensure_layout_size([10.0, 20.0]);
        size_track.add_keyframe(0, [10.0, 20.0], Easing::Linear);
        size_track.add_keyframe(2000, [210.0, 20.0], Easing::Linear);

        let metadata = ContainerMetadata {
            layout_type: LayoutType::Row,
            gap: [0.0; 2],
            padding: [0.0; 4],
            align: "center".to_string(),
            vertical_align: "center".to_string(),
            cols: None,
            child_order: vec![child],
        };
        let layout_children = vec![ContainerLayoutChild {
            id: child,
            placement_mode: PlacementMode::LayoutManaged,
        }];

        let engine = LayoutEngine::new();
        let mut recent = Vec::new();
        for step in 0..200u64 {
            let t = step * 10;
            let pos =
                engine.compute_layout_for_time(container, &metadata, &layout_children, t, &world);
            if step >= 200 - MAX_LAYOUT_CACHE_ENTRIES as u64 {
                recent.push((t, pos));
            }
        }

        {
            let cache = engine.cache.borrow();
            let bucket = cache.get(&container).expect("container bucket exists");
            assert!(!bucket.inputs_are_static);
            assert!(bucket.static_result.is_none());
            assert_eq!(bucket.entries.len(), MAX_LAYOUT_CACHE_ENTRIES);
            let indexed_slots: usize = bucket.index.values().map(|s| s.len()).sum();
            assert_eq!(indexed_slots, MAX_LAYOUT_CACHE_ENTRIES);
        }

        // Most recent 64 entries must be cache hits (Arc::ptr_eq).
        for (t, expected) in &recent {
            let hit =
                engine.compute_layout_for_time(container, &metadata, &layout_children, *t, &world);
            assert!(std::sync::Arc::ptr_eq(&hit, expected), "expected hit at t={t}");
        }

        // Probing an evicted timestamp recomputes accurately without growing past 64.
        let evicted =
            engine.compute_layout_for_time(container, &metadata, &layout_children, 0, &world);
        assert_eq!(evicted.get_by_id(child), Some(&[0.0, 0.0]));
        let cache = engine.cache.borrow();
        let bucket = cache.get(&container).unwrap();
        assert_eq!(bucket.entries.len(), MAX_LAYOUT_CACHE_ENTRIES);
        let indexed_slots: usize = bucket.index.values().map(|s| s.len()).sum();
        assert_eq!(indexed_slots, MAX_LAYOUT_CACHE_ENTRIES);
    }
}
