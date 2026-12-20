struct OutlineParams {
    width: f32,
    softness: f32,
    opacity: f32,
    _pad0: f32,
    color: vec4<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: OutlineParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;

@fragment
fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(position.xy);
    let size = vec2<i32>(ctx.tex_size);
    let texel = textureLoad(src, coord, 0);
    let width = max(params.width, 0.0);
    let softness = max(params.softness, 0.0);
    let opacity = clamp(params.opacity, 0.0, 1.0);
    let max_radius = width + softness;

    if (max_radius <= 0.0 || opacity <= 0.0) {
        return texel;
    }

    let taps: u32 = 48u;
    var outline_cover = 0.0;
    for (var i: u32 = 0u; i < taps; i = i + 1u) {
        let f = (f32(i) + 0.5) / f32(taps);
        let angle = f32(i) * 2.399963229728653;
        let reach = sqrt(f) * max_radius;
        let offset = vec2<f32>(cos(angle), sin(angle)) * reach;
        let tap = coord + vec2<i32>(round(offset));
        if (tap.x >= 0 && tap.y >= 0 && tap.x < size.x && tap.y < size.y) {
            let sample_alpha = textureLoad(src, tap, 0).a;
            let dist = length(vec2<f32>(tap - coord));
            var falloff = 0.0;
            if (softness <= 0.0) {
                falloff = select(0.0, 1.0, dist <= width + 0.5);
            } else {
                falloff = 1.0 - smoothstep(width, width + softness, dist);
            }
            outline_cover = max(outline_cover, sample_alpha * falloff);
        }
    }

    let outline_alpha = clamp(outline_cover * params.color.a * opacity, 0.0, 1.0);
    let source_alpha = texel.a;
    let out_alpha = source_alpha + outline_alpha * (1.0 - source_alpha);
    let source_premul = texel.rgb * source_alpha;
    let outline_premul = params.color.rgb * outline_alpha;
    let out_premul = source_premul + outline_premul * (1.0 - source_alpha);
    var out_rgb = vec3<f32>(0.0);
    if (out_alpha > 0.0) {
        out_rgb = out_premul / out_alpha;
    }
    return vec4<f32>(out_rgb, out_alpha);
}
