struct Params {
    material: vec4f,
    surface: vec4f,
    sections: array<vec4f, 4>,
    extra: vec4f,
    wireframe_color: vec4f,
    section_cap_color: vec4f,
}
@group(0) @binding(0) var<uniform> params: Params;

@group(0) @binding(3) var<uniform> crop: Crop;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) section_distance: vec4f,
    @location(1) @interpolate(flat) alpha: f32,
}

@vertex fn vs(
    @location(0) pos: vec3f,
    @location(1) _normal: vec3f,
    @location(2) _uv: vec2f,
    @location(3) row_x: vec4f,
    @location(4) row_y: vec4f,
    @location(5) row_z: vec4f,
    @location(6) row_w: vec4f,
    @location(10) color: vec4f,
) -> Vertex {
    let p = vec4f(pos, 1.0);
    return Vertex(
        vec4f(dot(row_x, p), dot(row_y, p), dot(row_z, p), dot(row_w, p)),
        vec4f(
            dot(params.sections[0], p),
            dot(params.sections[1], p),
            dot(params.sections[2], p),
            dot(params.sections[3], p),
        ),
        color.a,
    );
}

@fragment fn fs(v: Vertex) -> @location(0) vec4f {
    if spatial_crop_discard(v.position.xy, crop) { discard; }
    if any(v.section_distance < vec4f(-1e-5)) { discard; }
    if v.alpha <= 0.015 { discard; }
    return spatial_coc_from_depth(v.position.z, v.position.w);
}
