//! Compact Copy-on-Write keyframe storage.
//!
//! `Keyframes<T>` is a single 8-byte non-null thin pointer:
//! - Empty tracks point to a static immortal zero-length header (zero heap
//!   allocation, and `NonNull` preserves the null niche so
//!   `size_of::<Option<PropertyTrack<T>>>() == size_of::<PropertyTrack<T>>()`).
//! - Non-empty tracks store `[ThinHeader, KeyframeEntry<T>...]` in one flat
//!   reference-counted heap allocation (`cap = 1 -> 2 -> 4 -> ...`), so
//!   `Timeline::clone()` shares all keyframe buffers in O(1) with zero heap
//!   allocations and mutates in-place or Copy-on-Write on edits.

use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::marker::PhantomData;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering, fence};

use crate::easing::Easing;

/// A single keyframe containing its timestamp and payload `(value, easing)`.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyframeEntry<T> {
    /// Timestamp in milliseconds.
    pub time_ms: u64,
    /// Keyframe value and interpolation easing curve.
    pub payload: (T, Easing),
}

#[repr(C)]
struct ThinHeader {
    /// `0` marks the static immortal `EMPTY_HEADER`; heap allocations start at `1`.
    ref_count: AtomicUsize,
    len: u32,
    cap: u32,
}

static EMPTY_HEADER: ThinHeader = ThinHeader {
    ref_count: AtomicUsize::new(0),
    len: 0,
    cap: 0,
};

#[inline(always)]
fn empty_header_ptr() -> NonNull<ThinHeader> {
    NonNull::from(&EMPTY_HEADER)
}

#[inline(always)]
fn is_empty_header(ptr: NonNull<ThinHeader>) -> bool {
    std::ptr::eq(ptr.as_ptr(), &EMPTY_HEADER)
}

#[inline]
fn next_capacity(current: usize, required: usize) -> usize {
    debug_assert!(required >= 1);
    if required <= 1 {
        1
    } else if required <= 2 {
        2
    } else {
        current.saturating_mul(2).max(required).max(4)
    }
}

/// 8-byte Copy-on-Write sorted keyframe container.
pub struct Keyframes<T> {
    ptr: NonNull<ThinHeader>,
    _marker: PhantomData<KeyframeEntry<T>>,
}

// SAFETY: `Keyframes<T>` uses atomic acquire/release reference counting identical
// to `std::sync::Arc<[KeyframeEntry<T>]>`, mutating contents only when uniquely
// owned (`ref_count == 1`).
unsafe impl<T: Send + Sync> Send for Keyframes<T> {}
unsafe impl<T: Send + Sync> Sync for Keyframes<T> {}

impl<T> Default for Keyframes<T> {
    #[inline(always)]
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Drop for Keyframes<T> {
    #[inline]
    fn drop(&mut self) {
        if is_empty_header(self.ptr) {
            return;
        }
        // SAFETY: Non-empty `self.ptr` points to a valid heap `ThinHeader`.
        unsafe {
            let header = self.ptr.as_ptr();
            if (*header).ref_count.fetch_sub(1, Ordering::Release) != 1 {
                return;
            }
            fence(Ordering::Acquire);
            let len = (*header).len as usize;
            let cap = (*header).cap as usize;
            let entries = Self::entries_ptr(self.ptr);
            std::ptr::drop_in_place(std::ptr::slice_from_raw_parts_mut(entries, len));
            let (layout, _) = Self::layout_for(cap);
            dealloc(header.cast::<u8>(), layout);
        }
    }
}

impl<T: Clone> Clone for Keyframes<T> {
    #[inline]
    fn clone(&self) -> Self {
        if !is_empty_header(self.ptr) {
            // SAFETY: Heap header is live for `&self`; relaxed increment matches `Arc::clone`.
            unsafe {
                let prev = (*self.ptr.as_ptr()).ref_count.fetch_add(1, Ordering::Relaxed);
                assert!(prev < isize::MAX as usize, "keyframe refcount overflow");
            }
        }
        Self {
            ptr: self.ptr,
            _marker: PhantomData,
        }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Keyframes<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.as_slice()).finish()
    }
}

impl<T: PartialEq> PartialEq for Keyframes<T> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.ptr.as_ptr(), other.ptr.as_ptr()) || self.as_slice() == other.as_slice()
    }
}

impl<T: Eq> Eq for Keyframes<T> {}

