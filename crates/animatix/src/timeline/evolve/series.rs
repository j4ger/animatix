//! Uniformly sampled baked time-series storage for `evolve` simulation tracks.

use std::sync::Arc;

use crate::timeline::env::Value;

/// Typed contiguous sample storage for a baked simulation series.
#[derive(Debug, Clone)]
pub enum BakedData {
    /// Scalar `f64` samples.
    Number(Arc<[f64]>),
    /// 2D vector `[f64; 2]` samples.
    Vec2(Arc<[[f64; 2]]>),
    /// 3D vector `[f64; 3]` samples.
    Vec3(Arc<[[f64; 3]]>),
    /// Boolean samples stored as `0` (`false`) or non-zero (`true`).
    Bool(Arc<[u8]>),
}

/// Uniformly sampled simulation series evaluated over `[start_s, end_s]`.
#[derive(Debug, Clone)]
pub struct BakedSeries {
    /// Start timestamp of the first sample in seconds.
    pub start_s: f64,
    /// End timestamp of the final sample in seconds.
    pub end_s: f64,
    /// Nominal sample rate in Hz (`1.0 / dt`).
    pub sample_rate_hz: f64,
    /// Contiguous sample values.
    pub data: BakedData,
}

/// Lifecycle state of an `evolve`-driven variable track.
#[derive(Debug, Clone)]
pub enum BakedTrackState {
    /// Registered during AST walk before post-walk integration runs.
    Pending {
        /// Start time of the simulation in milliseconds.
        from_ms: u64,
        /// Initial state value at `from_ms`.
        initial: Value,
    },
    /// Integrated and baked into a uniform sample series.
    Baked(BakedSeries),
}

impl BakedSeries {
    /// Number of stored samples.
    pub fn len(&self) -> usize {
        match &self.data {
            BakedData::Number(xs) => xs.len(),
            BakedData::Vec2(xs) => xs.len(),
            BakedData::Vec3(xs) => xs.len(),
            BakedData::Bool(xs) => xs.len(),
        }
    }

    /// Whether the series contains zero samples.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether this series stores scalar `f64` numeric samples.
    #[inline]
    pub fn is_scalar_number(&self) -> bool {
        matches!(self.data, BakedData::Number(_))
    }

    /// Number of numeric scalar components per sample (`1` for `Number`, `2` for
    /// `Vec2`, `3` for `Vec3`, or `None` for non-numeric `Bool` series).
    #[inline]
    pub fn numeric_component_count(&self) -> Option<usize> {
        match &self.data {
            BakedData::Number(_) => Some(1),
            BakedData::Vec2(_) => Some(2),
            BakedData::Vec3(_) => Some(3),
            BakedData::Bool(_) => None,
        }
    }

    /// Content identity `(backing_ptr, len, start_bits, end_bits, rate_bits)` for
    /// cache keys that also pin a strong reference to this `BakedSeries`.
    #[inline]
    pub fn content_identity(&self) -> (usize, usize, u64, u64, u64) {
        let (ptr, len) = match &self.data {
            BakedData::Number(xs) => (xs.as_ptr() as usize, xs.len()),
            BakedData::Vec2(xs) => (xs.as_ptr() as usize, xs.len()),
            BakedData::Vec3(xs) => (xs.as_ptr() as usize, xs.len()),
            BakedData::Bool(xs) => (xs.as_ptr() as usize, xs.len()),
        };
        (
            ptr,
            len,
            self.start_s.to_bits(),
            self.end_s.to_bits(),
            self.sample_rate_hz.to_bits(),
        )
    }

    /// Start timestamp rounded to milliseconds.
    pub fn start_ms(&self) -> u64 {
        (self.start_s * 1000.0).round().max(0.0) as u64
    }

    /// End timestamp rounded to milliseconds.
    pub fn end_ms(&self) -> u64 {
        (self.end_s * 1000.0).round().max(0.0) as u64
    }

    /// First sample value, if the series is non-empty.
    #[cfg(test)]
    pub fn first_value(&self) -> Option<Value> {
        if self.is_empty() {
            None
        } else {
            Some(self.sample_at(0))
        }
    }

