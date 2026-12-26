//! Primitive property track types and interpolation traits.
//!
//! This module contains the core building blocks for keyframed animation:
//! - [`crate::timeline::Interpolate`] trait for value blending
//! - [`PropertyTrack<T>`] keyframed animation track
//! - [`TrackAccessor`] extension trait for ergonomic access
//! - Re-exports of [`Easing`] and [`apply_easing`] from `crate::easing`

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

// Re-export easing types so track.rs and other modules can get them from here.
pub use super::inline_keyframes::{KeyframeEntry, Keyframes};
pub use crate::easing::{Easing, apply_easing};
use crate::renderer::types::{GradientShape, GradientSpec, GradientStop};
use crate::timeline::morph::MorphOptions;

/// Extension trait for lazy property track access.
pub trait TrackAccessor<T: Interpolate> {
    /// Evaluate the track at `time_ms`, falling back to `default` if empty.
    fn get(&self, time_ms: u64, default: T) -> T;
    /// Evaluate the track at `time_ms`, returning `None` when no track exists.
    fn get_or_default(&self, time_ms: u64) -> Option<T>;
    /// Ensure the track exists, creating it with `default` if absent.
    fn ensure(&mut self, default: T) -> &mut PropertyTrack<T>;
    /// Return the value of the last keyframe, or `default` if empty.
    fn last(&self, default: T) -> T;
    /// Return the timestamp of the last keyframe, if any.
    fn last_time(&self) -> Option<u64>;
    /// Check whether a keyframe exists at exactly `time_ms`.
    fn has_keyframe_at(&self, time_ms: u64) -> bool;
}

impl<T: Interpolate> TrackAccessor<T> for Option<PropertyTrack<T>> {
    #[inline]
    fn get(&self, time_ms: u64, default: T) -> T {
        self.as_ref().map(|t| t.evaluate(time_ms)).unwrap_or(default)
    }
    #[inline]
    fn get_or_default(&self, time_ms: u64) -> Option<T> {
        self.as_ref().map(|t| t.evaluate(time_ms))
    }
    fn ensure(&mut self, default: T) -> &mut PropertyTrack<T> {
        self.get_or_insert_with(|| PropertyTrack::new(default))
    }
    fn last(&self, default: T) -> T {
        self.as_ref().map(|t| t.last_value()).unwrap_or(default)
    }
    fn last_time(&self) -> Option<u64> {
        self.as_ref().and_then(|t| t.last_keyframe_time())
    }
    fn has_keyframe_at(&self, time_ms: u64) -> bool {
        self.as_ref().map(|t| t.keyframes.contains_key(&time_ms)).unwrap_or(false)
    }
}

impl<T: Interpolate> TrackAccessor<T> for Option<Box<PropertyTrack<T>>> {
    #[inline]
    fn get(&self, time_ms: u64, default: T) -> T {
        self.as_deref().map(|t| t.evaluate(time_ms)).unwrap_or(default)
    }
    #[inline]
    fn get_or_default(&self, time_ms: u64) -> Option<T> {
        self.as_deref().map(|t| t.evaluate(time_ms))
    }
    fn ensure(&mut self, default: T) -> &mut PropertyTrack<T> {
        self.get_or_insert_with(|| Box::new(PropertyTrack::new(default)))
    }
    fn last(&self, default: T) -> T {
        self.as_deref().map(|t| t.last_value()).unwrap_or(default)
    }
    fn last_time(&self) -> Option<u64> {
        self.as_deref().and_then(|t| t.last_keyframe_time())
    }
    fn has_keyframe_at(&self, time_ms: u64) -> bool {
        self.as_deref().map(|t| t.keyframes.contains_key(&time_ms)).unwrap_or(false)
    }
}

