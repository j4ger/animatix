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
@group(0) @binding(2) var<uniform> params: AtmosphereParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;

fn atmosphere_hash(p: vec2<f32>, seed: f32) -> f32 {
    let q = fract(vec3<f32>(p.xyx + seed * 17.31) * vec3<f32>(0.1031, 0.1030, 0.0973));
    let r = q + dot(q, q.yzx + 33.33);
    return fract((r.x + r.y) * r.z);
}

@fragment
fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<u32>(position.xy);
    let texel = textureLoad(src, vec2<i32>(coord), 0);
    let size = ctx.tex_size;

    let glow_amt = clamp(params.glow_amount, 0.0, 2.0);
    let vig_amt = clamp(params.vignette_amount, 0.0, 1.0);
    let grain_amt = clamp(params.grain_amount, 0.0, 0.5);
    if (glow_amt <= 0.0 && vig_amt <= 0.0 && grain_amt <= 0.0) {
        return texel;
    }

    let center = vec2<f32>(size) * params.center;
    let inv_min = 1.0 / max(min(f32(size.x), f32(size.y)), 1.0);
    let dist = length((vec2<f32>(coord) - center) * inv_min);

    var rgb = texel.rgb;

    if (glow_amt > 0.0) {
        let r = max(params.glow_radius, 0.001);
        let falloff = exp(-(dist * dist) / (r * r));
        let glow = params.glow_color.rgb * (glow_amt * params.glow_color.a * falloff);
        // Screen-like soft additive lift that avoids harsh clipping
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

    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), texel.a);
}
