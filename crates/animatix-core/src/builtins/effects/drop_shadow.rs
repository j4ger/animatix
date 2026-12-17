//! `DropShadow` — offsets a copy of the silhouette behind the content.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.
//!
//! `softness` spreads the silhouette over a disc of taps. `softness: 0` is the
//! original hard shadow, unchanged down to the bit: the radius-zero case keeps
//! its own single-sample branch rather than relying on an average of identical
//! taps happening to round back to the same value.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `DropShadow` parameters.
///
/// `offset` shifts the shadow copy in scene pixels (positive x right,
/// positive y down). `softness` spreads that copy over a disc of the given
/// radius, which is what makes a shadow read as cast rather than pasted.
/// `color` carries the shadow colour *and* its strength in the alpha channel.
/// A zero offset is the identity, so an unauthored stage contributes nothing.
pub const DROP_SHADOW_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("offset", EffectParamKind::Vec2, EffectParamValue::Vec2([0.0, 0.0]), 0, 8)
        .pixel(),
    // Spread of the silhouette in scene px. Lands in the word the layout used
    // to pad, so `color` keeps its own 16-byte line.
    EffectParamSpec::new("softness", EffectParamKind::F32, EffectParamValue::F32(0.0), 8, 4)
        .pixel(),
    // vec4 lands on its own 16-byte line per the host packing rule.
    EffectParamSpec::new(
        "color",
        EffectParamKind::Vec4,
        EffectParamValue::Vec4([0.0, 0.0, 0.0, 1.0]),
        16,
        16,
    ),
];

const DROP_SHADOW_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("drop-shadow")];

/// The `DropShadow` effect.
pub struct DropShadow;

/// Singleton instance of [`DropShadow`].
pub const DROP_SHADOW: DropShadow = DropShadow;

impl Effect for DropShadow {
    fn type_name(&self) -> &str {
        "DropShadow"
    }

    fn params(&self) -> &[EffectParamSpec] {
        DROP_SHADOW_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        DROP_SHADOW_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::drop_shadow())
    }

    fn is_translation_invariant(&self) -> bool {
        true
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        if let Some(EffectParamValue::Vec2(offset)) = params.values.first() {
            out[0..4].copy_from_slice(&offset[0].to_le_bytes());
            out[4..8].copy_from_slice(&offset[1].to_le_bytes());
        }
        if let Some(EffectParamValue::F32(softness)) = params.values.get(1) {
            out[8..12].copy_from_slice(&softness.to_le_bytes());
        }
        if let Some(EffectParamValue::Vec4(color)) = params.values.get(2) {
            for (channel, value) in color.iter().enumerate() {
                let at = 16 + channel * 4;
                out[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
    }

    /// The shadow samples the silhouette at a fixed offset, spread by
    /// `softness`, so the region has to grow by both.
    fn support(&self, params: &EffectParams) -> f32 {
        let offset = match params.values.first() {
            Some(EffectParamValue::Vec2(offset)) => {
                (offset[0] * offset[0] + offset[1] * offset[1]).sqrt()
            },
            _ => 0.0,
        };
        let softness = match params.values.get(1) {
            Some(EffectParamValue::F32(softness)) => softness.max(0.0),
            _ => 0.0,
        };
        offset + softness
    }
}