/// Mutable slot reference abstracting over inline vs. boxed `PropertyTrack` storage.
pub enum TrackSlotMut<'a, T> {
    /// Track stored inline as `Option<PropertyTrack<T>>`.
    Inline(&'a mut Option<PropertyTrack<T>>),
    /// Cold track stored out-of-line as `Option<Box<PropertyTrack<T>>>`.
    Boxed(&'a mut Option<Box<PropertyTrack<T>>>),
}

impl<'a, T> TrackSlotMut<'a, T> {
    /// Borrow the underlying track if present.
    pub fn as_ref(&self) -> Option<&PropertyTrack<T>> {
        match self {
            Self::Inline(opt) => opt.as_ref(),
            Self::Boxed(opt) => opt.as_deref(),
        }
    }

    /// Mutably borrow the underlying track if present.
    pub fn as_mut(&mut self) -> Option<&mut PropertyTrack<T>> {
        match self {
            Self::Inline(opt) => opt.as_mut(),
            Self::Boxed(opt) => opt.as_deref_mut(),
        }
    }

    /// True when no track has been allocated in this slot.
    pub fn is_none(&self) -> bool {
        self.as_ref().is_none()
    }

    /// True when a track is present in this slot.
    pub fn is_some(&self) -> bool {
        self.as_ref().is_some()
    }

    /// Take the underlying track out of the slot, leaving `None`.
    pub fn take(&mut self) -> Option<PropertyTrack<T>> {
        match self {
            Self::Inline(opt) => opt.take(),
            Self::Boxed(opt) => opt.take().map(|boxed| *boxed),
        }
    }

    /// Replace the slot contents with `track`, returning a mutable reference to it.
    pub fn insert(&mut self, track: PropertyTrack<T>) -> &mut PropertyTrack<T> {
        match self {
            Self::Inline(opt) => opt.insert(track),
            Self::Boxed(opt) => opt.insert(Box::new(track)),
        }
    }

    /// Replace the slot with `value`, returning any previous track.
    pub fn replace(&mut self, value: Option<PropertyTrack<T>>) -> Option<PropertyTrack<T>> {
        let prev = self.take();
        if let Some(track) = value {
            self.insert(track);
        }
        prev
    }
}

impl<T: Interpolate> TrackAccessor<T> for TrackSlotMut<'_, T> {
    fn get(&self, time_ms: u64, default: T) -> T {
        self.as_ref().map(|t| t.evaluate(time_ms)).unwrap_or(default)
    }
    fn get_or_default(&self, time_ms: u64) -> Option<T> {
        self.as_ref().map(|t| t.evaluate(time_ms))
    }
    fn ensure(&mut self, default: T) -> &mut PropertyTrack<T> {
        match self {
            Self::Inline(opt) => opt.ensure(default),
            Self::Boxed(opt) => opt.ensure(default),
        }
    }
    fn last(&self, default: T) -> T {
        self.as_ref().map(|t| t.last_value()).unwrap_or(default)
    }
    fn last_time(&self) -> Option<u64> {
        self.as_ref().and_then(|t| t.last_keyframe_time())
    }
    fn has_keyframe_at(&self, time_ms: u64) -> bool {
        self.as_ref().map(|t| t.keyframes.contains_key(&time_ms)).unwrap_or(false)
    }
}

/// Trait for values that can be interpolated between two states.
pub trait Interpolate: Clone {
    /// Interpolate between `self` and `other` using parameter `t` in `[0, 1]`.
    fn interpolate(&self, other: &Self, t: f32) -> Self;
}

impl Interpolate for f32 {
    #[inline]
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        self + (other - self) * t.clamp(0.0, 1.0)
    }
}

impl Interpolate for f64 {
    #[inline]
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        self + (other - self) * t.clamp(0.0, 1.0) as f64
    }
}

impl Interpolate for [f32; 2] {
    #[inline]
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        [
            self[0] + (other[0] - self[0]) * t,
            self[1] + (other[1] - self[1]) * t,
        ]
    }
}

impl Interpolate for [f32; 4] {
    #[inline]
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        [
            self[0] + (other[0] - self[0]) * t,
            self[1] + (other[1] - self[1]) * t,
            self[2] + (other[2] - self[2]) * t,
            self[3] + (other[3] - self[3]) * t,
        ]
    }
}

impl Interpolate for [f32; 6] {
    #[inline]
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        [
            self[0] + (other[0] - self[0]) * t,
            self[1] + (other[1] - self[1]) * t,
            self[2] + (other[2] - self[2]) * t,
            self[3] + (other[3] - self[3]) * t,
            self[4] + (other[4] - self[4]) * t,
            self[5] + (other[5] - self[5]) * t,
        ]
    }
}

impl Interpolate for u32 {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { *self } else { *other }
    }
}

