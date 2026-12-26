struct CompositeUniform {
    // [inv_full_w, inv_full_h, inv_half_w, inv_half_h]
    inv_sizes: vec4f,
    // [full_w, full_h, max_radius_px, has_translucent (0 or 1)]
    params: vec4f,
}

@group(0) @binding(0) var full_color_tex: texture_2d<f32>;
@group(0) @binding(1) var full_coc_tex: texture_2d<f32>;
@group(0) @binding(2) var half_far_tex: texture_2d<f32>;
@group(0) @binding(3) var half_near_tex: texture_2d<f32>;
@group(0) @binding(4) var trans_color_tex: texture_2d<f32>;
@group(0) @binding(5) var trans_coc_tex: texture_2d<f32>;
@group(0) @binding(6) var tex_sampler: sampler;
@group(0) @binding(7) var<uniform> comp: CompositeUniform;

@vertex fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4f {
    let x = f32(i32(idx & 1u) * 4 - 1);
    let y = f32(i32(idx & 2u) * 2 - 1);
    return vec4f(x, y, 0.0, 1.0);
}

const TRANS_TAPS: u32 = 24u;
const GOLDEN_ANGLE: f32 = 2.39996323;
const TWO_PI: f32 = 6.28318531;

fn srgb_to_linear_premul(c: vec4f) -> vec4f {
    let a = clamp(c.a, 0.0, 1.0);
    if a <= 1e-5 {
        return vec4f(0.0);
    }
    let straight = clamp(c.rgb / a, vec3f(0.0), vec3f(1.0));
    let lin = pow(straight, vec3f(2.2));
    return vec4f(lin * a, a);
}

fn linear_premul_to_srgb(c: vec4f) -> vec4f {
    let a = clamp(c.a, 0.0, 1.0);
    if a <= 1e-5 {
        return vec4f(0.0);
    }
    let straight = clamp(c.rgb / a, vec3f(0.0), vec3f(1.0));
    let srgb = pow(straight, vec3f(1.0 / 2.2));
    return vec4f(srgb * a, a);
}

fn ign_angle(px: vec2f) -> f32 {
    let n = fract(52.9829189 * fract(dot(floor(px), vec2f(0.06711056, 0.00583715))));
    return n * TWO_PI;
}

