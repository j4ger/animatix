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

@group(0) @binding(3) var<uniform> crop: Crop;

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
    if spatial_crop_discard(v.position.xy, crop) { discard; }
    if any(v.section_distance < vec4f(-1e-5)) { discard; }
    if params.color.a <= 0.015 { discard; }
    return spatial_coc_from_depth(v.position.z, v.position.w);
}
