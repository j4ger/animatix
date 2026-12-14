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

#[cfg(target_arch = "wasm32")]
pub(crate) const ATMOSPHERE_WGSL: &str = "";
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const ATMOSPHERE_WGSL: &str = concat!(
    include_str!("effect_context.wgsl"),
    r#"
struct AtmosphereParams {
    glow_amount: f32,
    glow_radius: f32,
    vignette_amount: f32,
    vignette_radius: f32,
    glow_color: vec4<f32>,
    vignette_color: vec4<f32>,
    center: vec2<f32>,
    grain_amount: f32,
    seed: f32,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> params: AtmosphereParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;
@group(0) @binding(4) var samp: sampler;

fn atmosphere_hash(p: vec2<f32>, seed: f32) -> f32 {
    let q = fract(vec3<f32>(p.xyx + seed * 17.31) * vec3<f32>(0.1031, 0.1030, 0.0973));
    let r = q + dot(q, q.yzx + 33.33);
    return fract((r.x + r.y) * r.z);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let coord = vec2<u32>(gid.x, gid.y);
    let size = ctx.tex_size;

    if (coord.x >= size.x || coord.y >= size.y) {
        return;
    }

    let texel = textureLoad(src, vec2<i32>(coord), 0);

    let glow_amt = clamp(params.glow_amount, 0.0, 2.0);
    let vig_amt = clamp(params.vignette_amount, 0.0, 1.0);
    let grain_amt = clamp(params.grain_amount, 0.0, 0.5);
    if (glow_amt <= 0.0 && vig_amt <= 0.0 && grain_amt <= 0.0) {
        textureStore(dst, coord, texel);
        return;
    }

    let center = vec2<f32>(size) * params.center;
    let inv_min = 1.0 / max(min(f32(size.x), f32(size.y)), 1.0);
    let dist = length((vec2<f32>(coord) - center) * inv_min);

    var rgb = texel.rgb;

    if (glow_amt > 0.0) {
        let r = max(params.glow_radius, 0.001);
        let falloff = exp(-(dist * dist) / (r * r));
        let glow = params.glow_color.rgb * (glow_amt * params.glow_color.a * falloff);
        rgb = rgb + glow * (vec3<f32>(1.0) - rgb * 0.5);
    }

    if (vig_amt > 0.0) {
        let inner = max(params.vignette_radius, 0.0);
        let outer = inner + 0.55;
        let t = smoothstep(inner, outer, dist);
        rgb = mix(rgb, params.vignette_color.rgb, vig_amt * t);
    }

    if (grain_amt > 0.0) {
        let n = atmosphere_hash(vec2<f32>(coord), params.seed) - 0.5;
        let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let midtone_mask = 1.0 - abs(luma * 2.0 - 1.0) * 0.5;
        rgb = rgb + vec3<f32>(n * grain_amt * midtone_mask);
    }

    textureStore(dst, coord, vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), texel.a));
}
"#
);

const ATMOSPHERE_PASSES: &[EffectPassSpec] =
    &[EffectPassSpec::new("atmosphere", ATMOSPHERE_WGSL, "main")];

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
