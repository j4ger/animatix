//! `Edge` — Sobel gradient magnitude, for sketch and outline styles.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `Edge` parameters.
///
/// `amount` blends the edge magnitude over the original; `threshold` drops
/// magnitudes below it (in the normalised `0..1` range the kernel produces).
/// Both are identity at `0`, so an unauthored stage skips.
pub const EDGE_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("amount", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4),
    EffectParamSpec::new("threshold", EffectParamKind::F32, EffectParamValue::F32(0.0), 4, 4),
];

const EDGE_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("edge")];

/// The `Edge` effect.
pub struct Edge;

/// Singleton instance of [`Edge`].
pub const EDGE: Edge = Edge;

impl Effect for Edge {
    fn type_name(&self) -> &str {
        "Edge"
    }

    fn params(&self) -> &[EffectParamSpec] {
        EDGE_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        EDGE_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::edge())
    }

    fn is_translation_invariant(&self) -> bool {
        true
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
        out[4..8].copy_from_slice(&params.f32_at(1).to_le_bytes());
    }

    /// The 3×3 Sobel kernel reads one texel outside the pixel.
    fn support(&self, _params: &EffectParams) -> f32 {
        1.0
    }
}