impl<T> Keyframes<T> {
    const fn entries_offset() -> usize {
        const { assert!(std::mem::size_of::<KeyframeEntry<()>>() > 0) };
        let header_size = std::mem::size_of::<ThinHeader>();
        let align = std::mem::align_of::<KeyframeEntry<T>>();
        let rem = header_size % align;
        if rem == 0 {
            header_size
        } else {
            header_size + (align - rem)
        }
    }

    fn layout_for(cap: usize) -> (Layout, usize) {
        let header = Layout::new::<ThinHeader>();
        let array = Layout::array::<KeyframeEntry<T>>(cap).expect("keyframe capacity overflow");
        let (layout, offset) = header.extend(array).expect("keyframe layout overflow");
        debug_assert_eq!(offset, Self::entries_offset());
        (layout.pad_to_align(), offset)
    }

    #[inline(always)]
    unsafe fn entries_ptr(ptr: NonNull<ThinHeader>) -> *mut KeyframeEntry<T> {
        unsafe { ptr.as_ptr().cast::<u8>().add(Self::entries_offset()).cast::<KeyframeEntry<T>>() }
    }

    fn alloc_raw(cap: usize) -> NonNull<ThinHeader> {
        debug_assert!(cap >= 1 && cap <= u32::MAX as usize);
        let (layout, _) = Self::layout_for(cap);
        // SAFETY: `cap >= 1` and `size_of::<ThinHeader>() > 0`, so `layout.size() > 0`.
        let raw = unsafe { alloc(layout) };
        let Some(non_null) = NonNull::new(raw.cast::<ThinHeader>()) else {
            handle_alloc_error(layout);
        };
        unsafe {
            non_null.as_ptr().write(ThinHeader {
                ref_count: AtomicUsize::new(1),
                len: 0,
                cap: cap as u32,
            });
        }
        non_null
    }

    /// Creates an empty keyframe container.
    #[inline(always)]
    pub fn new() -> Self {
        Self {
            ptr: empty_header_ptr(),
            _marker: PhantomData,
        }
    }

    /// Number of keyframes in the track.
    #[inline(always)]
    pub fn len(&self) -> usize {
        if is_empty_header(self.ptr) {
            0
        } else {
            // SAFETY: Non-empty `self.ptr` points to a valid `ThinHeader`.
            unsafe { (*self.ptr.as_ptr()).len as usize }
        }
    }

    /// Whether there are no keyframes.
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        is_empty_header(self.ptr)
    }

    /// Clears all keyframes.
    #[inline]
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// View keyframes as a contiguous slice.
    #[inline(always)]
    pub fn as_slice(&self) -> &[KeyframeEntry<T>] {
        if is_empty_header(self.ptr) {
            &[]
        } else {
            // SAFETY: `len` initialized entries reside at `entries_ptr(self.ptr)`.
            unsafe {
                let len = (*self.ptr.as_ptr()).len as usize;
                std::slice::from_raw_parts(Self::entries_ptr(self.ptr), len)
            }
        }
    }

    /// Returns true if a keyframe exists at exactly `time_ms`.
    #[inline]
    pub fn contains_key(&self, time_ms: &u64) -> bool {
        match self.as_slice() {
            [] => false,
            [only] => only.time_ms == *time_ms,
            many => many.binary_search_by_key(time_ms, |k| k.time_ms).is_ok(),
        }
    }

    /// Lookup a keyframe value and easing at exactly `time_ms`.
    #[inline]
    pub fn get(&self, time_ms: &u64) -> Option<&(T, Easing)> {
        match self.as_slice() {
            [] => None,
            [only] => (only.time_ms == *time_ms).then_some(&only.payload),
            many => many
                .binary_search_by_key(time_ms, |k| k.time_ms)
                .ok()
                .map(|idx| &many[idx].payload),
        }
    }

    /// Returns the timestamp of the first keyframe, if any.
    #[inline]
    pub fn first_keyframe_time(&self) -> Option<u64> {
        self.as_slice().first().map(|k| k.time_ms)
    }

    /// Returns the timestamp of the last keyframe, if any.
    #[inline]
    pub fn last_keyframe_time(&self) -> Option<u64> {
        self.as_slice().last().map(|k| k.time_ms)
    }

    /// Double-ended iterator over timestamps and payloads.
    #[inline]
    pub fn iter(
        &self,
    ) -> impl DoubleEndedIterator<Item = (&u64, &(T, Easing))> + ExactSizeIterator {
        self.as_slice().iter().map(|k| (&k.time_ms, &k.payload))
    }

    /// Double-ended iterator over timestamps.
    #[inline]
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &u64> + ExactSizeIterator {
        self.as_slice().iter().map(|k| &k.time_ms)
    }

    /// Double-ended iterator over payloads `(value, easing)`.
    #[inline]
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &(T, Easing)> + ExactSizeIterator {
        self.as_slice().iter().map(|k| &k.payload)
    }

    /// Find the last keyframe with timestamp <= `time_ms`.
    pub fn prev_keyframe(&self, time_ms: u64) -> Option<(&u64, &(T, Easing))> {
        let slice = self.as_slice();
        let idx = slice.partition_point(|k| k.time_ms <= time_ms);
        if idx > 0 {
            let k = &slice[idx - 1];
            Some((&k.time_ms, &k.payload))
        } else {
            None
        }
    }

    /// Find the first keyframe with timestamp >= `time_ms`.
    pub fn next_keyframe(&self, time_ms: u64) -> Option<(&u64, &(T, Easing))> {
        let slice = self.as_slice();
        let idx = slice.partition_point(|k| k.time_ms < time_ms);
        slice.get(idx).map(|k| (&k.time_ms, &k.payload))
    }

    /// Find the last keyframe with timestamp strictly less than `< time_ms`.
    #[inline]
    pub fn prev_keyframe_before(&self, time_ms: u64) -> Option<(&u64, &(T, Easing))> {
        if time_ms == 0 {
            return None;
        }
        self.prev_keyframe(time_ms - 1)
    }

    /// Find the first keyframe with timestamp strictly greater than `> time_ms`.
    #[inline]
    pub fn next_keyframe_after(&self, time_ms: u64) -> Option<(&u64, &(T, Easing))> {
        self.next_keyframe(time_ms.saturating_add(1))
    }
}

