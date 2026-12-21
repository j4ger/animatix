//! `ChromaKey` — YCbCr chroma keying with soft matte and spill suppression.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `ChromaKey` parameters.
///
/// `amount` blends the keyed alpha back over the source (`0` leaves the frame
/// untouched so an unauthored stage is skipped). `key_color` sets the chroma
/// target in RGB. `tolerance` and `softness` shape the `smoothstep` matte in
/// YCbCr (Cb, Cr) distance space. `spill` suppresses key-colour spill on
/// low-distance edge pixels.
pub const CHROMA_KEY_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("amount", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4),
    EffectParamSpec::new("tolerance", EffectParamKind::F32, EffectParamValue::F32(0.25), 4, 4),
    EffectParamSpec::new("softness", EffectParamKind::F32, EffectParamValue::F32(0.1), 8, 4),
    EffectParamSpec::new("spill", EffectParamKind::F32, EffectParamValue::F32(0.5), 12, 4),
    // vec4 lands on its own 16-byte line per the host packing rule.
    EffectParamSpec::new(
        "key_color",
        EffectParamKind::Vec4,
        EffectParamValue::Vec4([0.0, 1.0, 0.0, 1.0]),
        16,
        16,
    ),
];

const CHROMA_KEY_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("chroma-key")];

/// The `ChromaKey` effect.
pub struct ChromaKey;

/// Singleton instance of [`ChromaKey`].
pub const CHROMA_KEY: ChromaKey = ChromaKey;

impl Effect for ChromaKey {
    fn type_name(&self) -> &str {
        "ChromaKey"
    }

    fn params(&self) -> &[EffectParamSpec] {
        CHROMA_KEY_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        CHROMA_KEY_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::chroma_key())
    }

    fn is_translation_invariant(&self) -> bool {
        true
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
        out[4..8].copy_from_slice(&params.f32_at(1).to_le_bytes());
        out[8..12].copy_from_slice(&params.f32_at(2).to_le_bytes());
        out[12..16].copy_from_slice(&params.f32_at(3).to_le_bytes());
        if let Some(EffectParamValue::Vec4(color)) = params.values.get(4) {
            for (channel, value) in color.iter().enumerate() {
                let at = 16 + channel * 4;
                out[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
    }

    fn is_identity(&self, params: &EffectParams) -> bool {
        params.f32_at(0) <= 0.0
    }

    /// Reads only the pixel itself.
    fn support(&self, _params: &EffectParams) -> f32 {
        0.0
    }
}