    /// Last sample value, if the series is non-empty.
    #[cfg(test)]
    pub fn last_value(&self) -> Option<Value> {
        let len = self.len();
        if len == 0 {
            None
        } else {
            Some(self.sample_at(len - 1))
        }
    }

    /// Heap footprint of the backing sample buffer in bytes.
    pub fn memory_bytes(&self) -> usize {
        match &self.data {
            BakedData::Number(xs) => xs.len() * std::mem::size_of::<f64>(),
            BakedData::Vec2(xs) => xs.len() * std::mem::size_of::<[f64; 2]>(),
            BakedData::Vec3(xs) => xs.len() * std::mem::size_of::<[f64; 3]>(),
            BakedData::Bool(xs) => xs.len() * std::mem::size_of::<u8>(),
        }
    }

    /// Fast unboxed `f64` evaluation for scalar `BakedData::Number` series,
    /// matching [`Self::evaluate`] bit-for-bit without `Value` boxing.
    #[inline]
    pub fn evaluate_scalar(&self, time_s: f64) -> Option<f64> {
        let BakedData::Number(xs) = &self.data else {
            return None;
        };
        let len = xs.len();
        if len == 0 {
            return Some(0.0);
        }
        if len == 1 || time_s <= self.start_s {
            return Some(xs[0]);
        }
        if time_s >= self.end_s {
            return Some(xs[len - 1]);
        }
        let (idx, alpha) = self.interp_segment(len, time_s);
        Some(xs[idx] + (xs[idx + 1] - xs[idx]) * alpha)
    }

    /// Fast unboxed `f64` evaluation for component `component` of a numeric
    /// (`Number`, `Vec2`, or `Vec3`) series, matching [`Self::evaluate`] bit-for-bit.
    #[inline]
    pub fn evaluate_component(&self, time_s: f64, component: usize) -> Option<f64> {
        match &self.data {
            BakedData::Number(xs) if component == 0 => {
                let len = xs.len();
                if len == 0 {
                    return Some(0.0);
                }
                if len == 1 || time_s <= self.start_s {
                    return Some(xs[0]);
                }
                if time_s >= self.end_s {
                    return Some(xs[len - 1]);
                }
                let (idx, alpha) = self.interp_segment(len, time_s);
                Some(xs[idx] + (xs[idx + 1] - xs[idx]) * alpha)
            },
            BakedData::Vec2(xs) if component < 2 => {
                let len = xs.len();
                if len == 0 {
                    return Some(0.0);
                }
                if len == 1 || time_s <= self.start_s {
                    return Some(xs[0][component]);
                }
                if time_s >= self.end_s {
                    return Some(xs[len - 1][component]);
                }
                let (idx, alpha) = self.interp_segment(len, time_s);
                let a = xs[idx][component];
                let b = xs[idx + 1][component];
                Some(a + (b - a) * alpha)
            },
            BakedData::Vec3(xs) if component < 3 => {
                let len = xs.len();
                if len == 0 {
                    return Some(0.0);
                }
                if len == 1 || time_s <= self.start_s {
                    return Some(xs[0][component]);
                }
                if time_s >= self.end_s {
                    return Some(xs[len - 1][component]);
                }
                let (idx, alpha) = self.interp_segment(len, time_s);
                let a = xs[idx][component];
                let b = xs[idx + 1][component];
                Some(a + (b - a) * alpha)
            },
            _ => None,
        }
    }

    #[inline]
    fn interp_segment(&self, len: usize, time_s: f64) -> (usize, f64) {
        let pos = (time_s - self.start_s) * self.sample_rate_hz;
        let idx = (pos.floor().max(0.0) as usize).min(len - 2);
        let t0 = self.start_s + (idx as f64) / self.sample_rate_hz;
        let t1 = if idx + 1 == len - 1 {
            self.end_s
        } else {
            self.start_s + ((idx + 1) as f64) / self.sample_rate_hz
        };
        let alpha = if t1 <= t0 {
            0.0
        } else {
            ((time_s - t0) / (t1 - t0)).clamp(0.0, 1.0)
        };
        (idx, alpha)
    }

