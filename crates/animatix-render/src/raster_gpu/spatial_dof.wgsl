struct DofGatherUniform {
    // [inv_half_w, inv_half_h, half_w, half_h]
    inv_sizes: vec4f,
    // [half_w, half_h, half_max_radius_px, 0.0]
    params: vec4f,
}

@group(0) @binding(0) var half_color_tex: texture_2d<f32>;
@group(0) @binding(1) var half_coc_tex: texture_2d<f32>;
@group(0) @binding(2) var tex_sampler: sampler;
@group(0) @binding(3) var<uniform> dof: DofGatherUniform;

struct GatherOut {
    // Linear premultiplied RGBA of far-field + foreground self-defocus.
    @location(0) far_self: vec4f,
    // Premultiplied linear RGBA of strictly closer foreground bokeh over-layer
    // (rgb = near_col.rgb * near_alpha, a = near_alpha).
    @location(1) near_over: vec4f,
}

@vertex fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4f {
    let x = f32(i32(idx & 1u) * 4 - 1);
    let y = f32(i32(idx & 2u) * 2 - 1);
    return vec4f(x, y, 0.0, 1.0);
}

const FAR_TAPS: u32 = 48u;
const NEAR_SELF_TAPS: u32 = 32u;
const NEAR_TAPS: u32 = 48u;
const GOLDEN_ANGLE: f32 = 2.39996323;
const TWO_PI: f32 = 6.28318531;

fn bokeh_luma_boost(lin_premul: vec4f, radius_px: f32) -> f32 {
    if lin_premul.a <= 1e-4 {
        return 1.0;
    }
    let rgb = lin_premul.rgb / lin_premul.a;
    let luma = dot(rgb, vec3f(0.2126, 0.7152, 0.0722));
    return 1.0 + 0.55 * smoothstep(0.55, 1.0, luma) * smoothstep(0.75, 3.0, radius_px);
}

fn ign_angle(px: vec2f) -> f32 {
    let n = fract(52.9829189 * fract(dot(floor(px), vec2f(0.06711056, 0.00583715))));
    return n * TWO_PI;
}

fn load_coc(px: vec2f, max_ipx: vec2i) -> vec4f {
    let ipx = clamp(vec2i(floor(px)), vec2i(0), max_ipx);
    return textureLoad(half_coc_tex, ipx, 0);
}

fn is_closer_silhouette_rim(px: vec2f, tap_d: f32, max_r: f32, max_ipx: vec2i) -> bool {
    let ipx = clamp(vec2i(floor(px)), vec2i(0), max_ipx);
    let n0 = textureLoad(half_coc_tex, clamp(ipx + vec2i(1, 0), vec2i(0), max_ipx), 0);
    let n1 = textureLoad(half_coc_tex, clamp(ipx + vec2i(-1, 0), vec2i(0), max_ipx), 0);
    let n2 = textureLoad(half_coc_tex, clamp(ipx + vec2i(0, 1), vec2i(0), max_ipx), 0);
    let n3 = textureLoad(half_coc_tex, clamp(ipx + vec2i(0, -1), vec2i(0), max_ipx), 0);
    let d_thresh = tap_d - 0.022;
    let c0 = n0.b >= 0.5 && n0.g < d_thresh && max(n0.r, 0.0) * max_r < 1.0;
    let c1 = n1.b >= 0.5 && n1.g < d_thresh && max(n1.r, 0.0) * max_r < 1.0;
    let c2 = n2.b >= 0.5 && n2.g < d_thresh && max(n2.r, 0.0) * max_r < 1.0;
    let c3 = n3.b >= 0.5 && n3.g < d_thresh && max(n3.r, 0.0) * max_r < 1.0;
    return c0 || c1 || c2 || c3;
}

