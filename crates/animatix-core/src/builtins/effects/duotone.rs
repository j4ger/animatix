//! `Duotone` — maps luminance onto a two-colour ramp.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `Duotone` parameters.
///
/// `shadow` is the colour at luminance 0 and `highlight` the colour at
/// luminance 1; `amount` blends the ramp back over the original, so an
/// unauthored stage (all identities) contributes nothing.
pub const DUOTONE_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("amount", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4),
    // vec4 lands on its own 16-byte line per the host packing rule.
    EffectParamSpec::new(
        "shadow",
        EffectParamKind::Vec4,
        EffectParamValue::Vec4([0.0, 0.0, 0.0, 1.0]),
        16,
        16,
    ),
    EffectParamSpec::new(
        "highlight",
        EffectParamKind::Vec4,
        EffectParamValue::Vec4([1.0, 1.0, 1.0, 1.0]),
        32,
        16,
    ),
];

const DUOTONE_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("duotone")];

/// The `Duotone` effect.
pub struct Duotone;

/// Singleton instance of [`Duotone`].
pub const DUOTONE: Duotone = Duotone;

impl Effect for Duotone {
    fn type_name(&self) -> &str {
        "Duotone"
    }

    fn params(&self) -> &[EffectParamSpec] {
        DUOTONE_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        DUOTONE_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::duotone())
    }

    fn is_translation_invariant(&self) -> bool {
        true
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
        for (index, base) in [1usize, 2].iter().zip([16usize, 32]) {
            if let Some(EffectParamValue::Vec4(color)) = params.values.get(*index) {
                for (channel, value) in color.iter().enumerate() {
                    let at = base + channel * 4;
                    out[at..at + 4].copy_from_slice(&value.to_le_bytes());
                }
            }
        }
    }

    /// Reads only the pixel itself.
    fn support(&self, _params: &EffectParams) -> f32 {
        0.0
    }
}
