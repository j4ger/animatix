struct Params {
    x: vec4f,
    y: vec4f,
    z: vec4f,
    w: vec4f,
    color: vec4f,
    light: vec4f,
    material: vec4f,
    sections: array<vec4f, 4>,
}
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var base_color: texture_2d<f32>;
@group(0) @binding(2) var base_sampler: sampler;

struct Crop {
    x: vec4f,
    y: vec4f,
}
@group(0) @binding(3) var<uniform> crop: Crop;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) normal: vec3f,
    @location(1) uv: vec2f,
    @location(2) section_distance: vec4f,
}
@vertex fn vs(@location(0) pos: vec3f, @location(1) normal: vec3f, @location(2) uv: vec2f) -> Vertex {
    let p = vec4f(pos, 1.);
    return Vertex(
        vec4f(dot(params.x, p), dot(params.y, p), dot(params.z, p), dot(params.w, p)),
        normal,
        uv,
        vec4f(
            dot(params.sections[0], p),
            dot(params.sections[1], p),
            dot(params.sections[2], p),
            dot(params.sections[3], p)));
}
@fragment fn fs(v: Vertex) -> @location(0) vec4f {
    // Measure the footprint on the actual raster grid before any lane is discarded.
    var dx = vec2f(0.);
    var dy = vec2f(0.);
    if params.material.y > 0. {
        dx = dpdx(v.uv);
        dy = dpdy(v.uv);
    }
    if crop.x.w != 0.0 {
        let pixel = vec3f(v.position.xy, 1.0);
        let local = vec2f(dot(crop.x.xyz, pixel), dot(crop.y.xyz, pixel));
        if any(local < vec2f(0.0)) || any(local >= vec2f(1.0)) { discard; }
    }
    if any(v.section_distance < vec4f(-1e-5)) {
        discard;
    }
    var color = params.color;
    if params.light.w > 0. {
        let len = length(v.normal);
        let ndl = select(0., dot(v.normal / len, params.light.xyz), len > 1e-6);
        let lit = select(max(0., ndl), abs(ndl), params.material.z > 0.);
        let shade = pow(.4 + .6 * lit, 1. / 2.2);
        color = vec4f(color.rgb * shade, color.a);
    }
    if params.material.x > 0. {
        var texel: vec3f;
        if params.material.y > 0. {
            texel = textureSampleGrad(base_color, base_sampler, v.uv, dx, dy).rgb;
        } else {
            texel = textureSampleLevel(base_color, base_sampler, v.uv, 0.).rgb;
        }
        let rgb = color.rgb * texel;
        return vec4f(floor(clamp(rgb, vec3f(0.), vec3f(1.)) * 255.) / 255., color.a);
    }
    if params.light.w > 0. {
        return vec4f(floor(color.rgb * 255.) / 255., color.a);
    }
    return color;
}