@fragment fn fs(@builtin(position) pos: vec4f) -> GatherOut {
    let px = pos.xy;
    let max_px = dof.params.xy - vec2f(0.5);
    let coc_dims = vec2i(textureDimensions(half_coc_tex, 0));
    let max_ipx = min(vec2i(dof.params.xy) - vec2i(1), coc_dims - vec2i(1));
    let c_px = clamp(px, vec2f(0.5), max_px);
    let c_lin = textureSampleLevel(half_color_tex, tex_sampler, c_px * dof.inv_sizes.xy, 0.0);
    let c_coc = load_coc(c_px, max_ipx);

    var out: GatherOut;
    out.far_self = c_lin;
    out.near_over = vec4f(0.0);

    let max_r = dof.params.z;
    if max_r <= 0.05 {
        return out;
    }

    let center_coc = c_coc.r;
    let center_d = c_coc.g;
    let center_cov = c_coc.b;

    let center_fg_r = max(-center_coc, 0.0) * max_r;
    let center_bg_r = max(center_coc, 0.0) * max_r;
    let center_is_fg = center_fg_r > 0.125 && center_cov >= 0.5;
    let rot = ign_angle(px);

    // -------------------------------------------------------------------------
    // 1. Far-field gather at half resolution (4x higher effective tap density).
    // -------------------------------------------------------------------------
    var base_lin = c_lin;
    if center_bg_r > 0.125 || center_cov < 0.5 {
        let far_disc_r = select(max_r, max(center_bg_r, 0.75), center_cov >= 0.5);
        let w_c = select(1.0, mix(1.0, 0.06, smoothstep(0.25, 1.5, center_bg_r)), center_cov >= 0.5);
        var far_acc = c_lin * w_c;
        var far_w = w_c;
        var far_hit = 0.0;

        for (var i: u32 = 0u; i < FAR_TAPS; i = i + 1u) {
            let norm_r = sqrt((f32(i) + 0.5) / f32(FAR_TAPS));
            let tap_dist = norm_r * far_disc_r;
            let angle = f32(i) * GOLDEN_ANGLE + rot;
            let tap_px = clamp(px + vec2f(cos(angle), sin(angle)) * tap_dist, vec2f(0.5), max_px);

            let t_coc = load_coc(tap_px, max_ipx);
            let tap_bg_r = max(t_coc.r, 0.0) * max_r;
            let tap_d = t_coc.g;
            let tap_cov = t_coc.b;

            if center_cov >= 0.5 {
                if tap_cov < 0.5 {
                    far_w = far_w + 1.0;
                } else {
                    let behind_or_same = tap_d >= center_d - 0.012;
                    let tap_also_far = tap_bg_r > 0.2;
                    if behind_or_same || tap_also_far {
                        let w_rad = smoothstep(tap_dist - 0.55, tap_dist + 0.55, max(center_bg_r, tap_bg_r));
                        let w_occ = select(smoothstep(0.1, 0.9, tap_bg_r), 1.0, behind_or_same);
                        let w = w_rad * w_occ;
                        if w > 0.001 && !is_closer_silhouette_rim(tap_px, tap_d, max_r, max_ipx) {
                            let t_lin = textureSampleLevel(half_color_tex, tex_sampler, tap_px * dof.inv_sizes.xy, 0.0);
                            let wb = w * bokeh_luma_boost(t_lin, max(center_bg_r, tap_bg_r));
                            far_acc = far_acc + t_lin * wb;
                            far_w = far_w + wb;
                        }
                    }
                }
            } else {
                if tap_cov >= 0.5 && tap_bg_r > 0.25 {
                    let w = smoothstep(tap_dist - 0.55, tap_dist + 0.55, tap_bg_r);
                    if w > 0.001 && !is_closer_silhouette_rim(tap_px, tap_d, max_r, max_ipx) {
                        let t_lin = textureSampleLevel(half_color_tex, tex_sampler, tap_px * dof.inv_sizes.xy, 0.0);
                        let wb = w * bokeh_luma_boost(t_lin, tap_bg_r);
                        far_acc = far_acc + t_lin * wb;
                        far_w = far_w + wb;
                        far_hit = max(far_hit, w);
                    }
                } else if tap_cov < 0.5 {
                    far_w = far_w + 1.0;
                }
            }
        }

        let far_col = far_acc / max(far_w, 1e-5);
        if center_cov >= 0.5 {
            let far_mix = smoothstep(0.125, 0.75, center_bg_r);
            base_lin = mix(c_lin, far_col, far_mix);
        } else if far_hit > 0.001 {
            base_lin = far_col;
        }
    }

    // -------------------------------------------------------------------------
    // 2a. Foreground self-defocus (excluding strictly closer foreground layers
    //     which Pass 2b outputs separately in `near_over`).
    // -------------------------------------------------------------------------
    if center_is_fg {
        let self_disc_r = max(center_fg_r, 0.75);
        let w_c = mix(1.0, 0.0, smoothstep(0.25, 1.1, center_fg_r));
        var self_acc = c_lin * w_c;
        var self_w = w_c;

        for (var i: u32 = 0u; i < NEAR_SELF_TAPS; i = i + 1u) {
            let norm_r = sqrt((f32(i) + 0.5) / f32(NEAR_SELF_TAPS));
            let tap_dist = norm_r * self_disc_r;
            let angle = f32(i) * GOLDEN_ANGLE + rot + 0.53;
            let tap_px = clamp(px + vec2f(cos(angle), sin(angle)) * tap_dist, vec2f(0.5), max_px);

            let t_coc = load_coc(tap_px, max_ipx);
            let tap_fg_r = max(-t_coc.r, 0.0) * max_r;
            let tap_d = t_coc.g;
            let tap_cov = t_coc.b;
            let strictly_closer_fg = tap_cov >= 0.5 && tap_fg_r > 0.125 && tap_d < center_d - 0.018;
            let w = smoothstep(tap_dist - 0.65, tap_dist + 0.65, center_fg_r);
            if w > 0.001 && !strictly_closer_fg {
                if tap_cov >= 0.5 {
                    let t_lin = textureSampleLevel(half_color_tex, tex_sampler, tap_px * dof.inv_sizes.xy, 0.0);
                    self_acc = self_acc + t_lin * w;
                }
                self_w = self_w + w;
            }
        }

        let self_col = self_acc / max(self_w, 1e-5);
        let fg_mix = smoothstep(0.125, 0.75, center_fg_r);
        out.near_over = vec4f(self_col.rgb * fg_mix, fg_mix);
    }

    out.far_self = base_lin;

    // -------------------------------------------------------------------------
    // 2b. Closer foreground bokeh over-layer (premultiplied by `near_alpha`)
    //     so full-res composite can keep sharp background razor-sharp beneath it.
    // -------------------------------------------------------------------------
    var near_acc = vec4f(0.0);
    var near_w = 0.0;
    var near_cov_sum = 0.0;
    var max_seen_fg_r = 0.0;

    for (var i: u32 = 0u; i < NEAR_TAPS; i = i + 1u) {
        let norm_r = sqrt((f32(i) + 0.5) / f32(NEAR_TAPS));
        let tap_dist = norm_r * max_r;
        let angle = f32(i) * GOLDEN_ANGLE + rot + 1.17;
        let tap_px = clamp(px + vec2f(cos(angle), sin(angle)) * tap_dist, vec2f(0.5), max_px);

        let t_coc = load_coc(tap_px, max_ipx);
        let tap_fg_r = max(-t_coc.r, 0.0) * max_r;
        let tap_d = t_coc.g;
        let tap_cov = t_coc.b;

        if tap_cov >= 0.5 && tap_fg_r > 0.125 {
            let depth_ok = select(tap_d <= center_d + 0.025, tap_d < center_d - 0.018, center_is_fg);
            if depth_ok {
                let w = smoothstep(tap_dist - 0.75, tap_dist + 0.75, tap_fg_r);
                if w > 0.001 {
                    let t_lin = textureSampleLevel(half_color_tex, tex_sampler, tap_px * dof.inv_sizes.xy, 0.0);
                    let wb = w * bokeh_luma_boost(t_lin, tap_fg_r);
                    near_acc = near_acc + t_lin * wb;
                    near_w = near_w + wb;
                    near_cov_sum = near_cov_sum + w;
                    max_seen_fg_r = max(max_seen_fg_r, tap_fg_r);
                }
            }
        }
    }

    if near_w > 0.001 && max_seen_fg_r > 0.125 {
        let near_col = near_acc / near_w;
        let r_ratio = clamp(max_seen_fg_r / max(max_r, 1e-4), 0.0, 1.0);
        let expected_taps = max(1.0, f32(NEAR_TAPS) * r_ratio * r_ratio);
        var near_alpha = clamp(near_cov_sum / expected_taps, 0.0, 1.0);
        near_alpha = near_alpha * smoothstep(0.125, 0.75, max_seen_fg_r);
        let closer_over = vec4f(near_col.rgb * near_alpha, near_alpha);
        out.near_over = closer_over + out.near_over * (1.0 - near_alpha);
    }

    return out;
}
