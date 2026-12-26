struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
    @location(2) light: vec4f,
    @location(3) params: vec4f,
    @location(4) section_distance: vec4f,
    @location(5) screen_uv_w: vec2f,
}

@group(0) @binding(0) var face: texture_2d<f32>;
@group(0) @binding(1) var face_sampler: sampler;

struct Crop {
    x: vec4f,
    y: vec4f,
}
@group(0) @binding(2) var<uniform> crop: Crop;

struct CocParams {
    // [clip_near, inv_scale, clip_bias, inverse_distance]
    depth_decode: vec4f,
    // [ref_z, focus_depth, dof_range, inv_falloff]
    focus_params: vec4f,
    // [near_z, inv_near_minus_far, 0, 0]
    depth_norm: vec4f,
}
@group(1) @binding(0) var<uniform> coc: CocParams;

@vertex fn vs(
    @builtin(vertex_index) vertex: u32,
    @location(0) tl: vec4f,
    @location(1) tr: vec4f,
    @location(2) bl: vec4f,
    @location(3) br: vec4f,
    @location(4) color: vec4f,
    @location(5) light: vec4f,
    @location(6) params: vec4f,
    @location(7) uv_top: vec4f,
    @location(8) uv_bot: vec4f,
    @location(9) sec_tl: vec4f,
    @location(10) sec_tr: vec4f,
    @location(11) sec_bl: vec4f,
    @location(12) sec_br: vec4f,
    @location(13) _shadow_origin: vec4f,
    @location(14) _shadow_u: vec4f,
    @location(15) _shadow_v: vec3f,
) -> Vertex {
    let corner = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[vertex];
    let position = array<vec4f, 4>(tl, tr, bl, br)[corner];
    let uv = array<vec2f, 4>(uv_top.xy, uv_top.zw, uv_bot.xy, uv_bot.zw)[corner];
    let section_distance = array<vec4f, 4>(sec_tl, sec_tr, sec_bl, sec_br)[corner];
    return Vertex(position, uv, color, light, params, section_distance, uv * position.w);
}

struct Fragment {
    @location(0) out_coc: vec4f,
    @builtin(frag_depth) depth: f32,
}

@fragment fn fs(v: Vertex) -> Fragment {
    if crop.x.w != 0.0 {
        let pixel = vec3f(v.position.xy, 1.0);
        let local = vec2f(dot(crop.x.xyz, pixel), dot(crop.y.xyz, pixel));
        if any(local < vec2f(0.0)) || any(local >= vec2f(1.0)) { discard; }
    }
    if any(v.section_distance < vec4f(-1e-5)) { discard; }
    var depth = v.position.z;
    if v.params.x > 0.0 {
        let xy = v.uv * 2.0 - 1.0;
        let zz = 1.0 - dot(xy, xy);
        if zz < 0.0 { discard; }
        depth -= v.params.x * sqrt(zz);
    } else if v.params.y >= 0.0 {
        let span = v.params.y;
        let screen_uv = v.screen_uv_w * v.position.w;
        let x = screen_uv.x * (span + 2.0) - 1.0;
        let along = clamp(x, 0.0, span);
        if v.light.w > 0.0 {
            let on_r = v.light.x;
            let period_r = max(v.light.y, 1e-6);
            let phase_r = v.light.z;
            let s_r = phase_r + x;
            let base_k = floor(s_r / period_r);
            let u = s_r - base_k * period_r;
            let k = select(base_k + 1.0, base_k, u <= on_r + 0.5 * (period_r - on_r));
            let dash_start = max(k * period_r, phase_r);
            let dash_end = min(k * period_r + on_r, phase_r + span);
            if dash_end <= dash_start { discard; }
            let clamped_s = clamp(s_r, dash_start, dash_end);
            let dash_delta = vec2f(s_r - clamped_s, screen_uv.y * 2.0 - 1.0);
            if dot(dash_delta, dash_delta) > 1.0 { discard; }
            depth = mix(v.params.z, v.params.w, along / max(span, 1e-12)) - 1e-5;
        } else {
            let delta = vec2f(x - along, screen_uv.y * 2.0 - 1.0);
            if dot(delta, delta) > 1.0 { discard; }
            depth = mix(v.params.z, v.params.w, along / max(span, 1e-12));
        }
    } else if v.params.z > 0.0 {
        let ink = textureSampleLevel(face, face_sampler, v.uv, 0.0);
        if ink.a * v.color.a <= 0.015 { discard; }
    } else if v.color.a <= 0.015 {
        discard;
    }
    let z_cam = coc.depth_decode.x
        - (depth - coc.depth_decode.z) * coc.depth_decode.y / max(v.position.w, 1e-6);
    let signed_cam_depth = coc.focus_params.x - z_cam;
    let delta = signed_cam_depth - coc.focus_params.y;
    let out_dist = max(0.0, abs(delta) - coc.focus_params.z);
    let signed_coc = clamp(sign(delta) * out_dist * coc.focus_params.w, -1.0, 1.0);
    let d_norm = clamp((coc.depth_norm.x - z_cam) * coc.depth_norm.y, 0.0, 1.0);
    // Rgba16Float: r = signed_coc [-1, 1], g = d_norm [0, 1], b = coverage 1.0.
    return Fragment(vec4f(signed_coc, d_norm, 1.0, 1.0), depth);
}
