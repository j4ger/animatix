//! `Levels` — black/white point remap with gamma.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `Levels` parameters.
///
/// Per channel: `out = out_black + clamp((c - in_black) / (in_white -
/// in_black), 0, 1)^(1/gamma) * (out_white - out_black)`. `in_white ==
/// in_black` (a degenerate range) maps everything to `out_black`.
pub const LEVELS_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("in_black", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4),
    EffectParamSpec::new("in_white", EffectParamKind::F32, EffectParamValue::F32(1.0), 4, 4),
    EffectParamSpec::new("gamma", EffectParamKind::F32, EffectParamValue::F32(1.0), 8, 4),
    EffectParamSpec::new("out_black", EffectParamKind::F32, EffectParamValue::F32(0.0), 12, 4),
    EffectParamSpec::new("out_white", EffectParamKind::F32, EffectParamValue::F32(1.0), 16, 4),
];

const LEVELS_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("levels")];

/// The `Levels` effect.
pub struct Levels;

/// Singleton instance of [`Levels`].
pub const LEVELS: Levels = Levels;

impl Effect for Levels {
    fn type_name(&self) -> &str {
        "Levels"
    }

    fn params(&self) -> &[EffectParamSpec] {
        LEVELS_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        LEVELS_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::levels())
    }

    fn is_translation_invariant(&self) -> bool {
        true
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        for (i, slot) in [0, 4, 8, 12, 16].iter().enumerate() {
            let at = *slot as usize;
            out[at..at + 4].copy_from_slice(&params.f32_at(i).to_le_bytes());
        }
    }

    /// Reads only the pixel itself.
    fn support(&self, _params: &EffectParams) -> f32 {
        0.0
    }
}
