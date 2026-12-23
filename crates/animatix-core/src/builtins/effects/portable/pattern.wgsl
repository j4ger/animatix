struct PatternParams {
    kind: u32,
    spacing: f32,
    size: f32,
    opacity: f32,
    color: vec4<f32>,
    major_every: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: PatternParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;

@fragment
fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(position.xy);
    let texel = textureLoad(src, coord, 0);

    let alpha = clamp(params.opacity, 0.0, 1.0) * clamp(params.color.a, 0.0, 1.0);
    if (alpha <= 0.0) {
        return texel;
    }

    let spacing = max(params.spacing, 1.0);
    let p = position.xy;
    // Screen-space pixel footprint is 1.0 px in both axes; avoids fwidth() derivative cost.
    let aa = 1.0;

    let size = clamp(params.size, 0.25, min(16.0, spacing * 0.45));
    let half_w = size * 0.5;

    // Shift by half a cell so edge dots/lines are not clipped at the top/left border.
    let cell_p = p + vec2<f32>(spacing * 0.5);
    let local = (fract(cell_p / spacing + 0.5) - 0.5) * spacing;

    var mask = 0.0;
    if (params.kind == 1u) {
        // 1: blueprint_grid — minor engineering grid + stronger major lines every `major_every` cells.
        let minor_dist = min(abs(local.x), abs(local.y));
        let mask_minor = (1.0 - smoothstep(half_w - aa * 0.5, half_w + aa * 0.5, minor_dist)) * 0.55;

        let major_every = max(round(params.major_every), 2.0);
        let major_spacing = spacing * major_every;
        let major_local = (fract(cell_p / major_spacing + 0.5) - 0.5) * major_spacing;
        let major_dist = min(abs(major_local.x), abs(major_local.y));
        let major_half_w = half_w * 1.35;
        let mask_major = 1.0 - smoothstep(major_half_w - aa * 0.5, major_half_w + aa * 0.5, major_dist);
        mask = max(mask_minor, mask_major);
    } else if (params.kind == 2u) {
        // 2: cross_grid — subtle `+` crosshairs at grid intersections.
        let arm_len = max(size * 3.5, spacing * 0.14);
        let arm_x = max(abs(local.x) - arm_len, abs(local.y) - half_w);
        let arm_y = max(abs(local.y) - arm_len, abs(local.x) - half_w);
        let d_cross = min(arm_x, arm_y);
        mask = 1.0 - smoothstep(-aa * 0.5, aa * 0.5, d_cross);
    } else {
        // 0: dot_grid — antialiased circles at cell centers.
        let d_dot = length(local) - size;
        mask = 1.0 - smoothstep(-aa * 0.5, aa * 0.5, d_dot);
    }

    let blend = clamp(mask * alpha, 0.0, 1.0);
    let rgb = mix(texel.rgb, params.color.rgb, blend);
    return vec4<f32>(rgb, texel.a);
}
