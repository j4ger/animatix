//! `Vignette` — darkens (or tints) the frame toward its edges.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

const DEFAULT_CENTER: [f32; 2] = [0.5, 0.5];

/// `Vignette` parameters.
///
/// `center` is a pair of fractions of the effect texture's width and height,
/// measured from the top left. `radius` and `softness` are fractions of the
/// shorter side: `radius` starts the falloff and `softness` extends it outward.
pub const VIGNETTE_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("amount", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4),
    EffectParamSpec::new("radius", EffectParamKind::F32, EffectParamValue::F32(0.9), 4, 4),
    EffectParamSpec::new("softness", EffectParamKind::F32, EffectParamValue::F32(0.6), 8, 4),
    // vec4 lands on its own 16-byte line per the host packing rule.
    EffectParamSpec::new(
        "color",
        EffectParamKind::Vec4,
        EffectParamValue::Vec4([0.0, 0.0, 0.0, 1.0]),
        16,
        16,
    ),
    EffectParamSpec::new(
        "center",
        EffectParamKind::Vec2,
        EffectParamValue::Vec2(DEFAULT_CENTER),
        32,
        8,
    ),
];

const VIGNETTE_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("vignette")];

/// The `Vignette` effect.
pub struct Vignette;

/// Singleton instance of [`Vignette`].
pub const VIGNETTE: Vignette = Vignette;

impl Effect for Vignette {
    fn type_name(&self) -> &str {
        "Vignette"
    }

    fn params(&self) -> &[EffectParamSpec] {
        VIGNETTE_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        VIGNETTE_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::vignette())
    }

    fn scene_point_param(&self) -> Option<&'static str> {
        Some("center")
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
        out[4..8].copy_from_slice(&params.f32_at(1).to_le_bytes());
        out[8..12].copy_from_slice(&params.f32_at(2).to_le_bytes());
        if let Some(EffectParamValue::Vec4(color)) = params.values.get(3) {
            let base = 16;
            for (i, channel) in color.iter().enumerate() {
                let at = base + i * 4;
                out[at..at + 4].copy_from_slice(&channel.to_le_bytes());
            }
        }
        let center = match params.values.get(4) {
            Some(EffectParamValue::Vec2(center)) => *center,
            _ => DEFAULT_CENTER, // Older packed callers may omit the new parameter.
        };
        out[32..36].copy_from_slice(&center[0].to_le_bytes());
        out[36..40].copy_from_slice(&center[1].to_le_bytes());
    }

    /// Reads only the pixel itself.
    fn support(&self, _params: &EffectParams) -> f32 {
        0.0
    }
}
