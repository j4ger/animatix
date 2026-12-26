// Closed-form orthographic & perspective ray-sphere / ray-cylinder CoC pre-pass shader.
// Matches `spatial_analytic.wgsl` ray intersection & depth projection, emitting
// `Rgba16Float` (signed_coc, d_norm, coverage=1.0, 1.0) and exact `@builtin(frag_depth)`.

struct AnalyticParams {
    ndc_tl_tr: vec4f,
    ndc_bl_br: vec4f,
    cam_tl_tr: vec4f,
    cam_bl_br: vec4f,
    depth_proj: vec4f,         // [clip_near, clip_scale, clip_bias, inverse_distance]
    color: vec4f,              // [r, g, b, a]
    light_cam: vec4f,
    material: vec4f,
    geom: vec4f,               // [shape_kind (0=sphere, 1=cylinder), radius, half_height, center_cam.z]
    center_world_cam_x: vec4f, // [world_center.x, world_center.y, world_center.z, center_cam.x]
    origin_local_cam_y: vec4f, // [origin_local.x, origin_local.y, origin_local.z, center_cam.y]
    right_local: vec4f,
    down_local: vec4f,
    eye_local: vec4f,
    pose_u: vec4f,
    pose_v_n_sign: vec4f,
}
@group(0) @binding(0) var<uniform> params: AnalyticParams;

struct Crop {
    x: vec4f,
    y: vec4f,
}
@group(0) @binding(1) var<uniform> crop: Crop;

struct CocParams {
    depth_decode: vec4f,
    focus_params: vec4f,
    depth_norm: vec4f,
}
@group(1) @binding(0) var<uniform> coc: CocParams;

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

struct CocFragment {
    @location(0) coc: vec4f,
    @builtin(frag_depth) depth: f32,
}

@fragment fn fs(v: Vertex) -> CocFragment {
    if crop.x.w != 0.0 {
        let pixel = vec3f(v.position.xy, 1.0);
        let local = vec2f(dot(crop.x.xyz, pixel), dot(crop.y.xyz, pixel));
        if any(local < vec2f(0.0)) || any(local >= vec2f(1.0)) { discard; }
    }
    if params.color.a <= 0.015 { discard; }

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

    if shape_kind < 0.5 {
        let center_cam = vec3f(
            params.center_world_cam_x.w,
            params.origin_local_cam_y.w,
            params.geom.w,
        );
        if inv_d <= 0.0 {
            let dxy = pt - center_cam.xy;
            let h2 = radius * radius - dot(dxy, dxy);
            if h2 < 0.0 { discard; }
            z_hit = center_cam.z + sqrt(h2);
        } else {
            let q = vec3f(pt.x - center_cam.x, pt.y - center_cam.y, -center_cam.z);
            let dir = vec3f(-pt.x * inv_d, -pt.y * inv_d, 1.0);
            let a = dot(dir, dir);
            let mid = -dot(q, dir) / a;
            let perp = q + dir * mid;
            let span_sq = (radius * radius - dot(perp, perp)) / a;
            if span_sq < 0.0 { discard; }
            z_hit = mid + sqrt(span_sq);
        }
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
    }

    let w_hit = 1.0 - inv_d * z_hit;
    if w_hit < (1.0 / 1024.0) { discard; }
    let depth = clamp(((clip_near - z_hit) * clip_scale) / w_hit + clip_bias, 0.0, 1.0);

    let signed_cam_depth = coc.focus_params.x - z_hit;
    let delta = signed_cam_depth - coc.focus_params.y;
    let out_dist = max(0.0, abs(delta) - coc.focus_params.z);
    let signed_coc = clamp(sign(delta) * out_dist * coc.focus_params.w, -1.0, 1.0);
    let d_norm = clamp((coc.depth_norm.x - z_hit) * coc.depth_norm.y, 0.0, 1.0);
    return CocFragment(vec4f(signed_coc, d_norm, 1.0, 1.0), depth);
}
