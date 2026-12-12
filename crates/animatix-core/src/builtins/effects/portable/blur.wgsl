struct BlurParams {
    radius: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: BlurParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;

const HALF_TAPS: i32 = 8;

fn premultiplied_texel(coord: vec2<i32>) -> vec4<f32> {
    let color = textureLoad(src, coord, 0);
    return vec4<f32>(color.rgb * color.a, color.a);
}

fn tap_1d(center: vec2<f32>, offset: f32, dir: vec2<f32>, dir_i: vec2<i32>, max_coord: vec2<i32>) -> vec4<f32> {
    let position = center + dir * offset;
    let base = vec2<i32>(floor(position));
    let fraction = dot(fract(position), dir);
    let p0 = clamp(base, vec2<i32>(0), max_coord);
    if (fraction == 0.0) {
        return premultiplied_texel(p0);
    }
    let p1 = clamp(base + dir_i, vec2<i32>(0), max_coord);
    return mix(premultiplied_texel(p0), premultiplied_texel(p1), fraction);
}

fn blur_pixel(coord: vec2<i32>) -> vec4<f32> {
    if (params.radius < 0.5) {
        return textureLoad(src, coord, 0);
    }
    let sigma = params.radius / 3.0;
    let inv_2sigma2 = -0.5 / (sigma * sigma);
    let stride = max(1.0, params.radius / f32(HALF_TAPS));
    let max_coord = vec2<i32>(ctx.tex_size) - vec2<i32>(1);
    let horiz = ctx.pass_index == 0u;
    let dir_i = select(vec2<i32>(0, 1), vec2<i32>(1, 0), horiz);

    // Center tap (t = 0, weight = 1.0) + symmetric ±t pairs halves exp() calls.
    var premultiplied = premultiplied_texel(coord);
    var weight_sum = 1.0;

    if (stride <= 1.0) {
        for (var i: i32 = 1; i <= HALF_TAPS; i = i + 1) {
            let t = f32(i);
            let w = exp(t * t * inv_2sigma2);
            let step = dir_i * i;
            let s0 = premultiplied_texel(clamp(coord + step, vec2<i32>(0), max_coord));
            let s1 = premultiplied_texel(clamp(coord - step, vec2<i32>(0), max_coord));
            premultiplied += (s0 + s1) * w;
            weight_sum += 2.0 * w;
        }
    } else {
        let center = vec2<f32>(coord);
        let dir = vec2<f32>(dir_i);
        for (var i: i32 = 1; i <= HALF_TAPS; i = i + 1) {
            let t = f32(i) * stride;
            let w = exp(t * t * inv_2sigma2);
            let s0 = tap_1d(center, t, dir, dir_i, max_coord);
            let s1 = tap_1d(center, -t, dir, dir_i, max_coord);
            premultiplied += (s0 + s1) * w;
            weight_sum += 2.0 * w;
        }
    }

    let filtered = premultiplied / weight_sum;
    if (filtered.a > 0.0) {
        return vec4<f32>(filtered.rgb / filtered.a, filtered.a);
    }
    return vec4<f32>(0.0);
}

@fragment
fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return blur_pixel(vec2<i32>(position.xy));
}
