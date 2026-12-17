//! Content-hash LRU cache for 3D CSG boolean results.
//!
//! Keyed by `(BooleanOp, Vec<(u64 /* geom_hash */, [u64; 12] /* quantized transform bits */)>)`
//! and returning `Arc<Vec<(usize, Arc<SpatialMesh>)>>` so repeated lookups under camera orbit
//! or rigid-body transforms hit `Arc::ptr_eq` on the GPU `MeshCache` with zero recompute
//! and zero GPU re-upload.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::scene::SpatialMesh;

use super::BooleanOp;
use super::csg::{CsgOperand, boolean_3d};
use super::math::hash_spatial_mesh;

/// Deterministic content-hash key for a 3D CSG boolean evaluation.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BooleanCacheKey {
    /// Boolean operation (`Union`, `Subtract`, `Intersect`).
    pub op: BooleanOp,
    /// Per-operand `(geom_hash, quantized_transform_bits, operand_id)`.
    pub operands: Vec<(u64, [u64; 12], usize)>,
}

impl BooleanCacheKey {
    /// Build a cache key from a boolean operation and its transformed operands.
    pub fn from_operands(op: BooleanOp, operands: &[CsgOperand]) -> Self {
        let entries = operands
            .iter()
            .map(|o| {
                (
                    hash_spatial_mesh(&o.mesh),
                    o.transform.quantized_bits(),
                    o.operand_id,
                )
            })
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
    entries: HashMap<BooleanCacheKey, CachedCsgBatches>,
    order: VecDeque<BooleanCacheKey>,
    hits: u64,
    misses: u64,
}

impl CacheInner {
    fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            entries: HashMap::with_capacity(cap),
            order: VecDeque::with_capacity(cap),
            hits: 0,
            misses: 0,
        }
    }

    fn touch(&mut self, key: &BooleanCacheKey) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
    }

    fn get(&mut self, key: &BooleanCacheKey) -> Option<CachedCsgBatches> {
        if let Some(val) = self.entries.get(key).cloned() {
            self.hits += 1;
            self.touch(key);
            Some(val)
        } else {
            None
        }
    }

    fn insert(&mut self, key: BooleanCacheKey, value: CachedCsgBatches) {
        self.misses += 1;
        if self.entries.contains_key(&key) {
            self.entries.insert(key.clone(), value);
            self.touch(&key);
            return;
        }
        while self.entries.len() >= self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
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

    /// Look up an existing result by key, or compute via `boolean_3d` and cache it.
    pub fn get_or_eval(&self, op: BooleanOp, operands: &[CsgOperand]) -> CachedCsgBatches {
        let key = BooleanCacheKey::from_operands(op, operands);
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(hit) = guard.get(&key) {
                return hit;
            }
        }
        // Compute outside the lock so concurrent evaluations do not block each other.
        let out = boolean_3d(operands, op);
        let batches: CachedCsgBatches = Arc::new(out.batches);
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
        self.inner
            .lock()
            .map(|g| (g.hits, g.misses))
            .unwrap_or((0, 0))
    }

    /// Clear all cached entries.
    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.entries.clear();
            guard.order.clear();
        }
    }
}
