struct BlurParams {
    radius: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: BlurParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;
@group(0) @binding(4) var src_sampler: sampler;

const HALF_TAPS: i32 = 8;

fn clean_premul(coord: vec2<i32>) -> vec4<f32> {
    let color = textureLoad(src, coord, 0);
    return select(vec4<f32>(0.0), color, color.a > 0.0);
}

fn tap_1d_clean(center: vec2<f32>, offset: f32, dir: vec2<f32>, dir_i: vec2<i32>, max_coord: vec2<i32>) -> vec4<f32> {
    let position = center + dir * offset;
    let base = vec2<i32>(floor(position));
    let fraction = dot(fract(position), dir);
    let p0 = clamp(base, vec2<i32>(0), max_coord);
    if (fraction == 0.0) {
        return clean_premul(p0);
    }
    let p1 = clamp(base + dir_i, vec2<i32>(0), max_coord);
    return mix(clean_premul(p0), clean_premul(p1), fraction);
}

@fragment
fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(position.xy);
    if (params.radius < 0.5) {
        return clean_premul(coord);
    }
    let sigma = params.radius / 3.0;
    let inv_2sigma2 = -0.5 / (sigma * sigma);
    let stride = max(1.0, params.radius / f32(HALF_TAPS));
    let max_coord = vec2<i32>(ctx.tex_size) - vec2<i32>(1);
    let horiz = ctx.pass_index == 0u;
    let dir_i = select(vec2<i32>(0, 1), vec2<i32>(1, 0), horiz);

    var accum = clean_premul(coord);
    var weight_sum = 1.0;

    if (stride <= 1.0) {
        for (var i: i32 = 1; i <= HALF_TAPS; i = i + 1) {
            let t = f32(i);
            let w = exp(t * t * inv_2sigma2);
            let step = dir_i * i;
            let s0 = clean_premul(clamp(coord + step, vec2<i32>(0), max_coord));
            let s1 = clean_premul(clamp(coord - step, vec2<i32>(0), max_coord));
            accum += (s0 + s1) * w;
            weight_sum += 2.0 * w;
        }
    } else if (!horiz) {
        // Pass 1 reads Pass 0's sanitized premultiplied output, so hardware
        // bilinear filtering matches premultiplied interpolation in 1 fetch/tap.
        let center_uv = (vec2<f32>(coord) + vec2<f32>(0.5)) * ctx.inv_size;
        let dir_uv = vec2<f32>(0.0, ctx.inv_size.y);
        for (var i: i32 = 1; i <= HALF_TAPS; i = i + 1) {
            let t = f32(i) * stride;
            let w = exp(t * t * inv_2sigma2);
            let delta = dir_uv * t;
            let s0 = textureSampleLevel(src, src_sampler, center_uv + delta, 0.0);
            let s1 = textureSampleLevel(src, src_sampler, center_uv - delta, 0.0);
            accum += (s0 + s1) * w;
            weight_sum += 2.0 * w;
        }
    } else {
        let center = vec2<f32>(coord);
        let dir = vec2<f32>(dir_i);
        for (var i: i32 = 1; i <= HALF_TAPS; i = i + 1) {
            let t = f32(i) * stride;
            let w = exp(t * t * inv_2sigma2);
            let s0 = tap_1d_clean(center, t, dir, dir_i, max_coord);
            let s1 = tap_1d_clean(center, -t, dir, dir_i, max_coord);
            accum += (s0 + s1) * w;
            weight_sum += 2.0 * w;
        }
    }

    return accum / weight_sum;
}
