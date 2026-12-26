//! `Pattern` — crisp, resolution-independent, `fwidth()`-antialiased canvas
//! backdrop patterns (`dot_grid`, `blueprint_grid`, `cross_grid`).
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

const DEFAULT_COLOR: [f32; 4] = [0.78, 0.84, 0.92, 1.0];
const DEFAULT_SPACING: f32 = 32.0;
const MIN_SPACING: f32 = 16.0;
const DEFAULT_SIZE: f32 = 1.25;
const MIN_SIZE: f32 = 0.25;
const MAX_SIZE: f32 = 16.0;
const DEFAULT_MAJOR_EVERY: f32 = 4.0;
const MIN_MAJOR_EVERY: f32 = 2.0;
const MAX_KIND: u32 = 2;

/// Authored bare-enum variants for [`Pattern`] `kind` (`0..=2`).
pub const PATTERN_KINDS: &[&str] = &["dot_grid", "blueprint_grid", "cross_grid"];

/// `Pattern` parameters (48-byte std140 layout).
///
/// - `kind`: pattern style (`dot_grid`, `blueprint_grid`, `cross_grid`; legacy
///   integer indices `0..=2` remain accepted). Clamped to `0..=2` when packed.
/// - `spacing`: grid cell size in scene pixels (default `32.0`, clamped
///   `>= 16.0` to prevent moiré shimmer). Marked `.pixel()` so lower-res
///   renders scale spacing consistently.
/// - `size`: dot radius or line thickness in scene pixels (default `1.25`,
///   clamped to `0.25..=16.0`). Marked `.pixel()`.
/// - `opacity`: subtle blend alpha (identity `0.0`, clamped `0.0..=1.0`).
/// - `color`: pattern RGBA color (defaults to a neutral light grey).
/// - `major_every`: major grid interval for `blueprint_grid` (default `4.0`,
///   clamped `>= 2.0`).
pub const PATTERN_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("kind", EffectParamKind::U32, EffectParamValue::U32(0), 0, 4)
        .with_enum(PATTERN_KINDS),
    EffectParamSpec::new(
        "spacing",
        EffectParamKind::F32,
        EffectParamValue::F32(DEFAULT_SPACING),
        4,
        4,
    )
    .pixel(),
    EffectParamSpec::new("size", EffectParamKind::F32, EffectParamValue::F32(DEFAULT_SIZE), 8, 4)
        .pixel(),
    EffectParamSpec::new("opacity", EffectParamKind::F32, EffectParamValue::F32(0.0), 12, 4),
    EffectParamSpec::new(
        "color",
        EffectParamKind::Vec4,
        EffectParamValue::Vec4(DEFAULT_COLOR),
        16,
        16,
    ),
    EffectParamSpec::new(
        "major_every",
        EffectParamKind::F32,
        EffectParamValue::F32(DEFAULT_MAJOR_EVERY),
        32,
        4,
    ),
];

const PATTERN_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("pattern")];

/// The `Pattern` effect.
pub struct Pattern;

/// Singleton instance of [`Pattern`].
pub const PATTERN: Pattern = Pattern;

impl Effect for Pattern {
    fn type_name(&self) -> &str {
        "Pattern"
    }

    fn params(&self) -> &[EffectParamSpec] {
        PATTERN_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        PATTERN_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::pattern())
    }

    fn premultiplied_fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::pattern_premul())
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        let kind = match params.values.first() {
            Some(EffectParamValue::U32(v)) => (*v).min(MAX_KIND),
            Some(EffectParamValue::F32(v)) => (v.max(0.0) as u32).min(MAX_KIND),
            _ => 0,
        };
        let spacing = match params.values.get(1) {
            Some(_) => params.f32_at(1).max(MIN_SPACING),
            None => DEFAULT_SPACING,
        };
        let size = match params.values.get(2) {
            Some(_) => {
                let raw = params.f32_at(2);
                if raw.is_finite() {
                    raw.clamp(MIN_SIZE, MAX_SIZE)
                } else {
                    DEFAULT_SIZE
                }
            },
            None => DEFAULT_SIZE,
        };
        let opacity = params.f32_at(3).clamp(0.0, 1.0);
        let color = match params.values.get(4) {
            Some(EffectParamValue::Vec4(c)) => *c,
            _ => DEFAULT_COLOR,
        };
        let major_every = match params.values.get(5) {
            Some(_) => params.f32_at(5).max(MIN_MAJOR_EVERY),
            None => DEFAULT_MAJOR_EVERY,
        };

        out[0..4].copy_from_slice(&kind.to_le_bytes());
        out[4..8].copy_from_slice(&spacing.to_le_bytes());
        out[8..12].copy_from_slice(&size.to_le_bytes());
        out[12..16].copy_from_slice(&opacity.to_le_bytes());
        for (i, ch) in color.iter().enumerate() {
            let at = 16 + i * 4;
            out[at..at + 4].copy_from_slice(&ch.to_le_bytes());
        }
        out[32..36].copy_from_slice(&major_every.to_le_bytes());
    }

    fn is_identity(&self, params: &EffectParams) -> bool {
        let opacity = params.f32_at(3);
        let color_alpha = match params.values.get(4) {
            Some(EffectParamValue::Vec4(c)) => c[3],
            _ => DEFAULT_COLOR[3],
        };
        !opacity.is_finite() || opacity <= 0.0 || !color_alpha.is_finite() || color_alpha <= 0.0
    }

    /// Reads only the pixel itself.
    fn support(&self, _params: &EffectParams) -> f32 {
        0.0
    }
}