impl<T> std::ops::Index<&u64> for Keyframes<T> {
    type Output = (T, Easing);

    #[inline]
    fn index(&self, key: &u64) -> &Self::Output {
        self.get(key).expect("no entry found for key")
    }
}

impl<T> std::ops::Index<u64> for Keyframes<T> {
    type Output = (T, Easing);

    #[inline]
    fn index(&self, key: u64) -> &Self::Output {
        self.get(&key).expect("no entry found for key")
    }
}

impl<T: Clone> Keyframes<T> {
    /// Ensure `self` uniquely owns a heap buffer with capacity `>= min_cap`
    /// (for non-empty buffers or before writing into a buffer).
    fn ensure_unique_capacity(&mut self, min_cap: usize) {
        if is_empty_header(self.ptr) {
            if min_cap > 0 {
                self.ptr = Self::alloc_raw(next_capacity(0, min_cap));
            }
            return;
        }
        // SAFETY: Non-empty `self.ptr` points to a valid `ThinHeader`.
        unsafe {
            let old_header = self.ptr.as_ptr();
            let len = (*old_header).len as usize;
            let cap = (*old_header).cap as usize;
            let shared = (*old_header).ref_count.load(Ordering::Acquire) != 1;
            if !shared && cap >= min_cap {
                return;
            }
            let target_cap = next_capacity(cap, min_cap.max(len).max(1));
            let new_ptr = Self::alloc_raw(target_cap);
            let old_entries = Self::entries_ptr(self.ptr);
            let new_entries = Self::entries_ptr(new_ptr);

            if !shared {
                std::ptr::copy_nonoverlapping(old_entries, new_entries, len);
                (*new_ptr.as_ptr()).len = len as u32;
                let (old_layout, _) = Self::layout_for(cap);
                dealloc(old_header.cast::<u8>(), old_layout);
                self.ptr = new_ptr;
            } else {
                // Guard ensures partial clones are dropped cleanly on unwind.
                let guard = Self {
                    ptr: new_ptr,
                    _marker: PhantomData,
                };
                for i in 0..len {
                    let cloned = (&*old_entries.add(i)).clone();
                    new_entries.add(i).write(cloned);
                    (*guard.ptr.as_ptr()).len = (i + 1) as u32;
                }
                *self = guard;
            }
        }
    }

    /// View keyframes as a mutable slice, detaching shared Copy-on-Write storage if needed.
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [KeyframeEntry<T>] {
        if is_empty_header(self.ptr) {
            return &mut [];
        }
        let len = self.len();
        self.ensure_unique_capacity(len);
        // SAFETY: `self` is uniquely owned with `len` initialized entries.
        unsafe { std::slice::from_raw_parts_mut(Self::entries_ptr(self.ptr), len) }
    }

