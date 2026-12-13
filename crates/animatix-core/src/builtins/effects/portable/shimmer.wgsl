struct ShimmerParams {
    amount: f32,
    position: f32,
    width: f32,
    angle_deg: f32,
    color: vec4<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: ShimmerParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;

@fragment
fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<u32>(position.xy);
    let texel = textureLoad(src, vec2<i32>(coord), 0);

    let amt = clamp(params.amount, 0.0, 2.0);
    if (amt <= 0.0 || texel.a <= 0.0) {
        return texel;
    }

    let size = max(vec2<f32>(ctx.tex_size), vec2<f32>(1.0));
    let uv = (vec2<f32>(coord) + 0.5) / size;
    let rad = params.angle_deg * 0.01745329252;
    let dir = vec2<f32>(cos(rad), sin(rad));
    let proj = dot(uv - vec2<f32>(0.5), dir) + 0.5;

    let half_w = max(params.width, 0.005);
    let d = abs(proj - params.position) / half_w;
    let band = exp(-d * d * 2.5) * smoothstep(1.8, 0.0, d);
    let lift = params.color.rgb * (amt * params.color.a * band);
    let rgb = clamp(texel.rgb + lift * (vec3<f32>(1.0) - texel.rgb * 0.35), vec3<f32>(0.0), vec3<f32>(1.0));

    return vec4<f32>(rgb, texel.a);
}
