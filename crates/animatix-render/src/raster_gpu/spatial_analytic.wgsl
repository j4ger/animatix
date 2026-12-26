// Closed-form orthographic & perspective ray-sphere and ray-cylinder shaders.
// Concatenated after `spatial_pbr.wgsl` (`@group(1)` shadow/lighting/point_lights/fog).

struct AnalyticParams {
    ndc_tl_tr: vec4f,          // [tl.x, tl.y, tr.x, tr.y]
    ndc_bl_br: vec4f,          // [bl.x, bl.y, br.x, br.y]
    cam_tl_tr: vec4f,          // [tl_cam.x, tl_cam.y, tr_cam.x, tr_cam.y]
    cam_bl_br: vec4f,          // [bl_cam.x, bl_cam.y, br_cam.x, br_cam.y]
    depth_proj: vec4f,         // [clip_near, clip_scale, clip_bias, inverse_distance]
    color: vec4f,              // [r, g, b, a]
    light_cam: vec4f,          // [lx, ly, lz, is_lit]
    material: vec4f,           // [metallic, roughness, rim, emissive]
    geom: vec4f,               // [shape_kind (0=sphere, 1=cylinder), radius, half_height, center_cam.z]
    center_world_cam_x: vec4f, // [world_center.x, world_center.y, world_center.z, center_cam.x]
    origin_local_cam_y: vec4f, // [origin_local.x, origin_local.y, origin_local.z, center_cam.y]
    right_local: vec4f,        // [right_l.x, right_l.y, right_l.z, 0] (sphere: camera_right)
    down_local: vec4f,         // [down_l.x, down_l.y, down_l.z, 0]    (sphere: camera_down)
    eye_local: vec4f,          // [eye_l.x, eye_l.y, eye_l.z, 0]       (sphere: camera_eye)
    pose_u: vec4f,             // [u.x, u.y, u.z, 0]
    pose_v_n_sign: vec4f,      // [v.x, v.y, v.z, det_sign]
}

@group(0) @binding(0) var<uniform> params: AnalyticParams;

struct Crop {
    x: vec4f,
    y: vec4f,
}
@group(0) @binding(1) var<uniform> crop: Crop;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) cam_xy: vec2f,
}

@vertex fn vs(@builtin(vertex_index) vertex: u32) -> Vertex {
    let corner = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[vertex];
    let ndc = array<vec2f, 4>(
        params.ndc_tl_tr.xy,
        params.ndc_tl_tr.zw,
        params.ndc_bl_br.xy,
        params.ndc_bl_br.zw,
    )[corner];
    let cam_xy = array<vec2f, 4>(
        params.cam_tl_tr.xy,
        params.cam_tl_tr.zw,
        params.cam_bl_br.xy,
        params.cam_bl_br.zw,
    )[corner];
    return Vertex(vec4f(ndc, 0.5, 1.0), cam_xy);
}

struct Fragment {
    @location(0) color: vec4f,
    @builtin(frag_depth) depth: f32,
}

