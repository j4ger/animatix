struct WaveParams {
    amplitude: f32,
    wavelength: f32,
    phase: f32,
    angle_deg: f32,
    radial: u32,
    _pad0: u32,
    center: vec2<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: WaveParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;

@fragment
fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(position.xy);
    if (abs(params.amplitude) <= 0.0) {
        return textureLoad(src, coord, 0);
    }

    let size = vec2<f32>(ctx.tex_size);
    let pos_px = vec2<f32>(coord) + vec2<f32>(0.5);
    let uv = pos_px * ctx.inv_size;
    let safe_wavelength = max(abs(params.wavelength), 1.0);
    let k = 6.283185307179586 / safe_wavelength;

    var disp_px = vec2<f32>(0.0);
    if (params.radial != 0u) {
        let delta_px = pos_px - size * params.center;
        let dist = length(delta_px);
        let dir = select(vec2<f32>(0.0), delta_px / dist, dist > 1e-4);
        disp_px = dir * (sin(dist * k + params.phase) * params.amplitude);
    } else {
        let rad = params.angle_deg * 0.017453292519943295;
        let dir = vec2<f32>(cos(rad), sin(rad));
        let along = dot(pos_px, dir);
        disp_px = dir * (sin(along * k + params.phase) * params.amplitude);
    }

    let sample_uv = uv + disp_px * ctx.inv_size;
    if (sample_uv.x < 0.0 || sample_uv.y < 0.0 || sample_uv.x > 1.0 || sample_uv.y > 1.0) {
        return vec4<f32>(0.0);
    }

    let tex_pos = sample_uv * size - vec2<f32>(0.5);
    let base = vec2<i32>(floor(tex_pos));
    let frac = tex_pos - floor(tex_pos);
    let max_coord = vec2<i32>(ctx.tex_size) - vec2<i32>(1);

    var premul_sum = vec3<f32>(0.0);
    var alpha_sum = 0.0;
    for (var oy: i32 = 0; oy <= 1; oy = oy + 1) {
        let wy = select(1.0 - frac.y, frac.y, oy == 1);
        for (var ox: i32 = 0; ox <= 1; ox = ox + 1) {
            let wx = select(1.0 - frac.x, frac.x, ox == 1);
            let w = wx * wy;
            let p = base + vec2<i32>(ox, oy);
            if (p.x >= 0 && p.y >= 0 && p.x <= max_coord.x && p.y <= max_coord.y) {
                let s = textureLoad(src, p, 0);
                premul_sum += s.rgb * s.a * w;
                alpha_sum += s.a * w;
            }
        }
    }

    if (alpha_sum <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(premul_sum / alpha_sum, alpha_sum);
}
