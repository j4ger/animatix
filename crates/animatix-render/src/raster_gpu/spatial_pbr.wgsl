// Shared PBR, legacy-diffuse, and directional shadow helpers for `spatial.wgsl` and `spatial_mesh.wgsl`.

struct ShadowUniform {
    light_vp_x: vec4f,
    light_vp_y: vec4f,
    light_vp_z: vec4f,
    params: vec4f,
}
struct LightingProfile {
    fill_color_strength: vec4f,
    energy: vec4f,          // [ambient_dielectric, ambient_metallic, key_strength, spec_scale]
    rim_color_boost: vec4f, // [rim_r, rim_g, rim_b, rim_boost]
    shadow_ao: vec4f,       // [shadow_strength, pcf_radius_scale, hemi_ao_strength, use_profile_linear]
}
struct PointLightsUniform {
    pos_radius: array<vec4f, 4>,      // 64B  [x, y, z, inv_radius_sq]
    color_power: array<vec4f, 4>,     // 64B  [lin_r, lin_g, lin_b, intensity]
    spot_dir_outer: array<vec4f, 4>,  // 64B  [dir_x, dir_y, dir_z, cos_outer]
    spot_inner: vec4f,                // 16B  [cos_inner_0..3]
    fog_color_density: vec4f,         // 16B  [lin_r, lin_g, lin_b, density]
    fog_range_mode: vec4f,            // 16B  [near, far, mode (0=off,1=linear,2=exp2), ref_z]
    fog_depth_decode: vec4f,          // 16B  [clip_near, inv_clip_scale, clip_bias, inverse_distance]
}
@group(1) @binding(0) var<uniform> shadow_uniform: ShadowUniform;
@group(1) @binding(1) var shadow_map: texture_depth_2d;
@group(1) @binding(2) var shadow_sampler: sampler_comparison;
@group(1) @binding(3) var<uniform> lighting_profile: LightingProfile;
@group(1) @binding(4) var<uniform> point_lights: PointLightsUniform;

fn sample_shadow_pcf(world_pos: vec3f, world_normal: vec3f) -> f32 {
    if shadow_uniform.params.x < 0.5 {
        return 1.0;
    }
    let wp = vec4f(world_pos + world_normal * shadow_uniform.params.z, 1.0);
    let suv = vec2f(dot(shadow_uniform.light_vp_x, wp), dot(shadow_uniform.light_vp_y, wp));
    let sdepth = dot(shadow_uniform.light_vp_z, wp) - shadow_uniform.params.y;
    if suv.x <= 0.0 || suv.x >= 1.0 || suv.y <= 0.0 || suv.y >= 1.0 || sdepth <= 0.0 || sdepth >= 1.0 {
        return 1.0;
    }
    let t = shadow_uniform.params.w * lighting_profile.shadow_ao.y;
    let s0 = textureSampleCompareLevel(shadow_map, shadow_sampler, suv + vec2f(-0.375 * t, -0.125 * t), sdepth);
    let s1 = textureSampleCompareLevel(shadow_map, shadow_sampler, suv + vec2f( 0.125 * t, -0.375 * t), sdepth);
    let s2 = textureSampleCompareLevel(shadow_map, shadow_sampler, suv + vec2f( 0.375 * t,  0.125 * t), sdepth);
    let s3 = textureSampleCompareLevel(shadow_map, shadow_sampler, suv + vec2f(-0.125 * t,  0.375 * t), sdepth);
    return mix(1.0, 0.25 * (s0 + s1 + s2 + s3), lighting_profile.shadow_ao.x);
}

fn spatial_legacy_diffuse(base_srgb: vec3f, n: vec3f, light_dir: vec3f, two_sided: bool, shadow: f32) -> vec3f {
    let ndl = dot(n, light_dir);
    let lit = select(max(0., ndl), abs(ndl), two_sided) * shadow * lighting_profile.energy.z;
    let shade = pow(0.4 + 0.6 * lit, 1. / 2.2);
    return base_srgb * shade;
}

fn spatial_rim_tint(base_lin: vec3f, base_mix: f32) -> vec3f {
    let rim_lin = pow(clamp(lighting_profile.rim_color_boost.rgb, vec3f(0.), vec3f(1.)), vec3f(2.2));
    return mix(
        rim_lin,
        min(base_lin * 1.15, vec3f(1.)),
        base_mix,
    );
}