    /// Evaluate the series at `time_s` (in seconds).
    ///
    /// Numeric and vector series use linear interpolation with exact tail-segment
    /// normalization; boolean series use step-hold semantics.
    pub fn evaluate(&self, time_s: f64) -> Value {
        let len = self.len();
        if len == 0 {
            return self.zero_default();
        }
        if time_s.is_nan() {
            return match &self.data {
                BakedData::Number(_) => Value::Num(f64::NAN),
                BakedData::Vec2(_) => Value::Vec2([f64::NAN; 2]),
                BakedData::Vec3(_) => Value::Vec3([f64::NAN; 3]),
                BakedData::Bool(_) => Value::Bool(false),
            };
        }
        if len == 1 || time_s <= self.start_s {
            return self.sample_at(0);
        }
        if time_s >= self.end_s {
            return self.sample_at(len - 1);
        }

        if let BakedData::Bool(xs) = &self.data {
            let pos = (time_s - self.start_s) * self.sample_rate_hz;
            let idx = (pos.floor().max(0.0) as usize).min(len - 2);
            return Value::Bool(xs[idx] != 0);
        }

        let (idx, alpha) = self.interp_segment(len, time_s);
        match &self.data {
            BakedData::Number(xs) => Value::Num(xs[idx] + (xs[idx + 1] - xs[idx]) * alpha),
            BakedData::Vec2(xs) => {
                let a = xs[idx];
                let b = xs[idx + 1];
                Value::Vec2([a[0] + (b[0] - a[0]) * alpha, a[1] + (b[1] - a[1]) * alpha])
            },
            BakedData::Vec3(xs) => {
                let a = xs[idx];
                let b = xs[idx + 1];
                Value::Vec3([
                    a[0] + (b[0] - a[0]) * alpha,
                    a[1] + (b[1] - a[1]) * alpha,
                    a[2] + (b[2] - a[2]) * alpha,
                ])
            },
            BakedData::Bool(_) => unreachable!("handled above"),
        }
    }

    /// Evaluate the series directly into contiguous `f64` VM slots at `dst`,
    /// avoiding `Value` enum boxing in hot coupled-`evolve` step loops.
    #[inline]
    pub(crate) fn evaluate_into_slots(&self, time_s: f64, slots: &mut [f64], dst: usize) {
        let len = self.len();
        if len == 0 {
            return;
        }
        if time_s.is_nan() {
            match &self.data {
                BakedData::Number(_) => slots[dst] = f64::NAN,
                BakedData::Vec2(_) => {
                    slots[dst] = f64::NAN;
                    slots[dst + 1] = f64::NAN;
                },
                BakedData::Vec3(_) => {
                    slots[dst] = f64::NAN;
                    slots[dst + 1] = f64::NAN;
                    slots[dst + 2] = f64::NAN;
                },
                BakedData::Bool(_) => slots[dst] = 0.0,
            }
            return;
        }
        if len == 1 || time_s <= self.start_s {
            self.write_sample_to_slots(0, slots, dst);
            return;
        }
        if time_s >= self.end_s {
            self.write_sample_to_slots(len - 1, slots, dst);
            return;
        }

        if let BakedData::Bool(xs) = &self.data {
            let pos = (time_s - self.start_s) * self.sample_rate_hz;
            let idx = (pos.floor().max(0.0) as usize).min(len - 2);
            slots[dst] = if xs[idx] != 0 { 1.0 } else { 0.0 };
            return;
        }

        let (idx, alpha) = self.interp_segment(len, time_s);
        match &self.data {
            BakedData::Number(xs) => {
                slots[dst] = xs[idx] + (xs[idx + 1] - xs[idx]) * alpha;
            },
            BakedData::Vec2(xs) => {
                let a = xs[idx];
                let b = xs[idx + 1];
                slots[dst] = a[0] + (b[0] - a[0]) * alpha;
                slots[dst + 1] = a[1] + (b[1] - a[1]) * alpha;
            },
            BakedData::Vec3(xs) => {
                let a = xs[idx];
                let b = xs[idx + 1];
                slots[dst] = a[0] + (b[0] - a[0]) * alpha;
                slots[dst + 1] = a[1] + (b[1] - a[1]) * alpha;
                slots[dst + 2] = a[2] + (b[2] - a[2]) * alpha;
            },
            BakedData::Bool(_) => unreachable!("handled above"),
        }
    }

