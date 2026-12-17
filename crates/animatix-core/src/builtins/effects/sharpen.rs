//! `Sharpen` — unsharp mask: adds the local high-frequency residual back.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `Sharpen` parameters.
///
/// `radius` is the box-blur radius in texels for the local-average term;
/// `amount` is how much of the residual (pixel − local average) is added back.
pub const SHARPEN_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("amount", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4),
    EffectParamSpec::new("radius", EffectParamKind::F32, EffectParamValue::F32(0.0), 4, 4).pixel(),
];

/// Kernel radii beyond this are clamped: a (2·32+1)² box kernel is already far
/// past anything sharpening means, and unbounded loops stall the GPU.
const MAX_KERNEL_RADIUS: i32 = 32;

const SHARPEN_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("sharpen")];

/// The `Sharpen` effect.
pub struct Sharpen;

/// Singleton instance of [`Sharpen`].
pub const SHARPEN: Sharpen = Sharpen;

impl Effect for Sharpen {
    fn type_name(&self) -> &str {
        "Sharpen"
    }

    fn params(&self) -> &[EffectParamSpec] {
        SHARPEN_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        SHARPEN_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::sharpen())
    }

    fn is_translation_invariant(&self) -> bool {
        true
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
        out[4..8].copy_from_slice(&params.f32_at(1).to_le_bytes());
    }

    /// Reads a ±radius box around the pixel.
    fn support(&self, params: &EffectParams) -> f32 {
        params.f32_at(1).clamp(0.0, MAX_KERNEL_RADIUS as f32)
    }
}