@fragment fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let px = pos.xy;
    let max_px = comp.params.xy - vec2f(0.5);
    let full_max_ipx = min(
        vec2i(comp.params.xy) - vec2i(1),
        vec2i(textureDimensions(full_coc_tex, 0)) - vec2i(1),
    );
    let c_px = clamp(px, vec2f(0.5), max_px);
    let c_ipx = clamp(vec2i(floor(c_px)), vec2i(0), full_max_ipx);

    let full_srgb = textureSampleLevel(full_color_tex, tex_sampler, c_px * comp.inv_sizes.xy, 0.0);
    let c_lin = srgb_to_linear_premul(full_srgb);
    let c_coc = textureLoad(full_coc_tex, c_ipx, 0);

    let max_r = comp.params.z;
    if max_r <= 0.05 {
        return full_srgb;
    }

    let center_d = c_coc.g;
    let center_cov = c_coc.b;
    let center_bg_r = max(c_coc.r, 0.0) * max_r;

    // Map full-res pixel center to half-res texture UV cleanly.
    let half_uv = (c_px * 0.5) * comp.inv_sizes.zw;
    let far_self = textureSampleLevel(half_far_tex, tex_sampler, half_uv, 0.0);
    let near_over = textureSampleLevel(half_near_tex, tex_sampler, half_uv, 0.0);

    // Preserve razor-sharp full-res pixels when in-focus (`center_bg_r <= 0.35`),
    // and retain 4x MSAA anti-aliasing on the 1px fringe directly outside an
    // in-focus silhouette so sharp spheres/bars never stair-step.
    var self_mix = select(1.0, smoothstep(0.35, 1.9, center_bg_r), center_cov >= 0.5);
    if self_mix > 0.35 {
        let nb0 = textureLoad(full_coc_tex, clamp(c_ipx + vec2i(1, 0), vec2i(0), full_max_ipx), 0);
        let nb1 = textureLoad(full_coc_tex, clamp(c_ipx + vec2i(-1, 0), vec2i(0), full_max_ipx), 0);
        let nb2 = textureLoad(full_coc_tex, clamp(c_ipx + vec2i(0, 1), vec2i(0), full_max_ipx), 0);
        let nb3 = textureLoad(full_coc_tex, clamp(c_ipx + vec2i(0, -1), vec2i(0), full_max_ipx), 0);
        let d_lim = center_d - 0.022;
        let adj_sharp =
            (nb0.b >= 0.5 && nb0.g < d_lim && abs(nb0.r) * max_r <= 0.75) ||
            (nb1.b >= 0.5 && nb1.g < d_lim && abs(nb1.r) * max_r <= 0.75) ||
            (nb2.b >= 0.5 && nb2.g < d_lim && abs(nb2.r) * max_r <= 0.75) ||
            (nb3.b >= 0.5 && nb3.g < d_lim && abs(nb3.r) * max_r <= 0.75);
        if adj_sharp {
            self_mix = min(self_mix, 0.32);
        }
    }
    var col_lin = mix(c_lin, far_self, self_mix);

    // -------------------------------------------------------------------------
    // Separate Translucency DoF composite (glass, puddles, translucent shields):
    // Gathers the independent translucent buffer using its own CoC, rejecting
    // translucent taps behind the opaque surface at `center_d`, then composites
    // over `col_lin` BEFORE closer opaque foreground bokeh (`near_over`).
    // -------------------------------------------------------------------------
    if comp.params.w > 0.5 {
        let tc_max_ipx = min(
            vec2i(comp.params.xy) - vec2i(1),
            vec2i(textureDimensions(trans_coc_tex, 0)) - vec2i(1),
        );
        let t_center_coc = textureLoad(trans_coc_tex, clamp(c_ipx, vec2i(0), tc_max_ipx), 0);
        let t_center_col = srgb_to_linear_premul(
            textureSampleLevel(trans_color_tex, tex_sampler, c_px * comp.inv_sizes.xy, 0.0),
        );
        let t_center_r = abs(t_center_coc.r) * max_r;

        if t_center_coc.b >= 0.5 && t_center_r <= 0.45 {
            // In-focus translucent surface: keep full-res crisp alpha blend.
            col_lin = t_center_col + col_lin * (1.0 - t_center_col.a);
        } else {
            // Defocused translucent surface or bleed-over onto adjacent pixels:
            // gather translucent layer with 24-tap IGN Vogel disc.
            let rot = ign_angle(px);
            let disc_r = select(max_r, max(t_center_r, 1.0), t_center_coc.b >= 0.5 && t_center_r < max_r * 0.75);
            var t_acc = vec4f(0.0);
            var t_w = 0.0;
            var t_hit = 0.0;
            if t_center_coc.b >= 0.5 {
                let wc = mix(1.0, 0.05, smoothstep(0.45, 2.5, t_center_r));
                t_acc = t_center_col * wc;
                t_w = wc;
                t_hit = wc;
            }
            for (var i: u32 = 0u; i < TRANS_TAPS; i = i + 1u) {
                let norm_r = sqrt((f32(i) + 0.5) / f32(TRANS_TAPS));
                let tap_dist = norm_r * disc_r;
                let angle = f32(i) * GOLDEN_ANGLE + rot + 0.71;
                let tap_px = clamp(px + vec2f(cos(angle), sin(angle)) * tap_dist, vec2f(0.5), max_px);
                let tap_ipx = clamp(vec2i(floor(tap_px)), vec2i(0), tc_max_ipx);
                let tc = textureLoad(trans_coc_tex, tap_ipx, 0);
                let tr = abs(tc.r) * max_r;
                if tc.b >= 0.5 && tr > 0.35 && tc.g <= center_d + 0.015 {
                    let w = smoothstep(tap_dist - 1.2, tap_dist + 1.2, max(tr, t_center_r));
                    if w > 0.001 {
                        let t_lin = srgb_to_linear_premul(
                            textureSampleLevel(trans_color_tex, tex_sampler, tap_px * comp.inv_sizes.xy, 0.0),
                        );
                        t_acc = t_acc + t_lin * w;
                        t_hit = t_hit + w;
                    }
                    t_w = t_w + max(w, 1.0);
                } else {
                    t_w = t_w + 1.0;
                }
            }
            if t_hit > 0.001 {
                let trans_blur = t_acc / max(t_w, 1e-5);
                let trans_lin = select(
                    trans_blur,
                    mix(t_center_col, trans_blur, smoothstep(0.35, 1.8, t_center_r)),
                    t_center_coc.b >= 0.5,
                );
                col_lin = trans_lin + col_lin * (1.0 - clamp(trans_lin.a, 0.0, 1.0));
            }
        }
    }

    // Composite closer opaque foreground bokeh smoothly on top (Porter-Duff over).
    let na = clamp(near_over.a, 0.0, 1.0);
    col_lin = near_over + col_lin * (1.0 - na);

    return linear_premul_to_srgb(col_lin);
}