    /// Lookup mutable keyframe value and easing at exactly `time_ms`.
    pub fn get_mut(&mut self, time_ms: &u64) -> Option<&mut (T, Easing)> {
        let idx = match self.as_slice() {
            [] => return None,
            [only] => (only.time_ms == *time_ms).then_some(0)?,
            many => many.binary_search_by_key(time_ms, |k| k.time_ms).ok()?,
        };
        Some(&mut self.as_mut_slice()[idx].payload)
    }

    /// Truncate all keyframes with timestamp >= `time_ms`.
    pub fn split_off(&mut self, time_ms: &u64) {
        let slice = self.as_slice();
        let keep = slice.partition_point(|k| k.time_ms < *time_ms);
        let len = slice.len();
        if keep == len {
            return;
        }
        if keep == 0 {
            self.clear();
            return;
        }
        // SAFETY: `0 < keep < len`, so `self.ptr` is non-empty.
        unsafe {
            let header = self.ptr.as_ptr();
            if (*header).ref_count.load(Ordering::Acquire) == 1 {
                (*header).len = keep as u32;
                let entries = Self::entries_ptr(self.ptr);
                std::ptr::drop_in_place(std::ptr::slice_from_raw_parts_mut(
                    entries.add(keep),
                    len - keep,
                ));
            } else {
                let new_ptr = Self::alloc_raw(keep);
                let old_entries = Self::entries_ptr(self.ptr);
                let new_entries = Self::entries_ptr(new_ptr);
                let guard = Self {
                    ptr: new_ptr,
                    _marker: PhantomData,
                };
                for i in 0..keep {
                    new_entries.add(i).write((&*old_entries.add(i)).clone());
                    (*guard.ptr.as_ptr()).len = (i + 1) as u32;
                }
                *self = guard;
            }
        }
    }

    /// Inserts a keyframe, maintaining timestamp ordering.
    ///
    /// If a keyframe with the same timestamp already exists, its value and easing are updated.
    pub fn insert(&mut self, time_ms: u64, payload: (T, Easing)) -> Option<(T, Easing)> {
        if is_empty_header(self.ptr) {
            let new_ptr = Self::alloc_raw(1);
            // SAFETY: Fresh allocation has capacity 1.
            unsafe {
                Self::entries_ptr(new_ptr).write(KeyframeEntry { time_ms, payload });
                (*new_ptr.as_ptr()).len = 1;
            }
            self.ptr = new_ptr;
            return None;
        }

        let search = {
            let slice = self.as_slice();
            let last = &slice[slice.len() - 1];
            if time_ms > last.time_ms {
                Err(slice.len())
            } else if time_ms == last.time_ms {
                Ok(slice.len() - 1)
            } else {
                slice.binary_search_by_key(&time_ms, |k| k.time_ms)
            }
        };

        match search {
            Ok(idx) => {
                let slice = self.as_mut_slice();
                Some(std::mem::replace(&mut slice[idx].payload, payload))
            },
            Err(idx) => {
                let len = self.len();
                self.ensure_unique_capacity(len + 1);
                // SAFETY: `self` is unique and has capacity `>= len + 1`.
                unsafe {
                    let entries = Self::entries_ptr(self.ptr);
                    if idx < len {
                        std::ptr::copy(entries.add(idx), entries.add(idx + 1), len - idx);
                    }
                    entries.add(idx).write(KeyframeEntry { time_ms, payload });
                    (*self.ptr.as_ptr()).len = (len + 1) as u32;
                }
                None
            },
        }
    }

    /// Fast-path interpolation segment search.
    #[inline]
    pub fn interpolation_segment(&self, time_ms: u64) -> Option<(u64, &T, &T, f32, &Easing)> {
        self.interpolation_segment_with_duration(time_ms)
            .map(|(time, v0, v1, prog, _dur, easing)| (time, v0, v1, prog, easing))
    }

    /// Returns the interpolation segment along with the segment duration.
    #[inline]
    pub fn interpolation_segment_with_duration(
        &self,
        time_ms: u64,
    ) -> Option<(u64, &T, &T, f32, f32, &Easing)> {
        let v = self.as_slice();
        if v.len() < 2 || time_ms <= v[0].time_ms {
            return None;
        }
        let idx = if v.len() == 2 {
            if time_ms <= v[1].time_ms {
                1
            } else {
                return None;
            }
        } else {
            let idx = v.partition_point(|k| k.time_ms < time_ms);
            if idx >= v.len() {
                return None;
            }
            idx
        };
        let prev = &v[idx - 1];
        let found = &v[idx];
        let duration = (found.time_ms - prev.time_ms) as f32;
        let elapsed = (time_ms - prev.time_ms) as f32;
        let progress = elapsed / duration;
        Some((
            found.time_ms,
            &prev.payload.0,
            &found.payload.0,
            progress,
            duration,
            &found.payload.1,
        ))
    }

