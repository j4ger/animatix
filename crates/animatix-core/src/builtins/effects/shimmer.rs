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

#[cfg(target_arch = "wasm32")]
pub(crate) const SHIMMER_WGSL: &str = "";
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const SHIMMER_WGSL: &str = concat!(
    include_str!("effect_context.wgsl"),
    r#"
struct ShimmerParams {
    amount: f32,
    position: f32,
    width: f32,
    angle_deg: f32,
    color: vec4<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> params: ShimmerParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;
@group(0) @binding(4) var samp: sampler;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let coord = vec2<u32>(gid.x, gid.y);
    let size = ctx.tex_size;

    if (coord.x >= size.x || coord.y >= size.y) {
        return;
    }

    let texel = textureLoad(src, vec2<i32>(coord), 0);
    let amt = clamp(params.amount, 0.0, 2.0);
    if (amt <= 0.0 || texel.a <= 0.0) {
        textureStore(dst, coord, texel);
        return;
    }

    let fsize = max(vec2<f32>(size), vec2<f32>(1.0));
    let uv = (vec2<f32>(coord) + 0.5) / fsize;
    let rad = params.angle_deg * 0.01745329252;
    let dir = vec2<f32>(cos(rad), sin(rad));
    let proj = dot(uv - vec2<f32>(0.5), dir) + 0.5;

    let half_w = max(params.width, 0.005);
    let d = abs(proj - params.position) / half_w;
    let band = exp(-d * d * 2.5) * smoothstep(1.8, 0.0, d);
    let lift = params.color.rgb * (amt * params.color.a * band);
    let rgb = clamp(texel.rgb + lift * (vec3<f32>(1.0) - texel.rgb * 0.35), vec3<f32>(0.0), vec3<f32>(1.0));

    textureStore(dst, coord, vec4<f32>(rgb, texel.a));
}
"#
);

const SHIMMER_PASSES: &[EffectPassSpec] =
    &[EffectPassSpec::new("shimmer", SHIMMER_WGSL, "main")];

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
