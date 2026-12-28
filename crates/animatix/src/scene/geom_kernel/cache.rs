//! Content-hash LRU cache for 3D CSG boolean results.
//!
//! Keyed by `(BooleanOp, SmallVec<[(u64, [u64; 12], usize); 4]>)` with O(1)
//! `Arc::as_ptr` + `Weak` mesh-hash memoization and O(1) monotonic stamp LRU,
//! returning `Arc<Vec<(usize, Arc<SpatialMesh>)>>` so repeated lookups under camera
//! orbit or rigid-body transforms hit `Arc::ptr_eq` on the GPU `MeshCache` with zero
//! recompute and zero GPU re-upload.

use smallvec::SmallVec;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use crate::scene::SpatialMesh;

use super::BooleanOp;
use super::csg::{CsgOperand, DEFAULT_CREASE_ANGLE_DEG, boolean_3d_batches};
use super::math::hash_spatial_mesh;

const MESH_HASH_CACHE_CAPACITY: usize = 256;

/// Per-operand `(geom_hash, quantized_transform_bits, operand_id)`.
pub type OperandKey = (u64, [u64; 12], usize);

/// Deterministic content-hash key for a 3D CSG boolean evaluation.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BooleanCacheKey {
    /// Boolean operation (`Union`, `Subtract`, `Intersect`).
    pub op: BooleanOp,
    /// Per-operand `(geom_hash, quantized_transform_bits, operand_id)`.
    pub operands: SmallVec<[OperandKey; 4]>,
}

impl BooleanCacheKey {
    /// Build a cache key from a boolean operation and its transformed operands.
    pub fn from_operands(op: BooleanOp, operands: &[CsgOperand]) -> Self {
        let entries = operands
            .iter()
            .map(|o| (hash_spatial_mesh(&o.mesh), o.transform.quantized_bits(), o.operand_id))
            .collect();
        Self {
            op,
            operands: entries,
        }
    }
}

/// Cached per-operand mesh batches returned by [`BooleanMeshCache`].
pub type CachedCsgBatches = Arc<Vec<(usize, Arc<SpatialMesh>)>>;

struct CacheInner {
    capacity: usize,
    entries: HashMap<BooleanCacheKey, (CachedCsgBatches, u64)>,
    mesh_hashes: HashMap<usize, (Weak<SpatialMesh>, u64, u64)>,
    clock: u64,
    hits: u64,
    misses: u64,
}

impl CacheInner {
    fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            entries: HashMap::with_capacity(cap),
            mesh_hashes: HashMap::with_capacity(64),
            clock: 0,
            hits: 0,
            misses: 0,
        }
    }

    #[inline]
    fn next_stamp(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn lookup_mesh_hash(&mut self, mesh: &Arc<SpatialMesh>) -> Option<u64> {
        let ptr = Arc::as_ptr(mesh) as usize;
        if let Some(entry) = self.mesh_hashes.get_mut(&ptr)
            && entry.0.upgrade().is_some_and(|live| Arc::ptr_eq(&live, mesh))
        {
            self.clock = self.clock.wrapping_add(1);
            entry.2 = self.clock;
            return Some(entry.1);
        }
        None
    }

    fn store_mesh_hash(&mut self, mesh: &Arc<SpatialMesh>, hash: u64) {
        let ptr = Arc::as_ptr(mesh) as usize;
        if !self.mesh_hashes.contains_key(&ptr)
            && self.mesh_hashes.len() >= MESH_HASH_CACHE_CAPACITY
        {
            // Evict expired Weak entries first; if still full, evict oldest stamp.
            self.mesh_hashes.retain(|_, (weak, _, _)| weak.strong_count() > 0);
            if self.mesh_hashes.len() >= MESH_HASH_CACHE_CAPACITY
                && let Some((&evict_ptr, _)) =
                    self.mesh_hashes.iter().min_by_key(|(_, (_, _, stamp))| *stamp)
            {
                self.mesh_hashes.remove(&evict_ptr);
            }
        }
        let stamp = self.next_stamp();
        self.mesh_hashes.insert(ptr, (Arc::downgrade(mesh), hash, stamp));
    }

    fn get(&mut self, key: &BooleanCacheKey) -> Option<CachedCsgBatches> {
        let (val, stamp) = self.entries.get_mut(key)?;
        let cloned = Arc::clone(val);
        self.hits += 1;
        self.clock = self.clock.wrapping_add(1);
        *stamp = self.clock;
        Some(cloned)
    }

    fn insert(&mut self, key: BooleanCacheKey, value: CachedCsgBatches) {
        self.misses += 1;
        let stamp = self.next_stamp();
        if let Some(existing) = self.entries.get_mut(&key) {
            *existing = (value, stamp);
            return;
        }
        while self.entries.len() >= self.capacity {
            let oldest = self.entries.iter().min_by_key(|(_, (_, s))| *s).map(|(k, _)| k.clone());
            if let Some(oldest_key) = oldest {
                self.entries.remove(&oldest_key);
            } else {
                break;
            }
        }
        self.entries.insert(key, (value, stamp));
    }
}

