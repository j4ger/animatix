struct ShadowDrawParams {
    clip_x: vec4f,
    clip_y: vec4f,
    clip_z: vec4f,
    sections: array<vec4f, 4>,
    flags: vec4f,
}

@group(0) @binding(0) var<uniform> draw_params: ShadowDrawParams;

struct ShadowVertex {
    @builtin(position) position: vec4f,
    @location(0) section_distance: vec4f,
}

@vertex fn vs(@location(0) pos: vec3f, @location(1) clip_sec: vec4f) -> ShadowVertex {
    let p = vec4f(pos, 1.0);
    let sec = select(
        vec4f(
            dot(draw_params.sections[0], p),
            dot(draw_params.sections[1], p),
            dot(draw_params.sections[2], p),
            dot(draw_params.sections[3], p),
        ),
        clip_sec,
        draw_params.flags.y > 0.5,
    );
    return ShadowVertex(
        vec4f(
            dot(draw_params.clip_x, p),
            dot(draw_params.clip_y, p),
            dot(draw_params.clip_z, p),
            1.0,
        ),
        sec,
    );
}

@fragment fn fs(v: ShadowVertex) {
    if (draw_params.flags.x > 0.5 || draw_params.flags.y > 0.5) && any(v.section_distance < vec4f(-1e-5)) {
        discard;
    }
}
