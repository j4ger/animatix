//! `MotionBlur` — directional smear along an authored vector, with an
//! alpha-correct linear footprint for sub-pixel offsets.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `MotionBlur` parameters.
///
/// `length` is the smear extent in scene pixels; `angle` is measured in
/// degrees, 0 = to the right, counter-clockwise (y-up scene convention).
pub const MOTION_BLUR_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("length", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4).pixel(),
    EffectParamSpec::new("angle", EffectParamKind::F32, EffectParamValue::F32(0.0), 4, 4),
];

/// Sample-count cap: the tap count is `length` (1 tap per pixel of smear), so
/// this bounds a single pass's work. Beyond ~64 px a chain should use several
/// shorter `MotionBlur` stages or the bloom-style two-pass design.
const MAX_TAPS: i32 = 64;

const MOTION_BLUR_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("motion-blur")];

/// The `MotionBlur` effect.
pub struct MotionBlur;

/// Singleton instance of [`MotionBlur`].
pub const MOTION_BLUR: MotionBlur = MotionBlur;

impl Effect for MotionBlur {
    fn type_name(&self) -> &str {
        "MotionBlur"
    }

    fn params(&self) -> &[EffectParamSpec] {
        MOTION_BLUR_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        MOTION_BLUR_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::motion_blur())
    }

    fn is_translation_invariant(&self) -> bool {
        true
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
        out[4..8].copy_from_slice(&params.f32_at(1).to_le_bytes());
    }

    /// Reads up to `length` pixels along the smear direction.
    fn support(&self, params: &EffectParams) -> f32 {
        params.f32_at(0).clamp(0.0, MAX_TAPS as f32)
    }
}
