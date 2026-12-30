struct ShadowVertex {
    @builtin(position) position: vec4f,
    @location(0) section_distance: vec4f,
}

@vertex fn vs(
    @location(0) pos: vec3f,
    @location(1) clip_sec: vec4f,
    @location(2) clip_x: vec4f,
    @location(3) clip_y: vec4f,
    @location(4) clip_z: vec4f,
    @location(5) sec0: vec4f,
    @location(6) sec1: vec4f,
    @location(7) sec2: vec4f,
    @location(8) sec3: vec4f,
    @location(9) flags: vec4f,
) -> ShadowVertex {
    let p = vec4f(pos, 1.0);
    let raw_sec = select(
        vec4f(
            dot(sec0, p),
            dot(sec1, p),
            dot(sec2, p),
            dot(sec3, p),
        ),
        clip_sec,
        flags.y > 0.5,
    );
    let sec = select(vec4f(1.0), raw_sec, flags.x > 0.5 || flags.y > 0.5);
    return ShadowVertex(
        vec4f(
            dot(clip_x, p),
            dot(clip_y, p),
            dot(clip_z, p),
            1.0,
        ),
        sec,
    );
}

@fragment fn fs(v: ShadowVertex) {
    if any(v.section_distance < vec4f(-1e-5)) {
        discard;
    }
}
