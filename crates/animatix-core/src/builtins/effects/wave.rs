//! `Wave` — sinusoidal directional or radial UV ripple displacement.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

const DEFAULT_CENTER: [f32; 2] = [0.5, 0.5];

/// `Wave` parameters.
///
/// `amplitude` and `wavelength` are in scene pixels. `phase` is in radians,
/// and `angle_deg` sets the wave direction in degrees when `radial` is `false`.
/// When `radial` is `true`, ripples emanate outward from `center` (normalized
/// UV). Zero `amplitude` is the identity, so an unauthored stage contributes
/// nothing.
pub const WAVE_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("amplitude", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4)
        .pixel(),
    EffectParamSpec::new("wavelength", EffectParamKind::F32, EffectParamValue::F32(40.0), 4, 4)
        .pixel(),
    EffectParamSpec::new("phase", EffectParamKind::F32, EffectParamValue::F32(0.0), 8, 4),
    EffectParamSpec::new("angle_deg", EffectParamKind::F32, EffectParamValue::F32(0.0), 12, 4),
    EffectParamSpec::new("radial", EffectParamKind::Bool, EffectParamValue::Bool(false), 16, 4),
    // vec2 lands on an 8-byte boundary (offset 20..24 is implicit struct padding).
    EffectParamSpec::new(
        "center",
        EffectParamKind::Vec2,
        EffectParamValue::Vec2(DEFAULT_CENTER),
        24,
        8,
    ),
];

const WAVE_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("wave")];

/// The `Wave` effect.
pub struct Wave;

/// Singleton instance of [`Wave`].
pub const WAVE: Wave = Wave;

impl Effect for Wave {
    fn type_name(&self) -> &str {
        "Wave"
    }

    fn params(&self) -> &[EffectParamSpec] {
        WAVE_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        WAVE_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::wave())
    }

    fn scene_point_param(&self) -> Option<&'static str> {
        Some("center")
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
        out[4..8].copy_from_slice(&params.f32_at(1).to_le_bytes());
        out[8..12].copy_from_slice(&params.f32_at(2).to_le_bytes());
        out[12..16].copy_from_slice(&params.f32_at(3).to_le_bytes());
        // Bools marshal as u32 (§4.4).
        let radial = u32::from(matches!(params.values.get(4), Some(EffectParamValue::Bool(true))));
        out[16..20].copy_from_slice(&radial.to_le_bytes());
        let center = match params.values.get(5) {
            Some(EffectParamValue::Vec2(center)) => *center,
            _ => DEFAULT_CENTER,
        };
        out[24..28].copy_from_slice(&center[0].to_le_bytes());
        out[28..32].copy_from_slice(&center[1].to_le_bytes());
    }

    fn is_identity(&self, params: &EffectParams) -> bool {
        params.f32_at(0).abs() <= 0.0
    }

    /// Displaces samples by up to `|amplitude|` scene pixels.
    fn support(&self, params: &EffectParams) -> f32 {
        params.f32_at(0).abs().ceil()
    }
}
