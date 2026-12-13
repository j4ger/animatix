//! Typed component stores for the timeline ECS world.
//!
//! Two layouts, chosen by whether every entity owns the component:
//!
//! - [`RequiredStore<C>`] is a dense `Vec<C>`. `World::spawn` fills it with
//!   `C::default()`, so an existing entity is guaranteed to have a value.
//! - [`ComponentStore<C>`] is a sparse set (`sparse` index + dense values/ids).
//!   Only some entities carry the component (a `Filter` chain, a `Graph`
//!   coordinate frame, …).
//!
//! Both are aligned with `EntityStore` slots: `sparse[EntityId::index()]` is
//! that entity's dense position (`EMPTY` when absent). Entities are append-only
//! (see `docs/ecs.md` §3), so an index never moves and the stores never need a
//! free list or generation.

use super::super::entity::EntityId;

/// Compact inline spin-lock for short, mostly-uncontended ECS render caches.
/// Avoids glibc `pthread_mutex_t`'s 40-byte footprint and PLT call overhead
/// while keeping `World: Send + Sync` with zero external dependencies.
#[derive(Debug)]
pub(crate) struct SpinMutex<T> {
    locked: std::sync::atomic::AtomicBool,
    value: std::cell::UnsafeCell<T>,
}

// SAFETY: `SpinMutex<T>` serializes all mutable access to `value` via an
// acquire/release atomic lock, so sharing `&SpinMutex<T>` across threads is
// sound whenever `T: Send`.
unsafe impl<T: Send> Send for SpinMutex<T> {}
unsafe impl<T: Send> Sync for SpinMutex<T> {}

impl<T: Default> Default for SpinMutex<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T> SpinMutex<T> {
    #[inline]
    pub(crate) const fn new(value: T) -> Self {
        Self {
            locked: std::sync::atomic::AtomicBool::new(false),
            value: std::cell::UnsafeCell::new(value),
        }
    }

    #[inline(always)]
    pub(crate) fn lock(&self) -> SpinMutexGuard<'_, T> {
        while self
            .locked
            .swap(true, std::sync::atomic::Ordering::Acquire)
        {
            while self.locked.load(std::sync::atomic::Ordering::Relaxed) {
                std::hint::spin_loop();
            }
        }
        SpinMutexGuard { lock: self }
    }

    #[inline(always)]
    pub(crate) fn get_mut(&mut self) -> &mut T {
        self.value.get_mut()
    }
}

/// RAII guard for [`SpinMutex`].
pub(crate) struct SpinMutexGuard<'a, T> {
    lock: &'a SpinMutex<T>,
}

