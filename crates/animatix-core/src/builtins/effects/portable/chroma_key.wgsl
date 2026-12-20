struct ChromaKeyParams {
    amount: f32,
    tolerance: f32,
    softness: f32,
    spill: f32,
    key_color: vec4<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: ChromaKeyParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;

fn rgb_to_cbcr(rgb: vec3<f32>) -> vec2<f32> {
    let cb = -0.168736 * rgb.r - 0.331264 * rgb.g + 0.5 * rgb.b;
    let cr = 0.5 * rgb.r - 0.418688 * rgb.g - 0.081312 * rgb.b;
    return vec2<f32>(cb, cr);
}

@fragment
fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(position.xy);
    let texel = textureLoad(src, coord, 0);
    let weight = clamp(params.amount, 0.0, 1.0);
    if (weight <= 0.0 || texel.a <= 0.0) {
        return texel;
    }

    let dist = length(rgb_to_cbcr(texel.rgb) - rgb_to_cbcr(params.key_color.rgb));
    let tol = max(params.tolerance, 0.0);
    let soft = max(params.softness, 1e-4);
    let matte = smoothstep(tol, tol + soft, dist);
    let out_alpha = texel.a * mix(1.0, matte, weight);

    if (out_alpha <= 0.0) {
        return vec4<f32>(0.0);
    }

    let spill_strength = clamp(params.spill, 0.0, 1.0) * weight * (1.0 - smoothstep(tol, tol + soft * 2.0, dist));
    let luma = dot(texel.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let out_rgb = mix(texel.rgb, vec3<f32>(luma), spill_strength);
    return vec4<f32>(out_rgb, out_alpha);
}
