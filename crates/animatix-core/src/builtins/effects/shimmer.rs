//! `Shimmer` — diagonal specular light sweep masked to non-transparent pixels.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `Shimmer` parameters (32-byte std140 layout).
pub const SHIMMER_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("amount", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4),
    EffectParamSpec::new("position", EffectParamKind::F32, EffectParamValue::F32(0.5), 4, 4),
    EffectParamSpec::new("width", EffectParamKind::F32, EffectParamValue::F32(0.18), 8, 4),
    EffectParamSpec::new("angle_deg", EffectParamKind::F32, EffectParamValue::F32(28.0), 12, 4),
    EffectParamSpec::new(
        "color",
        EffectParamKind::Vec4,
        EffectParamValue::Vec4([1.0, 1.0, 1.0, 1.0]),
        16,
        16,
    ),
];

const SHIMMER_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("shimmer")];

/// The `Shimmer` effect.
pub struct Shimmer;

/// Singleton instance of [`Shimmer`].
pub const SHIMMER: Shimmer = Shimmer;

impl Effect for Shimmer {
    fn type_name(&self) -> &str {
        "Shimmer"
    }

    fn params(&self) -> &[EffectParamSpec] {
        SHIMMER_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        SHIMMER_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::shimmer())
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
        out[4..8].copy_from_slice(&params.f32_at(1).to_le_bytes());
        out[8..12].copy_from_slice(&params.f32_at(2).to_le_bytes());
        out[12..16].copy_from_slice(&params.f32_at(3).to_le_bytes());
        if let Some(EffectParamValue::Vec4(c)) = params.values.get(4) {
            for (i, ch) in c.iter().enumerate() {
                out[16 + i * 4..20 + i * 4].copy_from_slice(&ch.to_le_bytes());
            }
        }
    }

    fn support(&self, _params: &EffectParams) -> f32 {
        0.0
    }
}
