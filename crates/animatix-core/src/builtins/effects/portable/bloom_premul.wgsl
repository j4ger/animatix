struct BloomParams {
    intensity: f32,
    keep: f32,
    threshold: f32,
    _pad0: f32,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: BloomParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;
@group(0) @binding(5) var original: texture_2d<f32>;

fn unpremul(c: vec4<f32>) -> vec4<f32> {
    if (c.a > 0.0) {
        return vec4<f32>(min(c.rgb / c.a, vec3<f32>(1.0)), c.a);
    }
    return vec4<f32>(0.0);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
}

fn filmic_shoulder(x: vec3<f32>) -> vec3<f32> {
    let knee = vec3<f32>(0.76);
    let over = max(x - knee, vec3<f32>(0.0));
    return min(x, knee) + (vec3<f32>(1.0) - knee) * (vec3<f32>(1.0) - exp(-over / 0.42));
}

@fragment
fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(position.xy);
    let base = unpremul(textureLoad(original, coord, 0));
    let glow = unpremul(textureLoad(src, coord, 0));
    let add = clamp(params.intensity, 0.0, 4.0);
    let keep = clamp(params.keep, 0.0, 1.0);
    let threshold = clamp(params.threshold, 0.0, 1.0);
    let base_lin = srgb_to_linear(base.rgb);
    let glow_lin = srgb_to_linear(glow.rgb);
    let luma = dot(glow.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let soft_knee = max(0.22, threshold * 0.45);
    let gate = select(1.0, smoothstep(max(0.0, threshold - soft_knee * 0.35), min(1.0, threshold + soft_knee), luma), threshold > 0.0);
    let added_alpha = glow.a * add * gate;
    let out_alpha = clamp(base.a + added_alpha * 0.78, 0.0, 1.0);
    let hdr_pm = base_lin * (base.a * keep) + glow_lin * added_alpha;
    if (out_alpha > 0.0) {
        let hdr_straight = hdr_pm / out_alpha;
        let tonemapped = filmic_shoulder(hdr_straight);
        let rgb = clamp(linear_to_srgb(tonemapped), vec3<f32>(0.0), vec3<f32>(1.0));
        return vec4<f32>(rgb * out_alpha, out_alpha);
    }
    return vec4<f32>(0.0);
}