impl Interpolate for bool {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { *self } else { *other }
    }
}

impl Interpolate for MorphOptions {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { *self } else { *other }
    }
}

impl Interpolate for super::animation_track::CalloutPlace {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { *self } else { *other }
    }
}

impl Interpolate for super::animation_track::BlendMode {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { *self } else { *other }
    }
}

impl Interpolate for String {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { self.clone() } else { other.clone() }
    }
}

impl Interpolate for Vec<String> {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { self.clone() } else { other.clone() }
    }
}

impl Interpolate for Vec<crate::timeline::EntityId> {
    /// A child order is discrete: each keyframe holds a complete order, so the
    /// midpoint swap matches `Vec<String>` rather than blending positions here
    /// (the layout path interpolates the resulting *positions*).
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { self.clone() } else { other.clone() }
    }
}

impl Interpolate for Vec<f32> {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if self.is_empty() || other.is_empty() || self.len() != other.len() {
            if t < 0.5 { self.clone() } else { other.clone() }
        } else {
            self.iter().zip(other.iter()).map(|(a, b)| a + (b - a) * t).collect()
        }
    }
}

impl Interpolate for GradientSpec {
    /// Cross-fades two ramps: matching shape kinds and stop counts lerp their
    /// geometry and colors, anything else swaps over at the midpoint.
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        let shape = match (self.shape, other.shape) {
            (GradientShape::Linear { angle: a }, GradientShape::Linear { angle: b }) => {
                GradientShape::Linear { angle: lerp(a, b) }
            },
            (
                GradientShape::Radial {
                    center: c0,
                    radius: r0,
                },
                GradientShape::Radial {
                    center: c1,
                    radius: r1,
                },
            ) => GradientShape::Radial {
                center: [lerp(c0[0], c1[0]), lerp(c0[1], c1[1])],
                radius: lerp(r0, r1),
            },
            (
                GradientShape::Sweep {
                    center: c0,
                    angle: a,
                },
                GradientShape::Sweep {
                    center: c1,
                    angle: b,
                },
            ) => GradientShape::Sweep {
                center: [lerp(c0[0], c1[0]), lerp(c0[1], c1[1])],
                angle: lerp(a, b),
            },
            // Different kinds: swap at the midpoint rather than inventing a
            // mapping between ramp geometries.
            (a, _) if t < 0.5 => a,
            (_, b) => b,
        };
        let stops = if self.stops.len() != other.stops.len() {
            if t < 0.5 {
                self.stops.clone()
            } else {
                other.stops.clone()
            }
        } else {
            self.stops
                .iter()
                .zip(other.stops.iter())
                .map(|(a, b)| GradientStop {
                    offset: lerp(a.offset, b.offset),
                    color: [
                        lerp(a.color[0], b.color[0]),
                        lerp(a.color[1], b.color[1]),
                        lerp(a.color[2], b.color[2]),
                        lerp(a.color[3], b.color[3]),
                    ],
                })
                .collect()
        };
        Self {
            shape,
            stops,
            // Discrete settings follow the earlier keyframe until the swap.
            extend: if t < 0.5 { self.extend } else { other.extend },
            space: if t < 0.5 { self.space } else { other.space },
        }
    }
}

impl Interpolate for Vec<[f32; 2]> {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if self.is_empty() || other.is_empty() || self.len() != other.len() {
            if t < 0.5 { self.clone() } else { other.clone() }
        } else {
            self.iter()
                .zip(other.iter())
                .map(|(a, b)| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t])
                .collect()
        }
    }
}

/// A keyed animation track holding values of type `T` over time.
#[derive(Debug)]
#[cfg_attr(
    feature = "serde",
    derive(Serialize, Deserialize),
    serde(bound = "T: Serialize + for<'de2> Deserialize<'de2> + Clone")
)]
pub struct PropertyTrack<T> {
    /// Compact Copy-on-Write keyframe storage.
    pub(crate) keyframes: Keyframes<T>,
    /// Value used when no keyframes are defined.
    pub(crate) default_value: T,
}

impl<T: Interpolate> Clone for PropertyTrack<T> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            keyframes: self.keyframes.clone(),
            default_value: self.default_value.clone(),
        }
    }
}

