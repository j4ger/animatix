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

fn shade_material(base: vec3f, normal: vec3f, light_dir: vec3f, view_dir: vec3f, two_sided: bool, metallic: f32, roughness: f32, rim: f32) -> vec3f {
    let len = length(normal);
    if len <= 1e-6 {
        return base;
    }
    let n = normal / len;
    let ndl = dot(n, light_dir);
    let lit = select(max(0., ndl), abs(ndl), two_sided);
    if metallic <= 0.0 && roughness >= 0.999 && rim <= 0.0 {
        let shade = pow(.4 + .6 * lit, 1. / 2.2);
        return base * shade;
    }
    let vlen = max(length(view_dir), 1e-6);
    let v = view_dir / vlen;
    let ndv_raw = dot(n, v);
    let ndv = select(max(0., ndv_raw), abs(ndv_raw), two_sided);
    let h_raw = light_dir + v;
    let h = h_raw / max(length(h_raw), 1e-6);
    let ndh_raw = dot(n, h);
    let ndh = select(max(0., ndh_raw), abs(ndh_raw), two_sided);

    let base_lin = pow(clamp(base, vec3f(0.), vec3f(1.)), vec3f(2.2));
    let m = clamp(metallic, 0., 1.);
    let r = clamp(roughness, 0.04, 1.);
    let rim_w = clamp(rim, 0., 2.);
    let smoothness = 1. - r;
    let shininess = mix(8., 220., smoothness * smoothness);
    let spec_gate = smoothstep(0., 0.12, lit);
    let spec_lobe = pow(ndh, shininess) * mix(0.06, 1.65, smoothness) * spec_gate;

    let refl_y = clamp(2. * ndv * n.y - v.y, -1., 1.);
    let horizon = pow(1. - abs(refl_y), 3.0);
    let env_sky = mix(vec3f(0.04, 0.06, 0.11), vec3f(0.62, 0.72, 0.88), smoothstep(-0.3, 0.85, refl_y))
        + vec3f(0.18, 0.22, 0.30) * horizon;

    let diff_weight = mix(0.22 + 0.78 * lit, 0.06 + 0.28 * lit, m);
    let fresnel = pow(clamp(1. - ndv, 0., 1.), 3.0) * rim_w;
    let spec_tint = mix(vec3f(1.), base_lin * 0.82 + vec3f(0.18), m);
    let spec_scale = mix(0.55, 1.45, m);
    let env_scale = m * (0.18 + 0.58 * smoothness);
    let rim_tint = mix(vec3f(0.65, 0.82, 1.0), min(base_lin * 1.4 + vec3f(0.18), vec3f(1.)), 0.45);

    let linear = base_lin * diff_weight
        + spec_tint * (spec_lobe * spec_scale)
        + base_lin * env_sky * env_scale
        + rim_tint * fresnel;
    let mapped = clamp(linear / (vec3f(1.) + 0.22 * max(linear, vec3f(0.))), vec3f(0.), vec3f(1.));
    return pow(mapped, vec3f(1. / 2.2));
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
    var base = params.color.rgb;
    if params.material.x > 0. {
        var texel: vec3f;
        if params.material.y > 0. {
            texel = textureSampleGrad(base_color, base_sampler, v.uv, dx, dy).rgb;
        } else {
            texel = textureSampleLevel(base_color, base_sampler, v.uv, 0.).rgb;
        }
        base = base * texel;
    }
    if params.light.w > 0. {
        let lit_rgb = shade_material(
            base,
            v.normal,
            params.light.xyz,
            params.view_dir.xyz,
            params.material.z > 0.,
            params.material.w,
            params.surface.x,
            params.surface.y,
        );
        return vec4f(floor(clamp(lit_rgb, vec3f(0.), vec3f(1.)) * 255.) / 255., params.color.a);
    }
    if params.material.x > 0. {
        return vec4f(floor(clamp(base, vec3f(0.), vec3f(1.)) * 255.) / 255., params.color.a);
    }
    return params.color;
}
