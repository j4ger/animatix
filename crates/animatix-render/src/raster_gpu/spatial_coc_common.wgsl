// Shared Crop, CoC uniform, and Circle-of-Confusion math concatenated into
// `spatial_coc_quad.wgsl`, `spatial_coc_analytic.wgsl`, and `spatial_coc_mesh.wgsl`.

struct Crop {
    x: vec4f,
    y: vec4f,
}

struct CocParams {
    // [clip_near, inv_scale, clip_bias, inverse_distance]
    depth_decode: vec4f,
    // [ref_z, focus_depth, dof_range, inv_falloff]
    focus_params: vec4f,
    // [near_z, inv_near_minus_far, 0, 0]
    depth_norm: vec4f,
}
@group(1) @binding(0) var<uniform> coc: CocParams;

fn spatial_crop_discard(pos_xy: vec2f, c: Crop) -> bool {
    if c.x.w != 0.0 {
        let pixel = vec3f(pos_xy, 1.0);
        let local = vec2f(dot(c.x.xyz, pixel), dot(c.y.xyz, pixel));
        if any(local < vec2f(0.0)) || any(local >= vec2f(1.0)) {
            return true;
        }
    }
    return false;
}

fn spatial_coc_from_z_cam(z_cam: f32) -> vec4f {
    let signed_cam_depth = coc.focus_params.x - z_cam;
    let delta = signed_cam_depth - coc.focus_params.y;
    let out_dist = max(0.0, abs(delta) - coc.focus_params.z);
    let signed_coc = clamp(sign(delta) * out_dist * coc.focus_params.w, -1.0, 1.0);
    let d_norm = clamp((coc.depth_norm.x - z_cam) * coc.depth_norm.y, 0.0, 1.0);
    // Rgba16Float: r = signed_coc [-1, 1], g = d_norm [0, 1], b = coverage 1.0.
    return vec4f(signed_coc, d_norm, 1.0, 1.0);
}

fn spatial_coc_from_depth(depth: f32, inv_w: f32) -> vec4f {
    let z_cam = coc.depth_decode.x
        - (depth - coc.depth_decode.z) * coc.depth_decode.y / max(inv_w, 1e-6);
    return spatial_coc_from_z_cam(z_cam);
}
