//! `Pixelate` — mosaic pixelation with smooth morphing into organic Voronoi
//! cellular grains, optional dark cell borders, and per-cell dye chroma jitter.
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`.

use crate::effect::{
    Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams, EffectPassSpec,
};

/// `Pixelate` parameters.
///
/// - `size`: cell size in scene pixels (scaled by raster scale via `.pixel()`;
///   values `<= 1.0` act as passthrough). Identity `0.0`.
/// - `organic`: `0.0` for a crisp square digital mosaic; `0.0..=1.0` smoothly
///   morphs into jittered 3×3 Voronoi cellular film/halide grains.
/// - `grid_opacity`: `0.0..=1.0` darkness of cell boundary lines.
/// - `grid_width`: relative line thickness in cell units (defaults to `0.06`
///   in the shader when `<= 0.0` while `grid_opacity > 0.0`).
/// - `chroma_jitter`: `0.0..=1.0` subtle per-cell CMY/RGB dye tint variation.
/// - `seed`: hash seed for Voronoi jitter and dye variation.
pub const PIXELATE_PARAMS: &[EffectParamSpec] = &[
    EffectParamSpec::new("size", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4).pixel(),
    EffectParamSpec::new("organic", EffectParamKind::F32, EffectParamValue::F32(0.0), 4, 4),
    EffectParamSpec::new("grid_opacity", EffectParamKind::F32, EffectParamValue::F32(0.0), 8, 4),
    EffectParamSpec::new("grid_width", EffectParamKind::F32, EffectParamValue::F32(0.0), 12, 4),
    EffectParamSpec::new("chroma_jitter", EffectParamKind::F32, EffectParamValue::F32(0.0), 16, 4),
    EffectParamSpec::new("seed", EffectParamKind::F32, EffectParamValue::F32(0.0), 20, 4),
];

const PIXELATE_PASSES: &[EffectPassSpec] = &[EffectPassSpec::new("pixelate")];

/// The `Pixelate` effect.
pub struct Pixelate;

/// Singleton instance of [`Pixelate`].
pub const PIXELATE: Pixelate = Pixelate;

impl Effect for Pixelate {
    fn type_name(&self) -> &str {
        "Pixelate"
    }

    fn params(&self) -> &[EffectParamSpec] {
        PIXELATE_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        PIXELATE_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::pixelate())
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
        out[4..8].copy_from_slice(&params.f32_at(1).to_le_bytes());
        out[8..12].copy_from_slice(&params.f32_at(2).to_le_bytes());
        out[12..16].copy_from_slice(&params.f32_at(3).to_le_bytes());
        out[16..20].copy_from_slice(&params.f32_at(4).to_le_bytes());
        out[20..24].copy_from_slice(&params.f32_at(5).to_le_bytes());
    }

    fn is_identity(&self, params: &EffectParams) -> bool {
        params.f32_at(0) <= 1.0
    }

    /// Cell sampling can reach up to one cell width from the shaded pixel.
    fn support(&self, params: &EffectParams) -> f32 {
        params.f32_at(0).max(0.0)
    }
}
