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
@vertex fn vs(@builtin(vertex_index) vertex: u32,
              @location(0) tl: vec4f, @location(1) tr: vec4f,
              @location(2) bl: vec4f, @location(3) br: vec4f,
              @location(4) color: vec4f, @location(5) light: vec4f,
              @location(6) params: vec4f,
              @location(7) clip_tl: vec3f, @location(8) clip_tr: vec3f,
              @location(9) clip_bl: vec3f, @location(10) clip_br: vec3f,
              @location(11) section0: vec4f, @location(12) section1: vec4f,
              @location(13) section2: vec4f, @location(14) section3: vec4f) -> Vertex {
    let corner = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[vertex];
    let position = array<vec4f, 4>(tl, tr, bl, br)[corner];
    let clip_position = array<vec3f, 4>(clip_tl, clip_tr, clip_bl, clip_br)[corner];
    let section_distance = vec4f(
        dot(section0.xyz, clip_position) + section0.w,
        dot(section1.xyz, clip_position) + section1.w,
        dot(section2.xyz, clip_position) + section2.w,
        dot(section3.xyz, clip_position) + section3.w);
    let uv = vec2f(f32(corner % 2u), f32(corner / 2u));
    return Vertex(position, uv, color, light, params, section_distance, uv * position.w);
}
struct Fragment { @location(0) color: vec4f, @builtin(frag_depth) depth: f32 }
@fragment fn fs(v: Vertex) -> Fragment {
    if crop.x.w != 0.0 {
        let pixel = vec3f(v.position.xy, 1.0);
        let local = vec2f(dot(crop.x.xyz, pixel), dot(crop.y.xyz, pixel));
        if any(local < vec2f(0.0)) || any(local >= vec2f(1.0)) { discard; }
    }
    if any(v.section_distance < vec4f(-1e-5)) { discard; }
    var depth = v.position.z;
    var color = v.color;
    if v.params.x > 0. {
        let xy = v.uv * 2. - 1.;
        let zz = 1. - dot(xy, xy);
        if zz < 0. { discard; }
        let z = sqrt(zz);
        depth -= v.params.x * z;
        if v.light.w > 0. {
            let n = vec3f(xy, z);
            let lit = max(0., dot(n, v.light.xyz));
            let metallic = v.params.y;
            let roughness = v.params.z;
            let rim = v.params.w;
            if metallic <= 0.0 && roughness >= 0.999 && rim <= 0.0 {
                let shade = pow(.4 + .6 * lit, 1. / 2.2);
                color = vec4f(floor(color.rgb * shade * 255.) / 255., 1.);
            } else {
                let v_dir = vec3f(0., 0., 1.);
                let ndv = z;
                let h = normalize(v.light.xyz + v_dir);
                let ndh = max(0., dot(n, h));
                let base_lin = pow(clamp(color.rgb, vec3f(0.), vec3f(1.)), vec3f(2.2));
                let m = clamp(metallic, 0., 1.);
                let r = clamp(roughness, 0.04, 1.);
                let rim_w = clamp(rim, 0., 2.);
                let smoothness = 1. - r;
                let shininess = mix(8., 220., smoothness * smoothness);
                let spec_gate = smoothstep(0., 0.12, lit);
                let spec_lobe = pow(ndh, shininess) * mix(0.06, 1.65, smoothness) * spec_gate;
                let refl_y = clamp(2. * ndv * (-n.y), -1., 1.);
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
                let gamma = pow(mapped, vec3f(1. / 2.2));
                color = vec4f(floor(gamma * 255.) / 255., 1.);
            }
        }
    } else if v.params.y >= 0. {
        let span = v.params.y;
        let screen_uv = v.screen_uv_w * v.position.w;
        let x = screen_uv.x*(span+2.)-1.;
        let along = clamp(x,0.,span);
        let delta = vec2f(x-along,screen_uv.y*2.-1.);
        if dot(delta,delta)>1. { discard; }
        depth = mix(v.params.z,v.params.w,along/max(span,1e-12));
    } else {
        let ink = textureSampleLevel(face, face_sampler, v.uv, 0.);
        color = ink + vec4f(color.rgb * color.a, color.a) * (1.-ink.a);
    }
    return Fragment(color, clamp(depth,0.,1.));
}