    #[inline]
    fn write_sample_to_slots(&self, idx: usize, slots: &mut [f64], dst: usize) {
        match &self.data {
            BakedData::Number(xs) => slots[dst] = xs[idx],
            BakedData::Vec2(xs) => {
                slots[dst] = xs[idx][0];
                slots[dst + 1] = xs[idx][1];
            },
            BakedData::Vec3(xs) => {
                slots[dst] = xs[idx][0];
                slots[dst + 1] = xs[idx][1];
                slots[dst + 2] = xs[idx][2];
            },
            BakedData::Bool(xs) => slots[dst] = if xs[idx] != 0 { 1.0 } else { 0.0 },
        }
    }

    /// Whether the series value at `0.0` and `end_s` match within `1e-4` for
    /// numeric/vector variants or exact equality for booleans.
    pub fn wraps_at_seconds(&self, end_s: f64) -> bool {
        const EPSILON: f64 = 1e-4;
        match (self.evaluate(0.0), self.evaluate(end_s)) {
            (Value::Num(a), Value::Num(b)) => (a - b).abs() <= EPSILON,
            (Value::Vec2(a), Value::Vec2(b)) => {
                (a[0] - b[0]).abs() <= EPSILON && (a[1] - b[1]).abs() <= EPSILON
            },
            (Value::Vec3(a), Value::Vec3(b)) => {
                (a[0] - b[0]).abs() <= EPSILON
                    && (a[1] - b[1]).abs() <= EPSILON
                    && (a[2] - b[2]).abs() <= EPSILON
            },
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (a, b) => a == b,
        }
    }

    fn zero_default(&self) -> Value {
        match &self.data {
            BakedData::Number(_) => Value::Num(0.0),
            BakedData::Vec2(_) => Value::Vec2([0.0, 0.0]),
            BakedData::Vec3(_) => Value::Vec3([0.0, 0.0, 0.0]),
            BakedData::Bool(_) => Value::Bool(false),
        }
    }

