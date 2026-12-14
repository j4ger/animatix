//! `Atmosphere` — single-pass radial ambient spotlight, editorial vignette,
//! and subtle midtone-weighted film grain.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

const DEFAULT_CENTER: [f32; 2] = [0.5, 0.42];

/// `Atmosphere` parameters (64-byte std140 layout).
pub const ATMOSPHERE_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("glow_amount", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4),
    EffectParamSpec::new("glow_radius", EffectParamKind::F32, EffectParamValue::F32(0.75), 4, 4),
    EffectParamSpec::new("vignette_amount", EffectParamKind::F32, EffectParamValue::F32(0.0), 8, 4),
    EffectParamSpec::new(
        "vignette_radius",
        EffectParamKind::F32,
        EffectParamValue::F32(0.75),
        12,
        4,
    ),
    EffectParamSpec::new(
        "glow_color",
        EffectParamKind::Vec4,
        EffectParamValue::Vec4([0.38, 0.78, 1.0, 1.0]),
        16,
        16,
    ),
    EffectParamSpec::new(
        "vignette_color",
        EffectParamKind::Vec4,
        EffectParamValue::Vec4([0.02, 0.03, 0.06, 1.0]),
        32,
        16,
    ),
    EffectParamSpec::new(
        "center",
        EffectParamKind::Vec2,
        EffectParamValue::Vec2(DEFAULT_CENTER),
        48,
        8,
    ),
    EffectParamSpec::new("grain_amount", EffectParamKind::F32, EffectParamValue::F32(0.0), 56, 4),
    EffectParamSpec::new("seed", EffectParamKind::F32, EffectParamValue::F32(0.0), 60, 4),
];

const ATMOSPHERE_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("atmosphere")];

/// The `Atmosphere` effect.
pub struct Atmosphere;

/// Singleton instance of [`Atmosphere`].
pub const ATMOSPHERE: Atmosphere = Atmosphere;

impl Effect for Atmosphere {
    fn type_name(&self) -> &str {
        "Atmosphere"
    }

    fn params(&self) -> &[EffectParamSpec] {
        ATMOSPHERE_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        ATMOSPHERE_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::atmosphere())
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
        if let Some(EffectParamValue::Vec4(c)) = params.values.get(5) {
            for (i, ch) in c.iter().enumerate() {
                out[32 + i * 4..36 + i * 4].copy_from_slice(&ch.to_le_bytes());
            }
        }
        let center = match params.values.get(6) {
            Some(EffectParamValue::Vec2(v)) => *v,
            _ => DEFAULT_CENTER,
        };
        out[48..52].copy_from_slice(&center[0].to_le_bytes());
        out[52..56].copy_from_slice(&center[1].to_le_bytes());
        out[56..60].copy_from_slice(&params.f32_at(7).to_le_bytes());
        out[60..64].copy_from_slice(&params.f32_at(8).to_le_bytes());
    }

    fn support(&self, _params: &EffectParams) -> f32 {
        0.0
    }
}