@fragment fn fs(v: Vertex) -> Fragment {
    if crop.x.w != 0.0 {
        let pixel = vec3f(v.position.xy, 1.0);
        let local = vec2f(dot(crop.x.xyz, pixel), dot(crop.y.xyz, pixel));
        if any(local < vec2f(0.0)) || any(local >= vec2f(1.0)) { discard; }
    }

    let clip_near = params.depth_proj.x;
    let clip_scale = params.depth_proj.y;
    let clip_bias = params.depth_proj.z;
    let inv_d = params.depth_proj.w;
    let shape_kind = params.geom.x;
    let radius = params.geom.y;
    let half_height = params.geom.z;
    if radius <= 1e-7 { discard; }

    let pt = v.cam_xy;
    var z_hit = 0.0;
    var n_cam = vec3f(0.0, 0.0, 1.0);
    var world_pos = vec3f(0.0);
    var world_n = vec3f(0.0, 0.0, 1.0);
    var world_v = vec3f(0.0, 0.0, 1.0);

    if shape_kind < 0.5 {
        let center_cam = vec3f(
            params.center_world_cam_x.w,
            params.origin_local_cam_y.w,
            params.geom.w,
        );
        let cam_right = params.right_local.xyz;
        let cam_down = params.down_local.xyz;
        let cam_eye = params.eye_local.xyz;
        if inv_d <= 0.0 {
            let dxy = pt - center_cam.xy;
            let h2 = radius * radius - dot(dxy, dxy);
            if h2 < 0.0 { discard; }
            let h = sqrt(h2);
            z_hit = center_cam.z + h;
            n_cam = normalize(vec3f(dxy.x, dxy.y, h));
        } else {
            let q = vec3f(pt.x - center_cam.x, pt.y - center_cam.y, -center_cam.z);
            let dir = vec3f(-pt.x * inv_d, -pt.y * inv_d, 1.0);
            let a = dot(dir, dir);
            let mid = -dot(q, dir) / a;
            let perp = q + dir * mid;
            let span_sq = (radius * radius - dot(perp, perp)) / a;
            if span_sq < 0.0 { discard; }
            z_hit = mid + sqrt(span_sq);
            n_cam = normalize(q + dir * z_hit);
        }
        world_n = normalize(cam_right * n_cam.x + cam_down * n_cam.y + cam_eye * n_cam.z);
        world_pos = params.center_world_cam_x.xyz + world_n * radius;
        world_v = cam_eye;
    } else {
        if half_height < 0.0 { discard; }
        let cam_ref = vec2f(params.center_world_cam_x.w, params.origin_local_cam_y.w);
        let origin_l = params.origin_local_cam_y.xyz;
        let right_l = params.right_local.xyz;
        let down_l = params.down_local.xyz;
        let eye_l = params.eye_local.xyz;
        let dpt = pt - cam_ref;
        let o_l = origin_l + right_l * dpt.x + down_l * dpt.y;
        let screen_l = right_l * pt.x + down_l * pt.y;
        let d_l = eye_l - screen_l * inv_d;

        let a_xy = d_l.x * d_l.x + d_l.y * d_l.y;
        let r2 = radius * radius;
        var radial_lo = -1e30;
        var radial_hi = 1e30;
        if a_xy <= 1e-12 {
            if o_l.x * o_l.x + o_l.y * o_l.y > r2 { discard; }
        } else {
            let cross_xy = o_l.x * d_l.y - o_l.y * d_l.x;
            let disc = a_xy * r2 - cross_xy * cross_xy;
            if disc < 0.0 { discard; }
            let mid = -(o_l.x * d_l.x + o_l.y * d_l.y) / a_xy;
            let span = sqrt(disc) / a_xy;
            radial_lo = mid - span;
            radial_hi = mid + span;
        }

        var axial_lo = -1e30;
        var axial_hi = 1e30;
        let dz_sign = select(-1.0, 1.0, d_l.z >= 0.0);
        if abs(d_l.z) <= 1e-7 {
            if abs(o_l.z) > half_height { discard; }
        } else {
            axial_lo = (-dz_sign * half_height - o_l.z) / d_l.z;
            axial_hi = (dz_sign * half_height - o_l.z) / d_l.z;
        }

        let back = max(radial_lo, axial_lo);
        let front = min(radial_hi, axial_hi);
        if back > front { discard; }
        z_hit = front;

        let hit_local = o_l + d_l * z_hit;
        let is_cap = axial_hi <= radial_hi;
        let n_local = select(
            normalize(vec3f(hit_local.x, hit_local.y, 0.0)),
            vec3f(0.0, 0.0, dz_sign),
            is_cap,
        );
        let u_w = params.pose_u.xyz;
        let v_w = params.pose_v_n_sign.xyz;
        let n_w = cross(u_w, v_w) * params.pose_v_n_sign.w;
        world_n = normalize(u_w * n_local.x + v_w * n_local.y + n_w * n_local.z);
        world_pos = params.center_world_cam_x.xyz + u_w * hit_local.x + v_w * hit_local.y + n_w * hit_local.z;
        n_cam = normalize(vec3f(dot(right_l, n_local), dot(down_l, n_local), dot(eye_l, n_local)));
        world_v = normalize(u_w * eye_l.x + v_w * eye_l.y + n_w * eye_l.z);
    }

    let w_hit = 1.0 - inv_d * z_hit;
    if w_hit < (1.0 / 1024.0) { discard; }
    let depth = clamp(((clip_near - z_hit) * clip_scale) / w_hit + clip_bias, 0.0, 1.0);
    let inv_w = 1.0 / w_hit;

    var color = params.color;
    let emissive = params.material.w;
    if params.light_cam.w > 0.5 {
        let metallic = params.material.x;
        let roughness = params.material.y;
        let rim = params.material.z;
        let shadow = sample_shadow_pcf(world_pos, world_n);
        let has_pl = spatial_has_point_lights();
        let has_fog = spatial_has_fog();
        let v_dir = vec3f(0.0, 0.0, 1.0);
        let out_a = spatial_glass_alpha(color.a, n_cam, v_dir, false, roughness, metallic);
        if metallic <= 0.0 && roughness >= 0.999 && rim <= 0.0 && emissive <= 0.0 && lighting_profile.shadow_ao.w < 0.5 && !has_pl && !has_fog {
            let shaded = spatial_legacy_diffuse(color.rgb, n_cam, params.light_cam.xyz, false, shadow);
            color = vec4f(floor(shaded * out_a * 255.0) / 255.0, out_a);
        } else {
            let base_lin = pow(clamp(color.rgb, vec3f(0.0), vec3f(1.0)), vec3f(2.2));
            let ndv = clamp(n_cam.z, 0.0, 1.0);
            let rim_w = clamp(rim, 0.0, 2.0);
            let rim_tint = spatial_rim_tint(base_lin, 0.45);
            var linear = spatial_pbr_linear(
                base_lin,
                n_cam,
                params.light_cam.xyz,
                v_dir,
                ndv,
                false,
                metallic,
                roughness,
                rim_tint,
                rim_w,
                emissive,
                -1.0,
                shadow,
            );
            if has_pl {
                linear += spatial_eval_point_lights(
                    base_lin,
                    world_pos,
                    world_n,
                    world_v,
                    false,
                    metallic,
                    roughness,
                );
            }
            if has_fog {
                linear = spatial_apply_fog(linear, depth, inv_w, emissive);
            }
            let gamma = spatial_tonemap_srgb(linear);
            color = vec4f(floor(gamma * out_a * 255.0) / 255.0, out_a);
        }
    } else {
        var s_rgb = color.rgb;
        if emissive > 0.0 || spatial_has_fog() {
            var s_lin = pow(clamp(s_rgb, vec3f(0.0), vec3f(1.0)), vec3f(2.2)) * (1.0 + max(emissive, 0.0) * 1.25);
            if spatial_has_fog() {
                s_lin = spatial_apply_fog(s_lin, depth, inv_w, emissive);
            }
            s_rgb = spatial_tonemap_srgb(s_lin);
        }
        color = vec4f(s_rgb * color.a, color.a);
    }

    return Fragment(color, depth);
}
