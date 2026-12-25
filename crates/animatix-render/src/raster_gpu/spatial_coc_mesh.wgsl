struct Params {
    x: vec4f,
    y: vec4f,
    z: vec4f,
    w: vec4f,
    color: vec4f,
    light: vec4f,
    material: vec4f,
    surface: vec4f,
    view_dir: vec4f,
    sections: array<vec4f, 4>,
    extra: vec4f,
    wireframe_color: vec4f,
    world_x: vec4f,
    world_y: vec4f,
    world_z: vec4f,
}
@group(0) @binding(0) var<uniform> params: Params;

struct Crop {
    x: vec4f,
    y: vec4f,
}
@group(0) @binding(3) var<uniform> crop: Crop;

struct CocParams {
    depth_decode: vec4f,
    focus_params: vec4f,
    depth_norm: vec4f,
}
@group(1) @binding(0) var<uniform> coc: CocParams;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) section_distance: vec4f,
}

@vertex fn vs(
    @location(0) pos: vec3f,
    @location(1) _normal: vec3f,
    @location(2) _uv: vec2f,
) -> Vertex {
    let p = vec4f(pos, 1.0);
    return Vertex(
        vec4f(dot(params.x, p), dot(params.y, p), dot(params.z, p), dot(params.w, p)),
        vec4f(
            dot(params.sections[0], p),
            dot(params.sections[1], p),
            dot(params.sections[2], p),
            dot(params.sections[3], p),
        ),
    );
}

@fragment fn fs(v: Vertex) -> @location(0) vec4f {
    if crop.x.w != 0.0 {
        let pixel = vec3f(v.position.xy, 1.0);
        let local = vec2f(dot(crop.x.xyz, pixel), dot(crop.y.xyz, pixel));
        if any(local < vec2f(0.0)) || any(local >= vec2f(1.0)) { discard; }
    }
    if any(v.section_distance < vec4f(-1e-5)) { discard; }
    if params.color.a <= 0.015 { discard; }
    let depth = v.position.z;
    let z_cam = coc.depth_decode.x
        - (depth - coc.depth_decode.z) * coc.depth_decode.y / max(v.position.w, 1e-6);
    let signed_cam_depth = coc.focus_params.x - z_cam;
    let delta = signed_cam_depth - coc.focus_params.y;
    let out_dist = max(0.0, abs(delta) - coc.focus_params.z);
    let signed_coc = clamp(sign(delta) * out_dist * coc.focus_params.w, -1.0, 1.0);
    let d_norm = clamp((coc.depth_norm.x - z_cam) * coc.depth_norm.y, 0.0, 1.0);
    // Rgba16Float: r = signed_coc [-1, 1], g = d_norm [0, 1], b = coverage 1.0.
    return vec4f(signed_coc, d_norm, 1.0, 1.0);
}