fn spatial_pbr_linear(
    base_lin: vec3f,
    n: vec3f,
    light_dir: vec3f,
    v: vec3f,
    ndv: f32,
    two_sided: bool,
    metallic: f32,
    roughness: f32,
    rim_tint: vec3f,
    rim_w: f32,
    total_emissive: f32,
    refl_y_sign: f32,
    shadow: f32,
) -> vec3f {
    let mode = lighting_profile.shadow_ao.w;
    var key_color = vec3f(1.0);
    var sky_tint = vec3f(1.0);
    var ground_tint = vec3f(1.0);
    if mode >= 0.5 && mode < 1.5 {
        key_color = vec3f(1.08, 1.01, 0.92);
        sky_tint = vec3f(0.95, 0.99, 1.08);
        ground_tint = vec3f(0.76, 0.70, 0.64);
    } else if mode >= 1.5 && mode < 2.5 {
        key_color = vec3f(0.88, 0.95, 1.08);
        sky_tint = vec3f(0.65, 0.82, 1.10);
        ground_tint = vec3f(0.35, 0.40, 0.60);
    } else if mode >= 2.5 && mode < 3.5 {
        key_color = vec3f(1.03, 1.00, 0.96);
        sky_tint = vec3f(1.05, 1.04, 1.00);
        ground_tint = vec3f(0.90, 0.87, 0.83);
    } else if mode >= 3.5 {
        key_color = vec3f(0.0);
        sky_tint = vec3f(0.0);
        ground_tint = vec3f(0.0);
    }

    let ndl = dot(n, light_dir);
    let lit = select(max(0., ndl), abs(ndl), two_sided);

    // Cool/warm studio fill light opposite the key light for shadow dimensionality.
    let fill_dir = select(
        normalize(vec3f(-light_dir.x * 0.92, 0.38 * refl_y_sign, 0.48)),
        normalize(vec3f(-light_dir.x * 0.85, 0.42 * refl_y_sign, 0.58)),
        mode < 0.5,
    );
    let ndf = dot(n, fill_dir);
    let fill_lit = select(max(0., ndf), abs(ndf), two_sided);

    let h_raw = light_dir + v;
    let h = h_raw / max(length(h_raw), 1e-6);
    let ndh_raw = dot(n, h);
    let ndh = select(max(0., ndh_raw), abs(ndh_raw), two_sided);

    let m = clamp(metallic, 0., 1.);
    let r = clamp(roughness, 0.04, 1.);
    let smoothness = 1. - r;
    let smooth2 = smoothness * smoothness;
    // Physically grounded Schlick F0 & roughness-energy falloff:
    // dielectrics (m=0) have subtle 4% F0 without a harsh plastic dot; high metallic keeps sharp mirror glints.
    let f0 = mix(vec3f(0.04), base_lin * 0.88 + vec3f(0.12), m);
    let one_minus_ndh = clamp(1.0 - ndh, 0.0, 1.0);
    let om2 = one_minus_ndh * one_minus_ndh;
    let spec_fresnel = f0 + (vec3f(1.0) - f0) * (om2 * om2 * one_minus_ndh);
    let shininess = select(
        mix(mix(6., 56., smooth2), mix(16., 240., smooth2), m),
        mix(mix(6., 48., smooth2), mix(16., 240., smooth2), m),
        mode < 0.5,
    );
    let spec_gate = smoothstep(0., 0.12, lit);
    let spec_energy = mix(0.32, 1.85, m) * smooth2 * lighting_profile.energy.w;
    let direct_lit = lit * shadow * lighting_profile.energy.z;
    let spec_lobe = pow(ndh, shininess) * spec_energy * spec_gate * shadow;

    let ny_up = n.y * refl_y_sign;
    let hemi_ao = 1.0 - lighting_profile.shadow_ao.z * clamp(-ny_up, 0.0, 1.0);
    let hemi_t = clamp(ny_up * 0.5 + 0.5, 0.0, 1.0);
    let ambient = mix(lighting_profile.energy.x, lighting_profile.energy.y, m) * hemi_ao;
    let amb_rgb = mix(ground_tint, sky_tint, hemi_t) * ambient;
    let direct_weight = mix(0.78, 0.28, m) * direct_lit;
    let fill_mix = select(mix(0.55, 0.20, m), mix(0.32, 0.14, m), mode < 0.5);
    let fill_bounce = lighting_profile.fill_color_strength.rgb
        * lighting_profile.fill_color_strength.w
        * fill_lit
        * fill_mix
        * hemi_ao;
    let env_scale = m * (0.20 + 0.65 * smoothness);
    var env_term = vec3f(0.0);
    if env_scale > 0.001 {
        let refl_y = clamp((2. * ndv * n.y - v.y) * refl_y_sign, -1., 1.);
        let oh = 1. - abs(refl_y);
        let horizon = oh * oh * oh;
        let env_sky = mix(ground_tint * 0.18, sky_tint * 0.78, smoothstep(-0.3, 0.85, refl_y))
            + sky_tint * (0.08 * horizon);
        env_term = base_lin * env_sky * env_scale;
    }

    let omv = clamp(1.0 - ndv, 0.0, 1.0);
    var rim_term = vec3f(0.0);
    if mode < 0.5 {
        let up_mask = smoothstep(-0.15, 0.55, ny_up);
        let ndl_rim = select(ndl, abs(ndl), two_sided);
        let light_mask = smoothstep(-0.35, 0.50, ndl_rim);
        let rim_mask = up_mask * light_mask * mix(0.20, 1.0, shadow);
        rim_term = rim_tint * (pow(omv, 4.0) * rim_w * lighting_profile.rim_color_boost.w * rim_mask);
    } else if mode < 2.5 {
        let rim_dir = normalize(vec3f(-light_dir.x * 0.90, 0.62 * refl_y_sign, -0.25));
        let ndr = dot(n, rim_dir);
        let rim_nd = select(max(0.0, ndr), abs(ndr), two_sided);
        let up_mask = smoothstep(0.0, 0.35, ny_up);
        let key_sign = select(-1.0, 1.0, light_dir.x >= 0.0);
        let side_mask = smoothstep(0.12, 0.48, -n.x * key_sign);
        let rim_dir_mask = smoothstep(0.15, 0.70, rim_nd) * side_mask;
        let rim_exp = select(3.2, 2.8, mode > 1.5);
        let edge = pow(omv, rim_exp) * smoothstep(0.58, 0.88, omv);
        let active_tint = select(rim_tint, spatial_rim_tint(base_lin, 0.12), mode > 1.5);
        rim_term = active_tint * (edge * rim_w * lighting_profile.rim_color_boost.w * up_mask * rim_dir_mask);
    }

    return base_lin * (amb_rgb + key_color * direct_weight)
        + base_lin * fill_bounce
        + spec_fresnel * (spec_lobe * key_color)
        + env_term
        + rim_term
        + base_lin * (total_emissive * 1.25);
}

