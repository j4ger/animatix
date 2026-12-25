struct PostFilterUniform {
    // [half_w, half_h, half_max_radius_px, 0.0]
    params: vec4f,
}

@group(0) @binding(0) var far_self_tex: texture_2d<f32>;
@group(0) @binding(1) var near_over_tex: texture_2d<f32>;
@group(0) @binding(2) var half_coc_tex: texture_2d<f32>;
@group(0) @binding(3) var<uniform> pf: PostFilterUniform;

struct PostFilterOut {
    @location(0) far_self: vec4f,
    @location(1) near_over: vec4f,
}

@vertex fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4f {
    let x = f32(i32(idx & 1u) * 4 - 1);
    let y = f32(i32(idx & 2u) * 2 - 1);
    return vec4f(x, y, 0.0, 1.0);
}

// CoC-aware 3x3 Tent filter at half resolution: eliminates any residual
// high-frequency IGN sampling noise inside bokeh discs without smearing across
// sharp-vs-defocused silhouette boundaries.
@fragment fn fs(@builtin(position) pos: vec4f) -> PostFilterOut {
    let ipx = vec2i(floor(pos.xy));
    let max_ipx = min(
        vec2i(pf.params.xy) - vec2i(1),
        vec2i(textureDimensions(far_self_tex, 0)) - vec2i(1),
    );
    let c_ipx = clamp(ipx, vec2i(0), max_ipx);
    let c_coc = textureLoad(half_coc_tex, c_ipx, 0);
    let max_r = pf.params.z;
    let c_abs_r = abs(c_coc.r) * max_r;

    var far_acc = vec4f(0.0);
    var far_w = 0.0;
    var near_acc = vec4f(0.0);
    var near_w = 0.0;

    for (var dy: i32 = -1; dy <= 1; dy = dy + 1) {
        let wy = select(1.0, 2.0, dy == 0);
        for (var dx: i32 = -1; dx <= 1; dx = dx + 1) {
            let wx = select(1.0, 2.0, dx == 0);
            let tent = wx * wy;
            let p = clamp(c_ipx + vec2i(dx, dy), vec2i(0), max_ipx);

            let n_coc = textureLoad(half_coc_tex, p, 0);
            let n_abs_r = abs(n_coc.r) * max_r;
            // Only blur far_self across neighbors with compatible defocus state
            // (so sharp half-res texels never leak into defocused neighbors).
            let same_side = (c_coc.r * n_coc.r >= -0.002) || (c_coc.b < 0.5 && n_coc.b < 0.5);
            let r_diff = abs(c_abs_r - n_abs_r);
            let coc_ok = select(smoothstep(1.6, 0.2, r_diff), 1.0, dx == 0 && dy == 0);
            let wf = tent * select(0.0, coc_ok, same_side || (dx == 0 && dy == 0));
            if wf > 0.001 {
                far_acc = far_acc + textureLoad(far_self_tex, p, 0) * wf;
                far_w = far_w + wf;
            }

            // `near_over` is now continuous across foreground silhouettes (both inside and outside).
            near_acc = near_acc + textureLoad(near_over_tex, p, 0) * tent;
            near_w = near_w + tent;
        }
    }

    var out: PostFilterOut;
    out.far_self = far_acc / max(far_w, 1e-5);
    out.near_over = near_acc / max(near_w, 1e-5);
    return out;
}