/// Thread-safe LRU cache for 3D CSG boolean results.
#[derive(Clone)]
pub struct BooleanMeshCache {
    inner: Arc<Mutex<CacheInner>>,
}

impl Default for BooleanMeshCache {
    fn default() -> Self {
        Self::new(128)
    }
}

impl BooleanMeshCache {
    /// Create a new cache holding up to `capacity` distinct CSG results.
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(CacheInner::new(capacity))),
        }
    }

    /// Build a `BooleanCacheKey` using O(1) `Arc::as_ptr` + `Weak` hash memoization,
    /// computing FNV-1a hashes outside the lock only for previously unseen meshes.
    fn key_and_lookup(
        &self,
        op: BooleanOp,
        operands: &[CsgOperand],
    ) -> (BooleanCacheKey, Option<CachedCsgBatches>) {
        let mut hashes: SmallVec<[Option<u64>; 4]> = SmallVec::with_capacity(operands.len());
        let mut all_cached = true;
        if let Ok(mut guard) = self.inner.lock() {
            for o in operands {
                let h = guard.lookup_mesh_hash(&o.mesh);
                if h.is_none() {
                    all_cached = false;
                }
                hashes.push(h);
            }
            if all_cached
                && let Some(cached_operands) = operands
                    .iter()
                    .zip(hashes.iter())
                    .map(|(o, h)| Some(((*h)?, o.transform.quantized_bits(), o.operand_id)))
                    .collect::<Option<_>>()
            {
                let key = BooleanCacheKey {
                    op,
                    operands: cached_operands,
                };
                let hit = guard.get(&key);
                return (key, hit);
            }
        } else {
            return (BooleanCacheKey::from_operands(op, operands), None);
        }

        // Hash only uncached operand meshes outside the lock.
        let mut resolved: SmallVec<[u64; 4]> = SmallVec::with_capacity(operands.len());
        for (i, o) in operands.iter().enumerate() {
            let h = hashes[i].unwrap_or_else(|| hash_spatial_mesh(&o.mesh));
            resolved.push(h);
        }

        let key = BooleanCacheKey {
            op,
            operands: operands
                .iter()
                .zip(resolved.iter())
                .map(|(o, &h)| (h, o.transform.quantized_bits(), o.operand_id))
                .collect(),
        };

        let hit = if let Ok(mut guard) = self.inner.lock() {
            for (i, o) in operands.iter().enumerate() {
                if hashes[i].is_none() {
                    guard.store_mesh_hash(&o.mesh, resolved[i]);
                }
            }
            guard.get(&key)
        } else {
            None
        };
        (key, hit)
    }

    /// Look up an existing result by key, or compute per-operand CSG batches and cache them
    /// (skipping any unused combined-mesh rebuild).
    pub fn get_or_eval(&self, op: BooleanOp, operands: &[CsgOperand]) -> CachedCsgBatches {
        let (key, hit) = self.key_and_lookup(op, operands);
        if let Some(hit) = hit {
            return hit;
        }
        // Compute outside the lock so concurrent evaluations do not block each other.
        let batches: CachedCsgBatches =
            Arc::new(boolean_3d_batches(operands, op, DEFAULT_CREASE_ANGLE_DEG));
        if let Ok(mut guard) = self.inner.lock() {
            guard.insert(key, Arc::clone(&batches));
        }
        batches
    }

    /// Number of entries currently stored in the cache.
    pub fn len(&self) -> usize {
        self.inner.lock().map(|g| g.entries.len()).unwrap_or(0)
    }

    /// Return true if the cache has no entries.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Return `(hits, misses)` counters for diagnostics and tests.
    pub fn stats(&self) -> (u64, u64) {
        self.inner.lock().map(|g| (g.hits, g.misses)).unwrap_or((0, 0))
    }

    /// Clear all cached entries.
    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.entries.clear();
            guard.mesh_hashes.clear();
            guard.clock = 0;
        }
    }
}