impl<T> std::ops::Deref for SpinMutexGuard<'_, T> {
    type Target = T;
    #[inline(always)]
    fn deref(&self) -> &T {
        // SAFETY: The guard holds exclusive access to `value`.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> std::ops::DerefMut for SpinMutexGuard<'_, T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: The guard holds exclusive access to `value`.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for SpinMutexGuard<'_, T> {
    #[inline(always)]
    fn drop(&mut self) {
        self.lock
            .locked
            .store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Lock-free 8-byte `(epoch: u64, flag: bool)` memo packed into a single
/// `AtomicU64` (`0` = empty; bit 63 = flag; bits 0..63 = `(epoch & MASK) + 1`).
#[derive(Default, Debug)]
pub struct AtomicEpochFlag(std::sync::atomic::AtomicU64);

impl Clone for AtomicEpochFlag {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl AtomicEpochFlag {
    const EPOCH_MASK: u64 = (1u64 << 63) - 1;
    const FLAG_BIT: u64 = 1u64 << 63;

    /// Read the cached `(epoch, flag)` pair with a single relaxed atomic load.
    #[inline(always)]
    pub fn get(&self) -> Option<(u64, bool)> {
        let raw = self.0.load(std::sync::atomic::Ordering::Relaxed);
        if raw == 0 {
            return None;
        }
        let flag = (raw & Self::FLAG_BIT) != 0;
        let epoch = (raw & Self::EPOCH_MASK) - 1;
        Some((epoch, flag))
    }

    /// Store or clear the cached `(epoch, flag)` pair.
    #[inline(always)]
    pub fn set(&self, value: Option<(u64, bool)>) {
        let encoded = match value {
            None => 0,
            Some((epoch, flag)) => {
                let low = (epoch & (Self::EPOCH_MASK - 1)) + 1;
                if flag { low | Self::FLAG_BIT } else { low }
            },
        };
        self.0
            .store(encoded, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Thread-safe lazy memo cell used by ECS components so `World` is `Send + Sync`.
/// Cloning always yields an empty memo rather than duplicating transient caches.
#[derive(Debug)]
pub struct SyncMemo<T>(SpinMutex<Option<T>>);

impl<T> Default for SyncMemo<T> {
    fn default() -> Self {
        Self(SpinMutex::new(None))
    }
}

impl<T> Clone for SyncMemo<T> {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl<T> SyncMemo<T> {
    /// Acquire exclusive access to the inner memo slot.
    #[inline(always)]
    pub(crate) fn lock(&self) -> SpinMutexGuard<'_, Option<T>> {
        self.0.lock()
    }

    /// Read a `Copy` memo payload.
    #[inline(always)]
    pub fn get(&self) -> Option<T>
    where
        T: Copy,
    {
        *self.0.lock()
    }

    /// Replace the memo payload.
    #[inline(always)]
    pub fn set(&self, value: Option<T>) {
        *self.0.lock() = value;
    }

    /// Take and clear the memo payload.
    #[inline(always)]
    pub fn take(&self) -> Option<T> {
        self.0.lock().take()
    }

    /// Exclusive mutable access without locking.
    #[inline(always)]
    pub fn get_mut(&mut self) -> &mut Option<T> {
        self.0.get_mut()
    }

    /// Return `true` when the memo is empty.
    #[inline(always)]
    pub fn is_none(&self) -> bool {
        self.0.lock().is_none()
    }
}

/// Atomic mutation epoch for shape memos on [`super::World`].
#[derive(Default, Debug)]
pub(crate) struct ShapeEpoch(std::sync::atomic::AtomicU64);

impl ShapeEpoch {
    #[inline(always)]
    pub(crate) fn get(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[inline(always)]
    pub(crate) fn bump(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Clone for ShapeEpoch {
    fn clone(&self) -> Self {
        Self(std::sync::atomic::AtomicU64::new(self.get()))
    }
}

/// Lazy per-entity slot for [`crate::primitives::ShapeCommandMemo`]: `None`
/// until the first shape command build, so non-shapes never allocate a boxed
/// memo and `World::clone` resets the slot to `None` instead of cloning cached
/// `RenderCommand`s.
#[derive(Default, Debug)]
pub(crate) struct ShapeCommandMemoSlot(
    pub(crate) SpinMutex<Option<Box<crate::primitives::ShapeCommandMemo>>>,
);

impl ShapeCommandMemoSlot {
    #[inline(always)]
    pub(crate) fn lock(
        &self,
    ) -> SpinMutexGuard<'_, Option<Box<crate::primitives::ShapeCommandMemo>>> {
        self.0.lock()
    }
}

impl Clone for ShapeCommandMemoSlot {
    fn clone(&self) -> Self {
        Self::default()
    }
}

thread_local! {
    static PENDING_SHAPE_BOUNDS: std::cell::Cell<Option<(usize, EntityId, Option<kurbo::Rect>)>> =
        const { std::cell::Cell::new(None) };
}

/// Zero-size, thread-local memo bounds handoff for the shape currently being
/// evaluated on the current thread. Keyed by `PendingShapeBounds` address so
/// distinct `World` instances never collide and concurrent threads evaluating
/// a shared `&World` stay completely isolated with zero locking.
#[derive(Default, Debug)]
pub(crate) struct PendingShapeBounds;

impl PendingShapeBounds {
    #[inline(always)]
    fn key(&self) -> usize {
        self as *const Self as usize
    }

    #[inline(always)]
    pub(crate) fn get(&self) -> Option<(EntityId, Option<kurbo::Rect>)> {
        let key = self.key();
        PENDING_SHAPE_BOUNDS.with(|slot| match slot.get() {
            Some((k, id, bounds)) if k == key => Some((id, bounds)),
            _ => None,
        })
    }

    #[inline(always)]
    pub(crate) fn set(&self, value: Option<(EntityId, Option<kurbo::Rect>)>) {
        let key = self.key();
        PENDING_SHAPE_BOUNDS.with(|slot| match value {
            Some((id, bounds)) => slot.set(Some((key, id, bounds))),
            None => {
                if slot.get().is_some_and(|(k, _, _)| k == key) {
                    slot.set(None);
                }
            },
        });
    }

    #[inline(always)]
    pub(crate) fn take(&self) -> Option<(EntityId, Option<kurbo::Rect>)> {
        let key = self.key();
        PENDING_SHAPE_BOUNDS.with(|slot| match slot.get() {
            Some((k, id, bounds)) if k == key => {
                slot.set(None);
                Some((id, bounds))
            },
            _ => None,
        })
    }
}

impl Clone for PendingShapeBounds {
    fn clone(&self) -> Self {
        Self
    }
}

/// A component every entity owns, stored densely.
#[derive(Clone, Debug)]
pub struct RequiredStore<C> {
    values: Vec<C>,
}

impl<C: Default + Clone> Default for RequiredStore<C> {
    fn default() -> Self {
        Self { values: Vec::new() }
    }
}

impl<C: Default + Clone> RequiredStore<C> {
    /// Create an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of entity slots in the store.
    #[inline(always)]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// True when no entity slot has been allocated yet.
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Borrow an entity's component.
    ///
    /// Panics when `id` is outside the store: that means the entity was
    /// created without going through `World::spawn`/`ensure_len`, which is a
    /// build bug rather than a caller error. Use [`Self::try_get`] where the
    /// entity may legitimately be absent (tests constructing a store by hand).
    #[inline(always)]
    pub fn get(&self, id: EntityId) -> &C {
        match self.try_get(id) {
            Some(value) => value,
            None => missing_required_component(id, self.values.len()),
        }
    }

    /// Borrow an entity's component if the slot exists.
    #[inline(always)]
    pub fn try_get(&self, id: EntityId) -> Option<&C> {
        self.values.get(id.index())
    }

    /// Mutably borrow an entity's component.
    #[inline(always)]
    pub fn get_mut(&mut self, id: EntityId) -> &mut C {
        let len = self.values.len();
        match self.try_get_mut(id) {
            Some(value) => value,
            None => missing_required_component(id, len),
        }
    }

    /// Mutably borrow an entity's component if the slot exists.
    #[inline(always)]
    pub fn try_get_mut(&mut self, id: EntityId) -> Option<&mut C> {
        self.values.get_mut(id.index())
    }

    /// Iterate over `(EntityId, &C)` in slot order.
    pub fn iter(&self) -> impl Iterator<Item = (EntityId, &C)> + '_ {
        self.values
            .iter()
            .enumerate()
            .map(|(index, value)| (EntityId(index as u32), value))
    }

    /// Iterate over `(EntityId, &mut C)` in slot order.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (EntityId, &mut C)> + '_ {
        self.values
            .iter_mut()
            .enumerate()
            .map(|(index, value)| (EntityId(index as u32), value))
    }

    /// Grow the store to `len` slots, filling new slots with `C::default()`.
    pub fn ensure_len(&mut self, len: usize) {
        if self.values.len() < len {
            self.values.resize_with(len, C::default);
        }
    }

    /// Reset one entity's component to its default.
    pub fn reset_at(&mut self, id: EntityId) {
        self.ensure_len(id.index() + 1);
        self.values[id.index()] = C::default();
    }

    /// Drop every slot.
    pub fn clear(&mut self) {
        self.values.clear();
    }
}

/// The single out-of-line panicking body for [`RequiredStore`] access.
///
/// Keeping formatting here prevents every `get`/`get_mut` monomorphization
/// (one per required component type) from embedding its own `fmt::Arguments`
/// and panic call site.
#[cold]
#[inline(never)]
fn missing_required_component(id: EntityId, len: usize) -> ! {
    panic!(
        "required component missing for {id}: store has {len} slots (entity was not spawned through World)"
    )
}

/// Grow the sparse index to `len` slots. Non-generic so the resize growth is
/// emitted once rather than per component type.
fn ensure_sparse_len(sparse: &mut Vec<u32>, len: usize) {
    if sparse.len() < len {
        sparse.resize(len, EMPTY);
    }
}

/// A component only some entities own, stored as a sparse set.
///
/// `sparse` maps an `EntityId` index to a position in `dense`/`ids`
/// (`EMPTY` when absent). `dense` holds the values and `ids` the owning
/// entity. Both store entries in dense order: insertion order until `remove`
/// swaps the last entry into the hole, so `iter()`/`iter_mut()` walk them
/// directly. The sparse index stays aligned with `EntityStore` slots (grown by
/// `ensure_len`, never shrunk except by `clear`), so `len()` is the slot count
/// and `present()` is the number of components actually carried.
#[derive(Clone, Debug)]
pub struct ComponentStore<C> {
    sparse: Vec<u32>,
    dense: Vec<C>,
    ids: Vec<EntityId>,
}

/// Sentinel marking an absent slot in `sparse` (matches `EntityId::INVALID.0`).
const EMPTY: u32 = u32::MAX;

impl<C> Default for ComponentStore<C> {
    fn default() -> Self {
        Self {
            sparse: Vec::new(),
            dense: Vec::new(),
            ids: Vec::new(),
        }
    }
}

impl<C> ComponentStore<C> {
    /// Create an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of entity slots in the store (present components included).
    #[inline(always)]
    pub fn len(&self) -> usize {
        self.sparse.len()
    }

    /// True when no entity slot has been allocated yet.
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.sparse.is_empty()
    }

    /// Number of entities that actually carry the component.
    #[inline(always)]
    pub fn present(&self) -> usize {
        self.dense.len()
    }

    /// Borrow an entity's component.
    #[inline(always)]
    pub fn get(&self, id: EntityId) -> Option<&C> {
        let pos = *self.sparse.get(id.index())?;
        if pos == EMPTY {
            return None;
        }
        let pos = pos as usize;
        debug_assert_eq!(self.ids[pos], id);
        Some(&self.dense[pos])
    }

    /// Mutably borrow an entity's component.
    #[inline(always)]
    pub fn get_mut(&mut self, id: EntityId) -> Option<&mut C> {
        let pos = *self.sparse.get(id.index())?;
        if pos == EMPTY {
            return None;
        }
        let pos = pos as usize;
        debug_assert_eq!(self.ids[pos], id);
        Some(&mut self.dense[pos])
    }

    /// Mutably borrow an entity's component, inserting `default()` if absent.
    pub fn get_or_insert_with<F: FnOnce() -> C>(&mut self, id: EntityId, default: F) -> &mut C {
        let index = id.index();
        ensure_sparse_len(&mut self.sparse, index + 1);
        let pos = self.sparse[index];
        if pos == EMPTY {
            let pos = self.dense.len() as u32;
            self.dense.push(default());
            self.ids.push(id);
            self.sparse[index] = pos;
            return &mut self.dense[pos as usize];
        }
        &mut self.dense[pos as usize]
    }

    /// Insert (or replace) an entity's component, returning the previous value.
    pub fn insert(&mut self, id: EntityId, value: C) -> Option<C> {
        let index = id.index();
        ensure_sparse_len(&mut self.sparse, index + 1);
        let pos = self.sparse[index];
        if pos == EMPTY {
            let pos = self.dense.len() as u32;
            self.dense.push(value);
            self.ids.push(id);
            self.sparse[index] = pos;
            None
        } else {
            Some(std::mem::replace(&mut self.dense[pos as usize], value))
        }
    }

    /// Remove an entity's component, returning it.
    pub fn remove(&mut self, id: EntityId) -> Option<C> {
        let index = id.index();
        let pos = *self.sparse.get(index)?;
        if pos == EMPTY {
            return None;
        }
        let pos = pos as usize;
        let removed = self.dense.swap_remove(pos);
        let removed_id = self.ids.swap_remove(pos);
        debug_assert_eq!(removed_id, id);
        if pos < self.ids.len() {
            // The id that swapped into the vacated slot now lives at `pos`.
            self.sparse[self.ids[pos].index()] = pos as u32;
        }
        self.sparse[index] = EMPTY;
        Some(removed)
    }

    /// Whether the entity carries the component.
    #[inline(always)]
    pub fn contains(&self, id: EntityId) -> bool {
        self.sparse.get(id.index()).is_some_and(|&pos| pos != EMPTY)
    }

    /// Iterate over `(EntityId, &C)` for present components, in dense order:
    /// insertion order until a removal swaps the last entry into the hole (see
    /// [`Self::remove`]). Use [`Self::iter_by_id`] when ascending id order is
    /// required.
    pub fn iter(&self) -> impl Iterator<Item = (EntityId, &C)> + '_ {
        self.ids.iter().copied().zip(self.dense.iter())
    }

    /// Iterate over `(EntityId, &mut C)` for present components, in dense order
    /// (see [`Self::iter`]).
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (EntityId, &mut C)> + '_ {
        self.ids.iter().copied().zip(self.dense.iter_mut())
    }

    /// Iterate over `(EntityId, &C)` sorted ascending by entity id.
    ///
    /// Returns a `SmallVec` so the common few-entry stores (transcripts,
    /// containers, shadows) do not allocate per call; larger stores fall back to
    /// the heap. Prefer [`Self::iter`] on engine frame paths; this is for
    /// order-observed callers (carry, diagnostics, GUI lanes).
    pub fn iter_by_id(&self) -> smallvec::SmallVec<[(EntityId, &C); 8]> {
        // Sort indices, not `(EntityId, &C)` pairs: driftsort is then
        // monomorphized once over `(EntityId, u32)` instead of once per
        // component type `C`.
        let mut indices: smallvec::SmallVec<[(EntityId, u32); 8]> = self
            .ids
            .iter()
            .copied()
            .enumerate()
            .map(|(position, id)| (id, position as u32))
            .collect();
        indices.sort_by_key(|&(id, _)| id);
        indices
            .into_iter()
            .map(|(id, position)| (id, &self.dense[position as usize]))
            .collect()
    }

    /// Grow the store to `len` empty slots without constructing any `C`.
    pub fn ensure_len(&mut self, len: usize) {
        ensure_sparse_len(&mut self.sparse, len);
    }

    /// Clear one entity's component without growing an unused sparse table.
    pub fn reset_at(&mut self, id: EntityId) {
        let _ = self.remove(id);
    }

    /// Drop every slot.
    pub fn clear(&mut self) {
        self.sparse.clear();
        self.dense.clear();
        self.ids.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    struct Health(u32);

    #[test]
    fn required_store_fills_on_grow_and_keeps_slots_aligned() {
        let mut store = RequiredStore::<Health>::new();
        store.ensure_len(3);
        assert_eq!(store.len(), 3);
        assert_eq!(store.get(EntityId(1)), &Health(0));

        store.get_mut(EntityId(1)).0 = 7;
        assert_eq!(store.try_get(EntityId(1)), Some(&Health(7)));
        assert!(store.try_get(EntityId(3)).is_none());

        store.reset_at(EntityId(1));
        assert_eq!(store.get(EntityId(1)), &Health(0));
    }

    #[test]
    fn component_store_insert_remove_and_iterate() {
        let mut store = ComponentStore::<String>::new();
        assert!(store.is_empty());
        assert_eq!(store.insert(EntityId(2), "two".to_string()), None);
        assert_eq!(store.len(), 3);
        assert_eq!(store.present(), 1);
        assert_eq!(store.get(EntityId(2)).map(String::as_str), Some("two"));
        assert!(!store.contains(EntityId(0)));

        let values: Vec<_> = store.iter().map(|(id, value)| (id.0, value.clone())).collect();
        assert_eq!(values, vec![(2, "two".to_string())]);

        assert_eq!(store.insert(EntityId(2), "again".to_string()), Some("two".to_string()));
        assert_eq!(store.remove(EntityId(2)), Some("again".to_string()));
        assert_eq!(store.present(), 0);
    }

    #[test]
    fn component_store_reset_keeps_alignment() {
        let mut store = ComponentStore::<u8>::new();
        store.insert(EntityId(4), 9);
        store.reset_at(EntityId(4));
        assert_eq!(store.len(), 5);
        assert!(!store.contains(EntityId(4)));
        assert_eq!(store.present(), 0);
    }

    #[test]
    fn component_store_out_of_order_inserts_iterate_by_insertion_and_id() {
        let mut store = ComponentStore::<u32>::new();
        store.insert(EntityId(5), 50);
        store.insert(EntityId(2), 20);
        assert_eq!(store.present(), 2);
        assert_eq!(store.len(), 6);

        let insertion: Vec<_> = store.iter().map(|(id, value)| (id.0, *value)).collect();
        assert_eq!(insertion, vec![(5, 50), (2, 20)]);

        let by_id: Vec<_> =
            store.iter_by_id().into_iter().map(|(id, value)| (id.0, *value)).collect();
        assert_eq!(by_id, vec![(2, 20), (5, 50)]);
    }

    #[test]
    fn component_store_remove_middle_entry_keeps_id_order() {
        let mut store = ComponentStore::<u32>::new();
        store.insert(EntityId(5), 50);
        store.insert(EntityId(2), 20);
        store.insert(EntityId(7), 70);

        // Remove the middle dense entry (id 2); id 7 swaps into its slot.
        assert_eq!(store.remove(EntityId(2)), Some(20));
        assert!(!store.contains(EntityId(2)));
        assert_eq!(store.present(), 2);
        // The id that moved (7) still resolves through its sparse entry.
        assert_eq!(store.get(EntityId(7)), Some(&70));
        assert_eq!(store.get(EntityId(5)), Some(&50));

        let by_id: Vec<_> =
            store.iter_by_id().into_iter().map(|(id, value)| (id.0, *value)).collect();
        assert_eq!(by_id, vec![(5, 50), (7, 70)]);
    }

    #[test]
    fn component_store_ensure_len_allocates_slots_without_values() {
        let mut store = ComponentStore::<String>::new();
        store.ensure_len(4);
        assert_eq!(store.len(), 4);
        assert_eq!(store.present(), 0);
        assert!(store.get(EntityId(3)).is_none());
    }

    #[test]
    fn component_store_constructs_defaults_only_when_present() {
        static DEFAULTS: AtomicUsize = AtomicUsize::new(0);

        #[derive(Clone, Debug, PartialEq)]
        struct Counted(u32);

        impl Default for Counted {
            fn default() -> Self {
                DEFAULTS.fetch_add(1, Ordering::SeqCst);
                Counted(0)
            }
        }

        DEFAULTS.store(0, Ordering::SeqCst);
        let mut store = ComponentStore::<Counted>::new();
        store.ensure_len(8);
        assert_eq!(store.len(), 8);
        assert_eq!(DEFAULTS.load(Ordering::SeqCst), 0);

        let first = store.get_or_insert_with(EntityId(3), Counted::default);
        assert_eq!(DEFAULTS.load(Ordering::SeqCst), 1);
        first.0 = 42;

        let second = store.get_or_insert_with(EntityId(3), Counted::default);
        assert_eq!(second.0, 42);
        assert_eq!(DEFAULTS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn required_store_clone_is_independent() {
        let mut store = RequiredStore::<Health>::new();
        store.ensure_len(1);
        store.get_mut(EntityId(0)).0 = 3;
        let mut copy = store.clone();
        copy.get_mut(EntityId(0)).0 = 9;
        assert_eq!(store.get(EntityId(0)), &Health(3));
    }
}