fn spatial_tonemap_srgb(linear: vec3f) -> vec3f {
    let mapped = clamp(
        linear / (vec3f(1.) + 0.22 * max(linear, vec3f(0.))),
        vec3f(0.),
        vec3f(1.),
    );
    return pow(mapped, vec3f(1. / 2.2));
}

fn spatial_glass_alpha(
    base_a: f32,
    n: vec3f,
    view_dir: vec3f,
    two_sided: bool,
    roughness: f32,
    metallic: f32,
) -> f32 {
    if base_a >= 0.99 || roughness >= 0.35 || metallic >= 0.1 {
        return base_a;
    }
    let nlen = length(n);
    let vlen = length(view_dir);
    if nlen <= 1e-6 || vlen <= 1e-6 {
        return base_a;
    }
    let ndv_raw = dot(n / nlen, view_dir / vlen);
    let ndv = select(max(0.0, ndv_raw), abs(ndv_raw), two_sided);
    let omv = clamp(1.0 - ndv, 0.0, 1.0);
    let omv2 = omv * omv;
    let fresnel = 0.04 + 0.96 * (omv2 * omv2 * omv);
    return clamp(base_a + fresnel * (1.0 - base_a) * 0.65, 0.0, 1.0);
}

fn spatial_has_point_lights() -> bool {
    return point_lights.color_power[0].w > 0.0
        || point_lights.color_power[1].w > 0.0
        || point_lights.color_power[2].w > 0.0
        || point_lights.color_power[3].w > 0.0;
}

fn spatial_has_fog() -> bool {
    return point_lights.fog_range_mode.z > 0.5;
}

