//! `ChromaticAberration` — radial RGB channel separation through the linear
//! sampler.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `ChromaticAberration` parameters.
pub const CHROMATIC_ABERRATION_PARAMS: &[EffectParamSpec] =
    &[
        EffectParamSpec::new("offset", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4)
            .pixel(),
    ];

const CHROMATIC_ABERRATION_PASSES: &[EffectPassSpec] =
    &[EffectPassSpec::new("chromatic-aberration")];

/// The `ChromaticAberration` effect.
pub struct ChromaticAberration;

/// Singleton instance of [`ChromaticAberration`].
pub const CHROMATIC_ABERRATION: ChromaticAberration = ChromaticAberration;

impl Effect for ChromaticAberration {
    fn type_name(&self) -> &str {
        "ChromaticAberration"
    }

    fn display_name(&self) -> &'static str {
        "Chromatic Aberration"
    }

    fn params(&self) -> &[EffectParamSpec] {
        CHROMATIC_ABERRATION_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        CHROMATIC_ABERRATION_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::chromatic_aberration())
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
    }

    fn support(&self, params: &EffectParams) -> f32 {
        params.f32_at(0).max(0.0)
    }
}
