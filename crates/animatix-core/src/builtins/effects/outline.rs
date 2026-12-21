//! `Outline` — outer silhouette outline and optional soft glow.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `Outline` parameters.
///
/// `width` is the crisp outline thickness in scene pixels; `softness` extends
/// the falloff outward as a smooth glow. `color` sets the outline colour and
/// `opacity` scales its strength. Zero `width` and `softness` (or zero
/// `opacity`) is the identity, so an unauthored stage contributes nothing.
pub const OUTLINE_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("width", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4).pixel(),
    EffectParamSpec::new("softness", EffectParamKind::F32, EffectParamValue::F32(0.0), 4, 4)
        .pixel(),
    EffectParamSpec::new("opacity", EffectParamKind::F32, EffectParamValue::F32(1.0), 8, 4),
    // vec4 lands on its own 16-byte line per the host packing rule.
    EffectParamSpec::new(
        "color",
        EffectParamKind::Vec4,
        EffectParamValue::Vec4([1.0, 1.0, 1.0, 1.0]),
        16,
        16,
    ),
];

const OUTLINE_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("outline")];

/// The `Outline` effect.
pub struct Outline;

/// Singleton instance of [`Outline`].
pub const OUTLINE: Outline = Outline;

impl Effect for Outline {
    fn type_name(&self) -> &str {
        "Outline"
    }

    fn params(&self) -> &[EffectParamSpec] {
        OUTLINE_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        OUTLINE_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::outline())
    }

    fn is_translation_invariant(&self) -> bool {
        true
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
        out[4..8].copy_from_slice(&params.f32_at(1).to_le_bytes());
        out[8..12].copy_from_slice(&params.f32_at(2).to_le_bytes());
        if let Some(EffectParamValue::Vec4(color)) = params.values.get(3) {
            for (channel, value) in color.iter().enumerate() {
                let at = 16 + channel * 4;
                out[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
    }

    fn is_identity(&self, params: &EffectParams) -> bool {
        (params.f32_at(0) <= 0.0 && params.f32_at(1) <= 0.0) || params.f32_at(2) <= 0.0
    }

    /// Samples a circular neighbourhood up to `width + softness` scene pixels.
    fn support(&self, params: &EffectParams) -> f32 {
        let width = params.f32_at(0).max(0.0);
        let softness = params.f32_at(1).max(0.0);
        if width <= 0.0 && softness <= 0.0 {
            0.0
        } else {
            (width + softness).ceil()
        }
    }
}
