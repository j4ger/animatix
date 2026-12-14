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
    }

    fn clear_miss(&mut self) {
        self.admitted_ids.clear();
        self.child_extents.clear();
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
        let is_row = metadata.layout_type == LayoutType::Row;
        let is_col = metadata.layout_type == LayoutType::Col;
        let is_stack = metadata.layout_type == LayoutType::Stack;
        let is_grid = metadata.layout_type == LayoutType::Grid;

        if !is_row && !is_col && !is_stack && !is_grid {
            return Vec::new();
        }

        if is_stack {
            compute_stack_layout_results(
                children,
                &metadata.align,
                parent_content_size,
                metadata.padding,
            )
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
            output.positions
        } else {
            compute_taffy_linear_layout_with_specs(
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
            )
            .positions
        }
    }

    fn sample_dynamic_inputs(
        geometry: &crate::timeline::animation_track::GeometryTracks,
        metadata: &ContainerMetadata,
        layout_children: &[ContainerLayoutChild],
        time_ms: u64,
        world: &crate::timeline::World,
        scratch: &mut LayoutScratch,
    ) -> ([f32; 2], bool) {
        scratch.clear_probe();
        let parent_content_size = sampled_container_size(geometry, time_ms);
        let mut inputs_are_static = geometry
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
            if let Some(half_size) = child_geo.layout_size_get(time_ms) {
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
        layout_children: &[ContainerLayoutChild],
        parent_content_size: [f32; 2],
        time_ms: u64,
        world: &crate::timeline::World,
        scratch: &mut LayoutScratch,
    ) -> std::sync::Arc<LayoutPositions> {
        scratch.clear_miss();
        for child in layout_children {
            let Some(half_size) = world.geometry(child.id).layout_size_get(time_ms) else {
                continue;
            };
            scratch.admitted_ids.push(child.id);
            scratch.child_extents.push(ChildExtent {
                half_size,
                placement_mode: child.placement_mode,
            });
            let child_geo = world.geometry(child.id);
            scratch
                .size_specs
                .push(child_geo.size_spec.map(|spec| spec.measured_dimensions()));
            let min_w = child_geo.min_width.get(time_ms, 0.0);
            let min_h = child_geo.min_height.get(time_ms, 0.0);
            let max_h = child_geo.max_height.get(time_ms, f32::INFINITY);
            let max_w = child_geo.max_item_width.get(time_ms, f32::INFINITY);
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
        let cross_size = definite_linear_cross_size(
            metadata.layout_type,
            geometry.size_spec,
            parent_content_size,
        );
        let positions = Self::compute_layout_with_specs(
            metadata,
            &scratch.child_extents,
            &scratch.baselines,
            &scratch.size_specs,
            &scratch.constraints,
            parent_content_size,
            cross_size,
        );

        let mut result = LayoutPositions::new();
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
        {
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
                geometry,
                metadata,
                layout_children,
                time_ms,
                world,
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

            let positions = Self::compute_layout_miss(
                geometry,
                metadata,
                layout_children,
                parent_content_size,
                time_ms,
                world,
                scratch,
            );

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
config { canvas_size: (640, 360), dynamic_layout: true }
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