impl<T: Interpolate> PropertyTrack<T> {
    /// Create a new track with the given default value.
    #[inline]
    pub fn new(default_value: T) -> Self {
        Self {
            keyframes: Keyframes::new(),
            default_value,
        }
    }
    /// Insert a keyframe at `time_ms` with `value` and `easing`.
    pub fn add_keyframe(&mut self, time_ms: u64, value: T, easing: Easing) {
        self.keyframes.insert(time_ms, (value, easing));
    }
    /// Seed a new segment without replacing a key that ends the preceding span.
    pub(crate) fn seed_keyframe(&mut self, time_ms: u64) {
        if !self.keyframes.contains_key(&time_ms) {
            self.add_keyframe(time_ms, self.evaluate(time_ms), Easing::Linear);
        }
    }

    /// Seed from a value sampled before pruning the previous span.
    pub(crate) fn seed_sampled_keyframe(&mut self, time_ms: u64, value: T) {
        if !self.keyframes.contains_key(&time_ms) {
            self.add_keyframe(time_ms, value, Easing::Linear);
        }
    }

    /// Evaluate the interpolated value at `time_ms`.
    #[inline]
    pub fn evaluate(&self, time_ms: u64) -> T {
        self.evaluate_with(time_ms, T::clone)
    }
    /// Evaluate the interpolated value at `time_s` (in seconds) directly in
    /// floating-point seconds without quantizing to integer milliseconds.
    #[inline]
    pub fn evaluate_seconds(&self, time_s: f64) -> T {
        self.evaluate_seconds_with(time_s, T::clone)
    }
    /// Optimized evaluate for `Copy` types - avoids heap allocation on clone.
    #[inline]
    pub fn evaluate_copy(&self, time_ms: u64) -> T
    where
        T: Copy,
    {
        // Share `evaluate`'s single `evaluate_with` instantiation instead of
        // monomorphizing a second clone-strategy version for every `Copy` type.
        self.evaluate(time_ms)
    }
    /// Returns `true` if this property track is currently inside an
    /// interpolation segment - there exists both a previous keyframe at
    /// `time <= time_ms` AND a next keyframe at `time > time_ms`.
    pub fn is_currently_animating(&self, time_ms: u64) -> bool {
        let slice = self.keyframes.as_slice();
        if slice.len() < 2 {
            false
        } else {
            time_ms >= slice[0].time_ms && time_ms < slice[slice.len() - 1].time_ms
        }
    }
    /// Returns the interpolation segment for `time_ms`, if one exists between
    /// two keyframes. Returns `(found_time, prev_val, found_val, progress, found_easing)`
    /// where `progress` is in `(0, 1]`.
    pub(crate) fn interpolation_segment(
        &self,
        time_ms: u64,
    ) -> Option<(u64, &T, &T, f32, &Easing)> {
        self.keyframes.interpolation_segment(time_ms)
    }

    /// Returns the interpolation segment along with the segment duration.
    pub(crate) fn interpolation_segment_with_duration(
        &self,
        time_ms: u64,
    ) -> Option<(u64, &T, &T, f32, f32, &Easing)> {
        self.keyframes.interpolation_segment_with_duration(time_ms)
    }

