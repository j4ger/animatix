//! `Bloom` — add the chain's current state back onto the pre-chain original.
//!
//! This is the first consumer of the ABI v2 second input (§4.2 binding 5): a
//! pass that reads *two* textures. The chain has always handed a pass only the
//! running result, so a glow could replace the frame or blur it, but never
//! brighten the frame with it.
//!
//! Bloom is therefore a *composite*, not a whole effect. Its identity is
//! `intensity: 0` (with `keep` at 1), so a bare `Bloom` contributes nothing and
//! is skipped. A positive `intensity` adds the pre-chain original back onto the
//! running result — an exposure lift when Bloom runs alone — and `Blur` followed
//! by `Bloom` is the glow: the blurred copy is added over the untouched frame.
//! `threshold` gates that addition by the running result's luma: at its identity
//! 0 the gate is off and the historical bloom behaviour is unchanged; above 0
//! only pixels brighter than the threshold receive the added light.
//!
//! ```amx
//! stage: Filter, bounds: (0, 0, 1280, 720) {
//!   blur: Blur, radius: 14
//!   glow: Bloom, intensity: 0.8, threshold: 0.55
//!   // …the scene's own actors, which the chain above lights
//! }
//! ```

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `Bloom` parameters.
pub const BLOOM_PARAMS: &[EffectParamSpec] = &[
    // Identity 0 contributes nothing. Above 0 it adds the pre-chain original
    // back onto the running result: an exposure lift on its own, and a glow
    // after a blur.
    EffectParamSpec::new("intensity", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4),
    // How much of the un-blurred frame to keep underneath the glow. At 0 the
    // pass is a plain blurred copy of the scene; at 1 the glow sits on the
    // original, which is the point.
    EffectParamSpec::new("keep", EffectParamKind::F32, EffectParamValue::F32(1.0), 4, 4),
    // Luma below which the running result receives no added light. 0 disables
    // the gate entirely, preserving the historical bloom behaviour; luma is
    // 0..1, so the useful range is 0..1.
    EffectParamSpec::new("threshold", EffectParamKind::F32, EffectParamValue::F32(0.0), 8, 4),
];

const BLOOM_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("bloom")];

/// The `Bloom` effect.
pub struct Bloom;

/// Singleton instance of [`Bloom`].
pub const BLOOM: Bloom = Bloom;

impl Effect for Bloom {
    fn type_name(&self) -> &str {
        "Bloom"
    }

    fn display_name(&self) -> &str {
        "Bloom"
    }

    fn params(&self) -> &[EffectParamSpec] {
        BLOOM_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        BLOOM_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::bloom())
    }

    fn premultiplied_fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::bloom_premul())
    }

    fn needs_original(&self) -> bool {
        true
    }

    fn is_translation_invariant(&self) -> bool {
        true
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
        out[4..8].copy_from_slice(&params.f32_at(1).to_le_bytes());
        out[8..12].copy_from_slice(&params.f32_at(2).to_le_bytes());
    }

    /// Reads one texel from each of two textures — no neighbourhood, so a
    /// region-scoped scope needs no padding.
    fn support(&self, _params: &EffectParams) -> f32 {
        0.0
    }
}
