//! `LensDistortion` — barrel/pincushion UV warp.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `LensDistortion` parameters.
///
/// `amount` is the corner displacement in scene pixels: positive pulls the
/// sampled coordinate toward the centre (pincushion), negative pushes it
/// outward (barrel). Identity `0` leaves the frame untouched.
pub const LENS_DISTORTION_PARAMS: &[EffectParamSpec] =
    &[
        EffectParamSpec::new("amount", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4)
            .pixel(),
    ];

const LENS_DISTORTION_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("lens-distortion")];

/// The `LensDistortion` effect.
pub struct LensDistortion;

/// Singleton instance of [`LensDistortion`].
pub const LENS_DISTORTION: LensDistortion = LensDistortion;

impl Effect for LensDistortion {
    fn type_name(&self) -> &str {
        "LensDistortion"
    }

    fn params(&self) -> &[EffectParamSpec] {
        LENS_DISTORTION_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        LENS_DISTORTION_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::lens_distortion())
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
    }

    /// Displaces samples; `amount` is the radial corner displacement in scene
    /// pixels, so the support is exactly `|amount|`.
    fn support(&self, params: &EffectParams) -> f32 {
        params.f32_at(0).abs()
    }
}
