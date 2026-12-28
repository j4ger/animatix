//! `Blur` — separable Gaussian blur (horizontal pass, then vertical).
//!
//! This file is the single source for the effect: parameters (name, kind,
//! identity), WGSL passes, `pack`, and `support`. The parser crate derives
//! the author-visible contract from the catalog registration.
//!
//! The old implementation walked every texel out to `±radius` in each pass
//! (O(radius) taps: `glass.amx` animates to radius 44, i.e. 89 taps × 2
//! passes per pixel). It is replaced by a downsample approximation with a
//! *fixed* tap count: a compile-time constant number of bilinear taps is
//! spread across the same `±radius` support by a stride that grows with the
//! radius. Each tap linearly interpolates along the active pass axis after
//! premultiplying source texels, so transparent RGB cannot bleed into visible
//! edges. The stride is floored at one texel, so small and medium radii remain
//! the dense Gaussian the direct blur produced — which keeps the reduced-raster
//! ramp test honest.

use crate::effect::{
    Effect, EffectId, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams,
    EffectPassSpec,
};

/// Canonical effect type name for [`Blur`].
pub const BLUR_EFFECT_ID: &str = "Blur";

/// Construct a typed [`EffectId`] for the built-in [`Blur`] effect.
pub fn blur_effect_id() -> EffectId {
    EffectId::new(BLUR_EFFECT_ID)
}

/// `Blur` parameters.
pub const BLUR_PARAMS: &[EffectParamSpec] =
    &[
        EffectParamSpec::new("radius", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4)
            .pixel(),
    ];

const BLUR_PASSES: &[EffectPassSpec] = &[
    EffectPassSpec::new("blur-horizontal"),
    EffectPassSpec::new("blur-vertical"),
];

/// The `Blur` effect.
pub struct Blur;

/// Singleton instance of [`Blur`].
pub const BLUR: Blur = Blur;

impl Effect for Blur {
    fn type_name(&self) -> &str {
        BLUR_EFFECT_ID
    }

    fn params(&self) -> &[EffectParamSpec] {
        BLUR_PARAMS
    }

    fn passes(&self) -> &[EffectPassSpec] {
        BLUR_PASSES
    }

    fn fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::blur())
    }

    fn premultiplied_fragment_shader(&self) -> Option<&'static str> {
        Some(super::portable::blur_premul())
    }

    fn is_translation_invariant(&self) -> bool {
        true
    }

    fn pack(&self, params: &EffectParams, out: &mut [u8]) {
        out.fill(0);
        out[0..4].copy_from_slice(&params.f32_at(0).to_le_bytes());
    }

    fn support(&self, params: &EffectParams) -> f32 {
        // The taps span ±radius scene pixels (outermost tap sits at the full
        // support, sigma = radius / 3). This is the true scene-pixel reach, so
        // EffectRegion padding and set_raster_scale keep the blur the same
        // size in scene pixels at a reduced raster.
        params.f32_at(0).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use crate::effect::{Effect, EffectParamUnit, EffectParamValue, EffectParams};

    use super::{BLUR, BLUR_PARAMS, BLUR_PASSES};

    fn radius(value: f32) -> EffectParams {
        EffectParams {
            values: vec![EffectParamValue::F32(value)],
        }
    }

    /// `radius < 0.5` is a bit-exact copy, not an average of near-identical
    /// taps. Keep the early-out and its single `textureLoad` in the shader,
    /// and keep `pack` writing the radius where `BlurParams.radius` reads it.
    #[test]
    fn radius_zero_is_exact_passthrough() {
        let w = BLUR.fragment_shader().expect("Blur fragment shader");
        assert!(w.contains("if (params.radius < 0.5)"));
        assert!(w.contains("return textureLoad(src, coord, 0);"));
        assert_eq!(BLUR_PARAMS.len(), 1);
        assert!(BLUR_PARAMS[0].name == "radius");
        let mut out = [0xffu8; 16];
        BLUR.pack(&radius(0.0), &mut out);
        assert_eq!(&out[0..4], &0.0f32.to_le_bytes());
    }

    /// Two separable passes stay within the pass count; the render backend
    /// batches chain passes into its existing submission. Keep the count
    /// comfortably under the render-side `MAX_CHAIN_PASSES` (64) cap; a
    /// downsample/upsample pyramid would multiply that count and is deferred.
    #[test]
    fn pass_count_stays_bounded() {
        assert_eq!(BLUR_PASSES.len(), 2);
        assert!(BLUR_PASSES.len() <= 4);
        assert!(BLUR_PASSES.len() <= 64);
        assert!(BLUR_PASSES[0].label == "blur-horizontal");
        assert!(BLUR_PASSES[1].label == "blur-vertical");
    }

    /// `support()` is the true scene-pixel reach of the blur, and `radius` is
    /// declared in `Pixel` units so `set_raster_scale` halves it with the
    /// raster. Both are what keep the alpha-ramp width stable at half raster.
    #[test]
    fn support_scales_with_radius_and_is_scene_pixels() {
        assert_eq!(BLUR.support(&radius(0.0)), 0.0);
        assert_eq!(BLUR.support(&radius(2.0)), 2.0);
        assert_eq!(BLUR.support(&radius(8.0)), 8.0);
        assert_eq!(BLUR.support(&radius(44.0)), 44.0);
        assert_eq!(BLUR.support(&radius(89.0)), 89.0);
        assert_eq!(BLUR.support(&radius(-3.0)), 0.0);
        assert_eq!(BLUR_PARAMS[0].unit, EffectParamUnit::Pixel);
        assert!(BLUR_PARAMS[0].is_pixel());
    }

    /// The regression guard: the tap loop is bounded by a compile-time
    /// constant, never by `params.radius`. Reintroducing `i <= radius` (or the
    /// old `-radius..=radius` walk) would silently restore the O(radius) blur
    /// that made radius 44 cost 178 texture reads per pixel. `params.radius`
    /// may size the stride, but must never size the loop.
    #[test]
    fn tap_loop_bound_is_a_constant_not_the_radius() {
        let w = BLUR.fragment_shader().expect("Blur fragment shader");
        assert!(w.contains("const HALF_TAPS:"));
        assert!(w.contains("for (var i: i32 = 1; i <= HALF_TAPS; i = i + 1)"));
        assert!(!w.contains("i <= radius"));
        assert!(!w.contains("-radius"));
        assert!(w.contains("let stride = max(1.0,"));
    }
}
