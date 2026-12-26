struct PrefilterUniform {
    // [full_w, full_h, half_w, half_h]
    dims: vec4f,
    // [max_radius_px, 0.0, 0.0, 0.0]
    params: vec4f,
}

@group(0) @binding(0) var color_tex: texture_2d<f32>;
@group(0) @binding(1) var coc_tex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> pf: PrefilterUniform;

struct PrefilterOut {
    @location(0) half_color: vec4f,
    @location(1) half_coc: vec4f,
}

@vertex fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4f {
    let x = f32(i32(idx & 1u) * 4 - 1);
    let y = f32(i32(idx & 2u) * 2 - 1);
    return vec4f(x, y, 0.0, 1.0);
}

fn srgb_to_linear_premul(c: vec4f) -> vec4f {
    let a = clamp(c.a, 0.0, 1.0);
    if a <= 1e-5 {
        return vec4f(0.0);
    }
    let straight = clamp(c.rgb / a, vec3f(0.0), vec3f(1.0));
    let lin = pow(straight, vec3f(2.2));
    return vec4f(lin * a, a);
}

fn karis_weight(lin_premul: vec4f) -> f32 {
    if lin_premul.a <= 1e-4 {
        return 1.0;
    }
    let rgb = lin_premul.rgb / lin_premul.a;
    let luma = dot(rgb, vec3f(0.2126, 0.7152, 0.0722));
    return 1.0 / (1.0 + luma * 0.35);
}

@fragment fn fs(@builtin(position) pos: vec4f) -> PrefilterOut {
    let hpx = vec2i(floor(pos.xy));
    let full_max = min(
        vec2i(pf.dims.xy) - vec2i(1),
        min(vec2i(textureDimensions(color_tex, 0)), vec2i(textureDimensions(coc_tex, 0))) - vec2i(1),
    );
    let base = hpx * 2;
    let p0 = clamp(base + vec2i(0, 0), vec2i(0), full_max);
    let p1 = clamp(base + vec2i(1, 0), vec2i(0), full_max);
    let p2 = clamp(base + vec2i(0, 1), vec2i(0), full_max);
    let p3 = clamp(base + vec2i(1, 1), vec2i(0), full_max);

    let c0 = srgb_to_linear_premul(textureLoad(color_tex, p0, 0));
    let c1 = srgb_to_linear_premul(textureLoad(color_tex, p1, 0));
    let c2 = srgb_to_linear_premul(textureLoad(color_tex, p2, 0));
    let c3 = srgb_to_linear_premul(textureLoad(color_tex, p3, 0));

    let k0 = textureLoad(coc_tex, p0, 0);
    let k1 = textureLoad(coc_tex, p1, 0);
    let k2 = textureLoad(coc_tex, p2, 0);
    let k3 = textureLoad(coc_tex, p3, 0);

    let max_r = pf.params.x;

    // Classify 2x2 block to preserve thin foreground objects AND prevent 4x MSAA
    // sharp silhouettes from leaking into far-background half-res texels.
    let fg0 = k0.b >= 0.5 && (-k0.r * max_r) > 0.25;
    let fg1 = k1.b >= 0.5 && (-k1.r * max_r) > 0.25;
    let fg2 = k2.b >= 0.5 && (-k2.r * max_r) > 0.25;
    let fg3 = k3.b >= 0.5 && (-k3.r * max_r) > 0.25;

    let sharp0 = k0.b >= 0.5 && abs(k0.r * max_r) <= 0.75;
    let sharp1 = k1.b >= 0.5 && abs(k1.r * max_r) <= 0.75;
    let sharp2 = k2.b >= 0.5 && abs(k2.r * max_r) <= 0.75;
    let sharp3 = k3.b >= 0.5 && abs(k3.r * max_r) <= 0.75;

    var out: PrefilterOut;

    if fg0 || fg1 || fg2 || fg3 {
        // Foreground-present block: average foreground samples (keep closest depth/largest fg CoC).
        var col_acc = vec4f(0.0);
        var coc_acc = 0.0;
        var min_d = 1.0;
        var w_sum = 0.0;
        if fg0 { let w = karis_weight(c0); col_acc += c0 * w; coc_acc += k0.r * w; min_d = min(min_d, k0.g); w_sum += w; }
        if fg1 { let w = karis_weight(c1); col_acc += c1 * w; coc_acc += k1.r * w; min_d = min(min_d, k1.g); w_sum += w; }
        if fg2 { let w = karis_weight(c2); col_acc += c2 * w; coc_acc += k2.r * w; min_d = min(min_d, k2.g); w_sum += w; }
        if fg3 { let w = karis_weight(c3); col_acc += c3 * w; coc_acc += k3.r * w; min_d = min(min_d, k3.g); w_sum += w; }
        out.half_color = col_acc / max(w_sum, 1e-5);
        out.half_coc = vec4f(coc_acc / max(w_sum, 1e-5), min_d, 1.0, 0.0);
        return out;
    }

    if sharp0 || sharp1 || sharp2 || sharp3 {
        // Sharp-silhouette guard: never promote a mixed sharp/far 2x2 block into a
        // far-background texel, which would scatter sharp MSAA color into far bokeh.
        var col_acc = vec4f(0.0);
        var min_d = 1.0;
        var w_sum = 0.0;
        if sharp0 { col_acc += c0; min_d = min(min_d, k0.g); w_sum += 1.0; }
        if sharp1 { col_acc += c1; min_d = min(min_d, k1.g); w_sum += 1.0; }
        if sharp2 { col_acc += c2; min_d = min(min_d, k2.g); w_sum += 1.0; }
        if sharp3 { col_acc += c3; min_d = min(min_d, k3.g); w_sum += 1.0; }
        out.half_color = col_acc / max(w_sum, 1e-5);
        out.half_coc = vec4f(0.0, min_d, 1.0, 0.0);
        return out;
    }

    // Far-background or sky block: Karis-weighted average across all 4 pixels
    // so premultiplied alpha against transparent sky stays energy-conserving.
    let w0 = karis_weight(c0);
    let w1 = karis_weight(c1);
    let w2 = karis_weight(c2);
    let w3 = karis_weight(c3);
    let w_all = w0 + w1 + w2 + w3;
    out.half_color = (c0 * w0 + c1 * w1 + c2 * w2 + c3 * w3) / max(w_all, 1e-5);

    var coc_sum = 0.0;
    var d_sum = 0.0;
    var cov_w = 0.0;
    if k0.b >= 0.5 { coc_sum += k0.r; d_sum += k0.g; cov_w += 1.0; }
    if k1.b >= 0.5 { coc_sum += k1.r; d_sum += k1.g; cov_w += 1.0; }
    if k2.b >= 0.5 { coc_sum += k2.r; d_sum += k2.g; cov_w += 1.0; }
    if k3.b >= 0.5 { coc_sum += k3.r; d_sum += k3.g; cov_w += 1.0; }
    if cov_w > 0.0 {
        out.half_coc = vec4f(coc_sum / cov_w, d_sum / cov_w, 1.0, 0.0);
    } else {
        out.half_coc = vec4f(0.0, 1.0, 0.0, 0.0);
    }
    return out;
}