    /// Sub-millisecond interpolation segment search in `f64` seconds without
    /// quantizing `time_s` to integer milliseconds.
    #[inline]
    pub fn interpolation_segment_seconds(
        &self,
        time_s: f64,
    ) -> Option<(f64, &T, &T, f32, &Easing)> {
        let v = self.as_slice();
        if v.len() < 2 || time_s.is_nan() || time_s <= (v[0].time_ms as f64 / 1000.0) {
            return None;
        }
        let idx = if v.len() == 2 {
            if time_s <= (v[1].time_ms as f64 / 1000.0) {
                1
            } else {
                return None;
            }
        } else {
            let idx = v.partition_point(|k| (k.time_ms as f64 / 1000.0) < time_s);
            if idx >= v.len() {
                return None;
            }
            idx
        };
        let prev = &v[idx - 1];
        let found = &v[idx];
        let prev_s = prev.time_ms as f64 / 1000.0;
        let found_s = found.time_ms as f64 / 1000.0;
        let progress = ((time_s - prev_s) / (found_s - prev_s)) as f32;
        Some((found_s, &prev.payload.0, &found.payload.0, progress, &found.payload.1))
    }
}

impl<'a, T> IntoIterator for &'a Keyframes<T> {
    type Item = (&'a u64, &'a (T, Easing));
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, KeyframeEntry<T>>,
        fn(&'a KeyframeEntry<T>) -> (&'a u64, &'a (T, Easing)),
    >;

    fn into_iter(self) -> Self::IntoIter {
        fn mapper<T>(k: &KeyframeEntry<T>) -> (&u64, &(T, Easing)) {
            (&k.time_ms, &k.payload)
        }
        self.as_slice().iter().map(mapper)
    }
}

#[cfg(feature = "serde")]
impl<T: serde::Serialize> serde::Serialize for Keyframes<T> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.len()))?;
        for (k, v) in self.iter() {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

#[cfg(feature = "serde")]
impl<'de, T: serde::Deserialize<'de> + Clone> serde::Deserialize<'de> for Keyframes<T> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let map = std::collections::BTreeMap::<u64, (T, Easing)>::deserialize(deserializer)?;
        let mut kfs = Keyframes::new();
        for (time, payload) in map {
            kfs.insert(time, payload);
        }
        Ok(kfs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframes_thin_pointer_and_option_niche_sizes() {
        assert_eq!(std::mem::size_of::<Keyframes<f32>>(), 8);
        assert_eq!(std::mem::size_of::<Option<Keyframes<f32>>>(), 8);
        assert_eq!(std::mem::size_of::<Keyframes<[f32; 4]>>(), 8);
        assert_eq!(std::mem::size_of::<Option<Keyframes<[f32; 4]>>>(), 8);
    }

    #[test]
    fn test_empty_keyframes() {
        let kfs: Keyframes<f32> = Keyframes::new();
        assert_eq!(kfs.len(), 0);
        assert!(kfs.is_empty());
        assert_eq!(kfs.get(&0), None);
        assert_eq!(kfs.interpolation_segment(100), None);
        assert_eq!(kfs.last_keyframe_time(), None);
    }

    #[test]
    fn test_one_keyframe() {
        let mut kfs = Keyframes::new();
        kfs.insert(100, (10.0, Easing::Linear));
        assert_eq!(kfs.len(), 1);
        assert!(!kfs.is_empty());
        assert_eq!(kfs.get(&100), Some(&(10.0, Easing::Linear)));
        assert_eq!(kfs.get(&50), None);
        assert_eq!(kfs.interpolation_segment(50), None);
        assert_eq!(kfs.interpolation_segment(150), None);
        assert_eq!(kfs.last_keyframe_time(), Some(100));

        // Update in-place
        kfs.insert(100, (20.0, Easing::EaseIn));
        assert_eq!(kfs.len(), 1);
        assert_eq!(kfs.get(&100), Some(&(20.0, Easing::EaseIn)));
    }

    #[test]
    fn test_two_keyframes_interpolation() {
        let mut kfs = Keyframes::new();
        kfs.insert(100, (10.0, Easing::Linear));
        kfs.insert(200, (30.0, Easing::EaseOut));
        assert_eq!(kfs.len(), 2);
        assert_eq!(kfs.last_keyframe_time(), Some(200));

        assert_eq!(kfs.interpolation_segment(50), None);
        assert_eq!(kfs.interpolation_segment(100), None);
        assert_eq!(kfs.interpolation_segment(250), None);

        let seg = kfs.interpolation_segment(150);
        assert!(seg.is_some());
        let (found_time, v0, v1, progress, easing) = seg.unwrap();
        assert_eq!(found_time, 200);
        assert_eq!(*v0, 10.0);
        assert_eq!(*v1, 30.0);
        assert!((progress - 0.5).abs() < 1e-5);
        assert_eq!(*easing, Easing::EaseOut);
    }

    #[test]
    fn test_many_keyframes_sorted() {
        let mut kfs = Keyframes::new();
        kfs.insert(300, (30.0, Easing::Linear));
        kfs.insert(100, (10.0, Easing::Linear));
        kfs.insert(200, (20.0, Easing::EaseIn));
        assert_eq!(kfs.len(), 3);

        let times: Vec<u64> = kfs.keys().copied().collect();
        assert_eq!(times, vec![100, 200, 300]);

        let seg = kfs.interpolation_segment(250).unwrap();
        assert_eq!(seg.0, 300);
        assert_eq!(*seg.1, 20.0);
        assert_eq!(*seg.2, 30.0);
        assert!((seg.3 - 0.5).abs() < 1e-5);
    }

    #[test]
    fn test_cow_clone_shares_storage_and_detaches_on_mutation() {
        let mut kfs = Keyframes::new();
        kfs.insert(0, (String::from("zero"), Easing::Linear));
        kfs.insert(500, (String::from("half"), Easing::EaseInOut));
        kfs.insert(1000, (String::from("one"), Easing::EaseOut));

        let mut cloned = kfs.clone();
        assert_eq!(kfs.as_slice().as_ptr(), cloned.as_slice().as_ptr());

        // Mutating the clone detaches without affecting the original.
        cloned.insert(500, (String::from("changed"), Easing::Linear));
        cloned.insert(1500, (String::from("extra"), Easing::Linear));
        cloned.split_off(&1200);

        assert_eq!(kfs.len(), 3);
        assert_eq!(kfs.get(&500).unwrap().0, "half");
        assert_eq!(cloned.len(), 3);
        assert_eq!(cloned.get(&500).unwrap().0, "changed");
    }

    #[test]
    fn test_split_off() {
        let mut kfs = Keyframes::new();
        kfs.insert(100, (10.0, Easing::Linear));
        kfs.insert(200, (20.0, Easing::Linear));
        kfs.insert(300, (30.0, Easing::Linear));

        let snapshot = kfs.clone();
        kfs.split_off(&250);
        assert_eq!(kfs.len(), 2);
        assert_eq!(kfs.keys().copied().collect::<Vec<_>>(), vec![100, 200]);
        assert_eq!(snapshot.len(), 3);

        kfs.split_off(&150);
        assert_eq!(kfs.len(), 1);
        assert_eq!(kfs.keys().copied().collect::<Vec<_>>(), vec![100]);

        kfs.split_off(&50);
        assert_eq!(kfs.len(), 0);
        assert!(kfs.is_empty());
    }

    #[test]
    fn test_interpolation_segment_seconds_sub_ms() {
        let mut kfs = Keyframes::new();
        kfs.insert(0, (10.0_f64, Easing::Linear));
        kfs.insert(1000, (70.0_f64, Easing::Linear));

        assert_eq!(kfs.interpolation_segment_seconds(-0.1), None);
        assert_eq!(kfs.interpolation_segment_seconds(0.0), None);
        assert_eq!(kfs.interpolation_segment_seconds(f64::NAN), None);
        assert_eq!(kfs.interpolation_segment_seconds(1.5), None);

        let t = 1.0 / 60.0;
        let (found_s, v0, v1, progress, easing) =
            kfs.interpolation_segment_seconds(t).expect("in-range segment");
        assert_eq!(found_s, 1.0);
        assert_eq!(*v0, 10.0);
        assert_eq!(*v1, 70.0);
        assert!((progress - (t as f32)).abs() < 1e-6);
        assert_eq!(*easing, Easing::Linear);
    }
}
