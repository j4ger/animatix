//! `Posterize` — quantises each channel to a fixed number of levels.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `Posterize` parameters.
///
/// `levels` is the number of steps per channel (`2` = hard threshold);
/// the identity `0` means "no posterisation", so an unauthored stage skips.
pub const POSTERIZE_PARAMS: &[EffectParamSpec] = &[EffectParamSpec::new(
    "levels",
    EffectParamKind::F32,
    EffectParamValue::F32(0.0),
    0,
    4,
)];

const POSTERIZE_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("posterize")];

/// The `Posterize` effect.
pub struct Posterize;

/// Singleton instance of [`Posterize`].
pub const POSTERIZE: Posterize = Posterize;

impl Effect for Posterize {
    fn type_name(&self) -> &str {
        "Posterize"
    }

    fn params(&self) -> &[EffectParamSpec] {
        POSTERIZE_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        POSTERIZE_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::posterize())
    }

    fn is_translation_invariant(&self) -> bool {
        true
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
    }

    /// Reads only the pixel itself.
    fn support(&self, _params: &EffectParams) -> f32 {
        0.0
    }
}