fn spatial_apply_fog(linear_rgb: vec3f, depth: f32, inv_w: f32, total_emissive: f32) -> vec3f {
    let mode = point_lights.fog_range_mode.z;
    if mode < 0.5 {
        return linear_rgb;
    }
    let clip_near = point_lights.fog_depth_decode.x;
    let inv_scale = point_lights.fog_depth_decode.y;
    let clip_bias = point_lights.fog_depth_decode.z;
    let z_cam = clip_near - (depth - clip_bias) * inv_scale / max(inv_w, 1e-6);
    let cam_dist = max(0.0, point_lights.fog_range_mode.w - z_cam);
    var fog_f = 0.0;
    if mode < 1.5 {
        fog_f = smoothstep(point_lights.fog_range_mode.x, point_lights.fog_range_mode.y, cam_dist);
    } else {
        let d = cam_dist * point_lights.fog_color_density.w;
        fog_f = clamp(1.0 - exp(-(d * d)), 0.0, 1.0);
    }
    // Emissive punch-through so neon signs and bulbs shine through atmospheric haze.
    fog_f = fog_f / (1.0 + max(total_emissive, 0.0) * 0.6);
    return mix(linear_rgb, point_lights.fog_color_density.rgb, fog_f);
}

fn spatial_eval_point_lights(
    base_lin: vec3f,
    world_pos: vec3f,
    world_normal: vec3f,
    world_view_dir: vec3f,
    two_sided: bool,
    metallic: f32,
    roughness: f32,
) -> vec3f {
    if !spatial_has_point_lights() {
        return vec3f(0.0);
    }
    let nlen = length(world_normal);
    if nlen <= 1e-6 {
        return vec3f(0.0);
    }
    let n = world_normal / nlen;
    let vlen = max(length(world_view_dir), 1e-6);
    let v = world_view_dir / vlen;
    let m = clamp(metallic, 0.0, 1.0);
    let r = clamp(roughness, 0.04, 1.0);
    let smoothness = 1.0 - r;
    let smooth2 = smoothness * smoothness;
    let mode = lighting_profile.shadow_ao.w;
    let shininess = select(
        mix(mix(6.0, 56.0, smooth2), mix(16.0, 240.0, smooth2), m),
        mix(mix(6.0, 48.0, smooth2), mix(16.0, 240.0, smooth2), m),
        mode < 0.5,
    );
    let f0 = mix(vec3f(0.04), base_lin * 0.88 + vec3f(0.12), m);
    let spec_energy = mix(0.32, 1.85, m) * smooth2 * lighting_profile.energy.w;
    let diff_scale = mix(0.78, 0.28, m);

    var total = vec3f(0.0);
    for (var i = 0u; i < 4u; i = i + 1u) {
        let pr = point_lights.pos_radius[i];
        let cp = point_lights.color_power[i];
        if cp.w <= 0.0 || pr.w <= 0.0 {
            continue;
        }
        let to_l = pr.xyz - world_pos;
        let dist_sq = dot(to_l, to_l);
        let w = clamp(1.0 - dist_sq * pr.w, 0.0, 1.0);
        if w <= 0.0 {
            continue;
        }
        let l = to_l / max(sqrt(dist_sq), 1e-6);
        let spot_dir = point_lights.spot_dir_outer[i];
        var spot = 1.0;
        if spot_dir.w > -1.0 {
            let cos_inner = max(point_lights.spot_inner[i], spot_dir.w + 1e-4);
            let cos_theta = dot(-l, spot_dir.xyz);
            spot = smoothstep(spot_dir.w, cos_inner, cos_theta);
            if spot <= 0.0 {
                continue;
            }
        }
        let atten = ((w * w) / (1.0 + dist_sq * pr.w * 2.0)) * cp.w * spot;
        let ndl = dot(n, l);
        let lit = select(max(0.0, ndl), abs(ndl), two_sided);
        let h_raw = l + v;
        let h = h_raw / max(length(h_raw), 1e-6);
        let ndh_raw = dot(n, h);
        let ndh = select(max(0.0, ndh_raw), abs(ndh_raw), two_sided);
        let omh = clamp(1.0 - ndh, 0.0, 1.0);
        let omh2 = omh * omh;
        let spec_fresnel = f0 + (vec3f(1.0) - f0) * (omh2 * omh2 * omh);
        let spec_gate = smoothstep(0.0, 0.12, lit);
        let spec_lobe = pow(ndh, shininess) * spec_energy * spec_gate;
        let lc = cp.rgb * atten;
        total += base_lin * (lc * (diff_scale * lit)) + spec_fresnel * (spec_lobe * lc);
    }
    return total;
}