    fn sample_at(&self, idx: usize) -> Value {
        match &self.data {
            BakedData::Number(xs) => Value::Num(xs[idx]),
            BakedData::Vec2(xs) => Value::Vec2(xs[idx]),
            BakedData::Vec3(xs) => Value::Vec3(xs[idx]),
            BakedData::Bool(xs) => Value::Bool(xs[idx] != 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_before_start_and_after_end() {
        let series = BakedSeries {
            start_s: 1.0,
            end_s: 3.0,
            sample_rate_hz: 1.0,
            data: BakedData::Number(Arc::from([10.0, 20.0, 30.0])),
        };
        assert_eq!(series.len(), 3);
        assert!(!series.is_empty());
        assert_eq!(series.start_ms(), 1000);
        assert_eq!(series.end_ms(), 3000);
        assert_eq!(series.first_value(), Some(Value::Num(10.0)));
        assert_eq!(series.last_value(), Some(Value::Num(30.0)));
        assert_eq!(series.memory_bytes(), 3 * std::mem::size_of::<f64>());

        assert_eq!(series.evaluate(-5.0), Value::Num(10.0));
        assert_eq!(series.evaluate(1.0), Value::Num(10.0));
        assert_eq!(series.evaluate(3.0), Value::Num(30.0));
        assert_eq!(series.evaluate(9.5), Value::Num(30.0));

        let empty = BakedSeries {
            start_s: 0.0,
            end_s: 0.0,
            sample_rate_hz: 60.0,
            data: BakedData::Vec2(Arc::from([])),
        };
        assert!(empty.is_empty());
        assert_eq!(empty.first_value(), None);
        assert_eq!(empty.last_value(), None);
        assert_eq!(empty.evaluate(0.5), Value::Vec2([0.0, 0.0]));

        let single = BakedSeries {
            start_s: 0.5,
            end_s: 0.5,
            sample_rate_hz: 60.0,
            data: BakedData::Number(Arc::from([42.0])),
        };
        assert_eq!(single.evaluate(0.0), Value::Num(42.0));
        assert_eq!(single.evaluate(5.0), Value::Num(42.0));
    }

    #[test]
    fn exact_midpoint_lerp() {
        let num = BakedSeries {
            start_s: 0.0,
            end_s: 1.0,
            sample_rate_hz: 2.0,
            data: BakedData::Number(Arc::from([0.0, 10.0, 30.0])),
        };
        assert_eq!(num.evaluate(0.25), Value::Num(5.0));
        assert_eq!(num.evaluate(0.75), Value::Num(20.0));

        let v2 = BakedSeries {
            start_s: 0.0,
            end_s: 1.0,
            sample_rate_hz: 1.0,
            data: BakedData::Vec2(Arc::from([[0.0, 10.0], [20.0, 30.0]])),
        };
        assert_eq!(v2.evaluate(0.5), Value::Vec2([10.0, 20.0]));

        let v3 = BakedSeries {
            start_s: 0.0,
            end_s: 1.0,
            sample_rate_hz: 1.0,
            data: BakedData::Vec3(Arc::from([[1.0, 2.0, 3.0], [5.0, 6.0, 7.0]])),
        };
        assert_eq!(v3.evaluate(0.5), Value::Vec3([3.0, 4.0, 5.0]));
    }

    #[test]
    fn tail_segment_normalization() {
        // 10 Hz nominal spacing (dt = 0.1s), but end_s = 0.25s so the final
        // segment spans [0.2, 0.25] (duration 0.05s) rather than [0.2, 0.3].
        let series = BakedSeries {
            start_s: 0.0,
            end_s: 0.25,
            sample_rate_hz: 10.0,
            data: BakedData::Number(Arc::from([0.0, 10.0, 20.0, 40.0])),
        };
        // Midpoint of tail segment [0.2, 0.25] is 0.225 -> halfway between 20 and 40.
        let Value::Num(mid) = series.evaluate(0.225) else {
            panic!("expected numeric sample");
        };
        assert!((mid - 30.0).abs() < 1e-12, "expected 30.0, got {mid}");
    }

    #[test]
    fn end_s_next_down_oob_guard() {
        // Exact multiple of 1 / sample_rate_hz.
        let exact = BakedSeries {
            start_s: 0.0,
            end_s: 1.0,
            sample_rate_hz: 60.0,
            data: BakedData::Number((0..=60).map(|i| i as f64).collect::<Vec<_>>().into()),
        };
        let Value::Num(near_end) = exact.evaluate(exact.end_s.next_down()) else {
            panic!("expected numeric sample");
        };
        assert!((near_end - 60.0).abs() < 1e-9, "expected ~60.0, got {near_end}");

        // Non-multiple duration with a short tail segment.
        let non_multiple = BakedSeries {
            start_s: 0.0,
            end_s: 0.25,
            sample_rate_hz: 10.0,
            data: BakedData::Number(Arc::from([0.0, 10.0, 20.0, 40.0])),
        };
        let Value::Num(near_tail_end) = non_multiple.evaluate(non_multiple.end_s.next_down())
        else {
            panic!("expected numeric sample");
        };
        assert!((near_tail_end - 40.0).abs() < 1e-9, "expected ~40.0, got {near_tail_end}");
    }

    #[test]
    fn fast_scalar_and_component_sampling_match_value_evaluate() {
        let num = BakedSeries {
            start_s: 0.2,
            end_s: 0.45,
            sample_rate_hz: 10.0,
            data: BakedData::Number(Arc::from([5.0, 15.0, 25.0, 45.0])),
        };
        assert!(num.is_scalar_number());
        assert_eq!(num.numeric_component_count(), Some(1));
        for t in [
            -1.0,
            0.2,
            0.25,
            0.35,
            0.425,
            0.45_f64.next_down(),
            0.45,
            9.0,
        ] {
            let Value::Num(expected) = num.evaluate(t) else {
                panic!("expected Value::Num");
            };
            assert_eq!(num.evaluate_scalar(t), Some(expected));
            assert_eq!(num.evaluate_component(t, 0), Some(expected));
            assert_eq!(num.evaluate_component(t, 1), None);
        }
        assert!(num.evaluate_scalar(f64::NAN).unwrap().is_nan());

        let v2 = BakedSeries {
            start_s: 0.0,
            end_s: 1.0,
            sample_rate_hz: 2.0,
            data: BakedData::Vec2(Arc::from([[1.0, 10.0], [3.0, 30.0], [7.0, 70.0]])),
        };
        assert!(!v2.is_scalar_number());
        assert_eq!(v2.numeric_component_count(), Some(2));
        assert_eq!(v2.evaluate_scalar(0.25), None);
        for t in [-0.5, 0.0, 0.25, 0.75, 1.0, 2.0] {
            let Value::Vec2(expected) = v2.evaluate(t) else {
                panic!("expected Value::Vec2");
            };
            assert_eq!(v2.evaluate_component(t, 0), Some(expected[0]));
            assert_eq!(v2.evaluate_component(t, 1), Some(expected[1]));
            assert_eq!(v2.evaluate_component(t, 2), None);
        }

        let b = BakedSeries {
            start_s: 0.0,
            end_s: 1.0,
            sample_rate_hz: 1.0,
            data: BakedData::Bool(Arc::from([0u8, 1u8])),
        };
        assert!(!b.is_scalar_number());
        assert_eq!(b.numeric_component_count(), None);
        assert_eq!(b.evaluate_scalar(0.5), None);
        assert_eq!(b.evaluate_component(0.5, 0), None);
    }

    #[test]
    fn bool_step_hold() {
        let series = BakedSeries {
            start_s: 0.0,
            end_s: 2.0,
            sample_rate_hz: 1.0,
            data: BakedData::Bool(Arc::from([0u8, 1u8, 0u8])),
        };
        assert_eq!(series.evaluate(0.0), Value::Bool(false));
        assert_eq!(series.evaluate(0.5), Value::Bool(false));
        assert_eq!(series.evaluate(0.999), Value::Bool(false));
        assert_eq!(series.evaluate(1.0), Value::Bool(true));
        assert_eq!(series.evaluate(1.5), Value::Bool(true));
        assert_eq!(series.evaluate(2.0), Value::Bool(false));
    }

    #[test]
    fn wraps_at_seconds_checks_numeric_vec_and_bool() {
        let wrapped_num = BakedSeries {
            start_s: 0.0,
            end_s: 2.0,
            sample_rate_hz: 1.0,
            data: BakedData::Number(Arc::from([1.0, 5.0, 1.0 + 5e-5])),
        };
        assert!(wrapped_num.wraps_at_seconds(2.0));

        let unwrapped_num = BakedSeries {
            start_s: 0.0,
            end_s: 2.0,
            sample_rate_hz: 1.0,
            data: BakedData::Number(Arc::from([1.0, 5.0, 1.01])),
        };
        assert!(!unwrapped_num.wraps_at_seconds(2.0));

        let wrapped_vec2 = BakedSeries {
            start_s: 0.0,
            end_s: 1.0,
            sample_rate_hz: 1.0,
            data: BakedData::Vec2(Arc::from([[1.0, 2.0], [1.0, 2.0 + 1e-5]])),
        };
        assert!(wrapped_vec2.wraps_at_seconds(1.0));

        let unwrapped_bool = BakedSeries {
            start_s: 0.0,
            end_s: 1.0,
            sample_rate_hz: 1.0,
            data: BakedData::Bool(Arc::from([0u8, 1u8])),
        };
        assert!(!unwrapped_bool.wraps_at_seconds(1.0));
    }
}