    /// Prune any keyframes strictly after `time_ms`.
    pub fn split_off_after(&mut self, time_ms: u64) {
        self.keyframes.split_off(&(time_ms + 1));
    }
    /// Core evaluation logic parameterized by clone strategy.
    #[inline]
    fn evaluate_with(&self, time_ms: u64, clone_val: impl Fn(&T) -> T) -> T {
        let slice = self.keyframes.as_slice();
        match slice {
            [] => clone_val(&self.default_value),
            [only] => clone_val(&only.payload.0),
            [first, .., last] => {
                if time_ms <= first.time_ms {
                    clone_val(&first.payload.0)
                } else if time_ms >= last.time_ms {
                    clone_val(&last.payload.0)
                } else {
                    let idx = if slice.len() == 2 {
                        1
                    } else {
                        slice.partition_point(|k| k.time_ms < time_ms)
                    };
                    let found = &slice[idx];
                    // An authored endpoint is its exact value, not an arithmetic blend.
                    // In particular, infinity + (finite - infinity) * 1 is NaN.
                    if time_ms == found.time_ms {
                        clone_val(&found.payload.0)
                    } else {
                        let prev = &slice[idx - 1];
                        let progress =
                            (time_ms - prev.time_ms) as f32 / (found.time_ms - prev.time_ms) as f32;
                        let eased_progress = apply_easing(progress, found.payload.1);
                        prev.payload.0.interpolate(&found.payload.0, eased_progress)
                    }
                }
            },
        }
    }
    /// Core sub-millisecond evaluation logic parameterized by clone strategy.
    fn evaluate_seconds_with(&self, time_s: f64, clone_val: impl Fn(&T) -> T) -> T {
        let slice = self.keyframes.as_slice();
        match slice {
            [] => clone_val(&self.default_value),
            [only] => clone_val(&only.payload.0),
            [first, .., last] => {
                let first_s = first.time_ms as f64 / 1000.0;
                if time_s.is_nan() || time_s <= first_s {
                    clone_val(&first.payload.0)
                } else {
                    let last_s = last.time_ms as f64 / 1000.0;
                    if time_s >= last_s {
                        clone_val(&last.payload.0)
                    } else {
                        let idx = if slice.len() == 2 {
                            1
                        } else {
                            slice.partition_point(|k| (k.time_ms as f64 / 1000.0) < time_s)
                        };
                        let found = &slice[idx];
                        let found_s = found.time_ms as f64 / 1000.0;
                        if time_s == found_s {
                            clone_val(&found.payload.0)
                        } else {
                            let prev = &slice[idx - 1];
                            let prev_s = prev.time_ms as f64 / 1000.0;
                            let progress = ((time_s - prev_s) / (found_s - prev_s)) as f32;
                            let eased_progress = apply_easing(progress, found.payload.1);
                            prev.payload.0.interpolate(&found.payload.0, eased_progress)
                        }
                    }
                }
            },
        }
    }
    /// Return the value of the most recent keyframe, or the default.
    pub fn last_value(&self) -> T {
        self.last_value_with(T::clone)
    }
    /// Return the value of the most recent keyframe, or the default, using a custom clone strategy.
    fn last_value_with(&self, clone_val: impl Fn(&T) -> T) -> T {
        self.keyframes
            .as_slice()
            .last()
            .map(|k| clone_val(&k.payload.0))
            .unwrap_or_else(|| clone_val(&self.default_value))
    }
    /// Return the timestamp of the most recent keyframe, if any.
    pub fn last_keyframe_time(&self) -> Option<u64> {
        self.keyframes.last_keyframe_time()
    }
    /// Returns true if this track has keyframes that could change value over time.
    /// A track with 0 keyframes or 1 keyframe at time 0 is effectively static.
    #[inline]
    pub fn is_effectively_static(&self) -> bool {
        match self.keyframes.as_slice() {
            [] => true,
            [only] => only.time_ms == 0,
            _ => false,
        }
    }

    /// Sets the default value.
    pub fn set_default_value(&mut self, value: T) {
        self.default_value = value;
    }

    /// Returns a reference to the default value.
    pub fn default_value(&self) -> &T {
        &self.default_value
    }

    /// Returns a reference to the keyframes container.
    pub fn keyframes(&self) -> &Keyframes<T> {
        self.keyframes_raw()
    }

    /// Returns a mutable reference to the keyframes container.
    pub fn keyframes_mut(&mut self) -> &mut Keyframes<T> {
        &mut self.keyframes
    }
}

impl<T> PropertyTrack<T> {
    /// Returns raw keyframe data without requiring `T: Interpolate`.
    ///
    /// Use this for read-only access to keyframe timestamps and values
    /// when you don't need interpolation (e.g., displaying keyframe times
    /// in a GUI). Prefer [`keyframes`](Self::keyframes) when `T` implements
    /// [`crate::timeline::Interpolate`], as it makes the trait bound explicit at the call site.
    pub fn keyframes_raw(&self) -> &Keyframes<T> {
        &self.keyframes
    }
}

impl PropertyTrack<[f32; 2]> {
    /// Return the current velocity vector [dx/dt, dy/dt] in pt/ms at `time_ms`.
    pub fn velocity_at(&self, time_ms: u64) -> [f32; 2] {
        if let Some((_found_time, prev_val, found_val, progress, duration, easing)) =
            self.interpolation_segment_with_duration(time_ms)
            && duration > 0.0
        {
            let d_ease = crate::easing::easing_derivative(progress, *easing);
            let dx = (found_val[0] - prev_val[0]) / duration * d_ease;
            let dy = (found_val[1] - prev_val[1]) / duration * d_ease;
            return [dx, dy];
        }
        [0.0, 0.0]
    }
}

impl PropertyTrack<f32> {
    /// Integrate this scalar rate track over `[0, time_ms]` in seconds.
    ///
    /// Uses exact trapezoidal integration for constant/linear segments and
    /// deterministic 4-point Gauss-Legendre quadrature for curved easings so
    /// keyframed speed ramps (`0 -> v -> 0`) remain smooth and monotonic.
    pub fn integrate_seconds(&self, time_ms: u64) -> f32 {
        const GL4_NODES: [f64; 4] = [
            -0.861_136_311_594_052_6,
            -0.339_981_043_584_856_26,
            0.339_981_043_584_856_26,
            0.861_136_311_594_052_6,
        ];
        const GL4_WEIGHTS: [f64; 4] = [
            0.347_854_845_137_453_84,
            0.652_145_154_862_546_1,
            0.652_145_154_862_546_1,
            0.347_854_845_137_453_84,
        ];

        if time_ms == 0 {
            return 0.0;
        }
        let slice = self.keyframes.as_slice();
        match slice {
            [] => (f64::from(self.default_value) * (time_ms as f64 / 1000.0)) as f32,
            [only] => (f64::from(only.payload.0) * (time_ms as f64 / 1000.0)) as f32,
            [first, .., last] => {
                let mut total = 0.0_f64;
                if first.time_ms > 0 {
                    let lead_ms = time_ms.min(first.time_ms);
                    total += f64::from(first.payload.0) * (lead_ms as f64 / 1000.0);
                }
                for pair in slice.windows(2) {
                    let prev = &pair[0];
                    let next = &pair[1];
                    if time_ms <= prev.time_ms {
                        break;
                    }
                    let span_ms = next.time_ms.saturating_sub(prev.time_ms);
                    if span_ms == 0 {
                        continue;
                    }
                    let seg_end = time_ms.min(next.time_ms);
                    let seg_dt = span_ms as f64 / 1000.0;
                    let p_end = (seg_end - prev.time_ms) as f64 / span_ms as f64;
                    let v0 = f64::from(prev.payload.0);
                    let v1 = f64::from(next.payload.0);
                    let dv = v1 - v0;
                    let easing = next.payload.1;
                    if dv.abs() <= 1e-12 {
                        total += v0 * (seg_dt * p_end);
                    } else if matches!(easing, Easing::Linear) {
                        total += seg_dt * (v0 * p_end + 0.5 * dv * p_end * p_end);
                    } else {
                        let half = 0.5 * p_end;
                        let mut quad = 0.0_f64;
                        for i in 0..4 {
                            let p = half * (GL4_NODES[i] + 1.0);
                            let eased = f64::from(apply_easing(p as f32, easing));
                            quad += GL4_WEIGHTS[i] * (v0 + dv * eased);
                        }
                        total += quad * half * seg_dt;
                    }
                }
                if time_ms > last.time_ms {
                    let tail_ms = time_ms - last.time_ms;
                    total += f64::from(last.payload.0) * (tail_ms as f64 / 1000.0);
                }
                total as f32
            },
        }
    }

    /// Return the current scalar velocity dx/dt in 1/ms at `time_ms`.
    pub fn velocity_at(&self, time_ms: u64) -> f32 {
        if let Some((_found_time, prev_val, found_val, progress, duration, easing)) =
            self.interpolation_segment_with_duration(time_ms)
            && duration > 0.0
        {
            let d_ease = crate::easing::easing_derivative(progress, *easing);
            return (found_val - prev_val) / duration * d_ease;
        }
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn property_track_0_1_2_5_keyframe_parity_slicing_cloning_and_mutation() {
        // 0 keyframes
        let mut t0 = PropertyTrack::new(7.5_f32);
        assert_eq!(t0.keyframes().len(), 0);
        assert!(t0.keyframes().as_slice().is_empty());
        assert!(t0.is_effectively_static());
        assert_eq!(t0.evaluate(0), 7.5);
        assert_eq!(t0.evaluate(500), 7.5);
        let t0_clone = t0.clone();
        assert_eq!(t0_clone.evaluate(500), 7.5);

        // 1 keyframe
        t0.add_keyframe(0, 12.0, Easing::Linear);
        assert_eq!(t0.keyframes().len(), 1);
        assert_eq!(t0.keyframes().as_slice().len(), 1);
        assert!(t0.is_effectively_static());
        assert_eq!(t0.evaluate(0), 12.0);
        assert_eq!(t0.evaluate(999), 12.0);
        assert_eq!(t0_clone.evaluate(0), 7.5);

        // 2 keyframes
        let mut t2 = t0.clone();
        t2.add_keyframe(1000, 32.0, Easing::Linear);
        assert_eq!(t2.keyframes().len(), 2);
        assert!(!t2.is_effectively_static());
        assert_eq!(t2.evaluate(0), 12.0);
        assert_eq!(t2.evaluate(500), 22.0);
        assert_eq!(t2.evaluate(1000), 32.0);
        assert_eq!(t2.evaluate(1500), 32.0);
        assert_eq!(t0.keyframes().len(), 1, "CoW detach kept t0 intact");

        // 5 keyframes (inserted out of order, cloned, mutated via as_mut_slice & split_off_after)
        let mut t5 = t2.clone();
        t5.add_keyframe(4000, 100.0, Easing::Linear);
        t5.add_keyframe(2000, 52.0, Easing::Linear);
        t5.add_keyframe(3000, 76.0, Easing::Linear);
        assert_eq!(t5.keyframes().len(), 5);
        assert_eq!(
            t5.keyframes().as_slice().iter().map(|k| k.time_ms).collect::<Vec<_>>(),
            vec![0, 1000, 2000, 3000, 4000]
        );
        assert_eq!(t5.evaluate(1500), 42.0);
        assert_eq!(t5.evaluate(2500), 64.0);
        assert_eq!(t5.evaluate(3500), 88.0);

        let t5_snapshot = t5.clone();
        t5.keyframes_mut().as_mut_slice()[2].payload.0 = 60.0;
        assert_eq!(t5.evaluate(2000), 60.0);
        assert_eq!(t5_snapshot.evaluate(2000), 52.0, "as_mut_slice detached cleanly");

        t5.split_off_after(2000);
        assert_eq!(t5.keyframes().len(), 3);
        assert_eq!(t5.evaluate(3500), 60.0);
        assert_eq!(t5_snapshot.keyframes().len(), 5);
    }

    #[test]
    fn exact_keyframe_endpoints_do_not_blend_nonfinite_values() {
        let mut track = PropertyTrack::new(f32::INFINITY);
        track.add_keyframe(499, f32::INFINITY, Easing::Linear);
        track.add_keyframe(500, 800.0, Easing::Linear);
        for time in [0, 499, 500, 501, 500, 0] {
            assert_eq!(track.evaluate(time), if time < 500 { f32::INFINITY } else { 800.0 });
            assert_eq!(track.evaluate_copy(time), track.evaluate(time));
        }
        // Exercise 4-keyframe storage and both directions of the infinity boundary.
        track.add_keyframe(600, f32::NEG_INFINITY, Easing::Linear);
        track.add_keyframe(700, 42.0, Easing::Linear);
        assert_eq!(track.evaluate(600), f32::NEG_INFINITY);
        assert_eq!(track.evaluate(700), 42.0);
        assert_eq!(track.evaluate(500), 800.0);

        let mut vector = PropertyTrack::new([f32::NAN, f32::INFINITY]);
        vector.add_keyframe(0, [f32::NAN, f32::INFINITY], Easing::Linear);
        vector.add_keyframe(10, [3.0, 4.0], Easing::Linear);
        assert_eq!(vector.evaluate(10), [3.0, 4.0]);
        assert!(vector.evaluate(0)[0].is_nan());

        let mut double = PropertyTrack::new(f64::NEG_INFINITY);
        double.add_keyframe(0, f64::NEG_INFINITY, Easing::Linear);
        double.add_keyframe(10, 2.0, Easing::Linear);
        assert_eq!(double.evaluate(10), 2.0);
    }

    #[test]
    fn finite_interior_interpolation_is_unchanged_by_endpoint_sampling() {
        let mut track = PropertyTrack::new(0.0_f32);
        track.add_keyframe(0, 10.0, Easing::Linear);
        track.add_keyframe(1000, 30.0, Easing::Linear);
        for time in [500, 0, 999, 1000, 250, 1001] {
            let expected = 10.0 + 20.0 * (time as f32 / 1000.0).clamp(0.0, 1.0);
            assert_eq!(track.evaluate(time), expected);
        }
    }

    #[test]
    fn exact_endpoint_sampling_preserves_finite_velocity_contract() {
        let mut scalar = PropertyTrack::new(0.0_f32);
        scalar.add_keyframe(0, 10.0, Easing::Linear);
        scalar.add_keyframe(1000, 30.0, Easing::Linear);
        let mut vector = PropertyTrack::new([0.0_f32; 2]);
        vector.add_keyframe(0, [10.0, 20.0], Easing::Linear);
        vector.add_keyframe(1000, [30.0, 60.0], Easing::Linear);
        for time in [500, 1000, 1001, 0, 1000, 500] {
            let expected = if time > 0 && time <= 1000 { 0.02 } else { 0.0 };
            let _ = scalar.evaluate(time);
            let _ = vector.evaluate(time);
            assert_eq!(scalar.velocity_at(time), expected);
            assert_eq!(vector.velocity_at(time), [expected, expected * 2.0]);
        }
    }

    #[test]
    fn replacing_cached_endpoint_invalidates_value_for_repeated_seeks() {
        let mut track = PropertyTrack::new(0.0_f32);
        track.add_keyframe(0, 10.0, Easing::Linear);
        track.add_keyframe(1000, 30.0, Easing::Linear);
        assert_eq!(track.evaluate(1000), 30.0);
        assert_eq!(track.evaluate_copy(1000), 30.0);
        track.add_keyframe(1000, 50.0, Easing::Linear);
        assert_eq!(track.evaluate(1000), 50.0);
        assert_eq!(track.evaluate(500), 30.0);
        assert_eq!(track.evaluate(1000), 50.0);
        track.keyframes_mut().insert(1000, (70.0, Easing::Linear));
        assert_eq!(track.evaluate_copy(1000), 70.0);
        assert_eq!(track.evaluate(0), 10.0);
        assert_eq!(track.evaluate(500), 40.0);
        assert_eq!(track.evaluate(1000), 70.0);
    }

    /// A type that does not implement `Interpolate`.
    /// Verifies that `keyframes_raw()` works without the trait bound.
    #[derive(Debug, Clone)]
    struct NonInterpolatable(u64);

    #[test]
    fn keyframes_raw_works_without_interpolate() {
        let mut keyframes = Keyframes::new();
        keyframes.insert(100, (NonInterpolatable(10), Easing::Linear));
        keyframes.insert(200, (NonInterpolatable(20), Easing::EaseInOut));
        let track: PropertyTrack<NonInterpolatable> = PropertyTrack {
            keyframes,
            default_value: NonInterpolatable(0),
        };

        let raw = track.keyframes_raw();
        assert_eq!(raw.len(), 2);
        assert!(raw.contains_key(&100));
        assert!(raw.contains_key(&200));
        assert_eq!(raw.get(&100).unwrap().0.0, 10);
        assert_eq!(raw.get(&200).unwrap().0.0, 20);
    }

    #[test]
    fn evaluate_seconds_interpolates_sub_millisecond_without_quantization() {
        let mut track = PropertyTrack::new(0.0_f64);
        track.add_keyframe(0, 0.0, Easing::Linear);
        track.add_keyframe(1000, 60.0, Easing::Linear);

        let t = 1.0 / 60.0;
        let val = track.evaluate_seconds(t);
        assert!((val - 1.0).abs() < 1e-5, "expected ~1.0 at 1/60s, got {val}");
        assert_eq!(track.evaluate_seconds(0.0), 0.0);
        assert_eq!(track.evaluate_seconds(-0.5), 0.0);
        assert_eq!(track.evaluate_seconds(1.0), 60.0);
        assert_eq!(track.evaluate_seconds(2.0), 60.0);
    }
}
