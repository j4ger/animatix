struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
    @location(2) light: vec4f,
    @location(3) params: vec4f,
    @location(4) section_distance: vec4f,
    @location(5) screen_uv_w: vec2f,
    @location(6) shadow_origin: vec4f,
    @location(7) shadow_u: vec4f,
    @location(8) shadow_v: vec4f,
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
              @location(7) uv_top: vec4f, @location(8) uv_bot: vec4f,
              @location(9) sec_tl: vec4f, @location(10) sec_tr: vec4f,
              @location(11) sec_bl: vec4f, @location(12) sec_br: vec4f,
              @location(13) shadow_origin: vec4f,
              @location(14) shadow_u: vec4f,
              @location(15) shadow_v: vec4f) -> Vertex {
    let corner = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[vertex];
    let position = array<vec4f, 4>(tl, tr, bl, br)[corner];
    let uv = array<vec2f, 4>(uv_top.xy, uv_top.zw, uv_bot.xy, uv_bot.zw)[corner];
    let section_distance = array<vec4f, 4>(sec_tl, sec_tr, sec_bl, sec_br)[corner];
    return Vertex(position, uv, color, light, params, section_distance, uv * position.w, shadow_origin, shadow_u, shadow_v);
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
            var sphere_shadow = 1.0;
            if v.shadow_origin.w > 1.5 {
                let cam_eye = cross(v.shadow_u.xyz, v.shadow_v.xyz);
                let world_n = v.shadow_u.xyz * xy.x + v.shadow_v.xyz * xy.y + cam_eye * z;
                let world_pos = v.shadow_origin.xyz + world_n * v.shadow_u.w;
                sphere_shadow = sample_shadow_pcf(world_pos, world_n);
            }
            let metallic = v.params.y;
            let roughness = v.params.z;
            let rim = v.params.w;
            if metallic <= 0.0 && roughness >= 0.999 && rim <= 0.0 {
                let shaded = spatial_legacy_diffuse(color.rgb, n, v.light.xyz, false, sphere_shadow);
                color = vec4f(floor(shaded * color.a * 255.) / 255., color.a);
            } else {
                let base_lin = pow(clamp(color.rgb, vec3f(0.), vec3f(1.)), vec3f(2.2));
                let v_dir = vec3f(0., 0., 1.);
                let ndv = z;
                let fresnel = pow(clamp(1. - ndv, 0., 1.), 3.0) * clamp(rim, 0., 2.);
                let rim_tint = spatial_rim_tint(base_lin, 0.45);
                let linear = spatial_pbr_linear(
                    base_lin,
                    n,
                    v.light.xyz,
                    v_dir,
                    ndv,
                    false,
                    metallic,
                    roughness,
                    rim_tint,
                    fresnel,
                    0.0,
                    -1.0,
                    sphere_shadow,
                );
                let gamma = spatial_tonemap_srgb(linear);
                color = vec4f(floor(gamma * color.a * 255.) / 255., color.a);
            }
        } else {
            color = vec4f(color.rgb * color.a, color.a);
        }
    } else if v.params.y >= 0. {
        let span = v.params.y;
        let screen_uv = v.screen_uv_w * v.position.w;
        let x = screen_uv.x*(span+2.)-1.;
        let along = clamp(x,0.,span);
        if v.light.w > 0. {
            let on_r = v.light.x;
            let period_r = max(v.light.y, 1e-6);
            let phase_r = v.light.z;
            let s_r = phase_r + x;
            let base_k = floor(s_r / period_r);
            let u = s_r - base_k * period_r;
            let k = select(base_k + 1., base_k, u <= on_r + 0.5 * (period_r - on_r));
            let dash_start = max(k * period_r, phase_r);
            let dash_end = min(k * period_r + on_r, phase_r + span);
            if dash_end <= dash_start { discard; }
            let clamped_s = clamp(s_r, dash_start, dash_end);
            let dash_delta = vec2f(s_r - clamped_s, screen_uv.y * 2. - 1.);
            if dot(dash_delta, dash_delta) > 1. { discard; }
            depth = mix(v.params.z, v.params.w, along / max(span, 1e-12)) - 1e-5;
        } else {
            let delta = vec2f(x-along,screen_uv.y*2.-1.);
            if dot(delta,delta)>1. { discard; }
            depth = mix(v.params.z,v.params.w,along/max(span,1e-12));
        }
        color = vec4f(color.rgb * color.a, color.a);
    } else if v.params.z > 0. {
        let ink = textureSampleLevel(face, face_sampler, v.uv, 0.);
        color = ink * v.color.a;
    } else {
        let ink = textureSampleLevel(face, face_sampler, v.uv, 0.);
        var face_rgb = color.rgb;
        if v.shadow_origin.w > 0.5 && v.light.w > 0.5 {
            let world_pos = v.shadow_origin.xyz + v.shadow_u.xyz * v.uv.x + v.shadow_v.xyz * v.uv.y;
            let raw_n = cross(v.shadow_u.xyz, v.shadow_v.xyz);
            let n_len = length(raw_n);
            let world_n = select(vec3f(0.0, 0.0, 1.0), (raw_n / n_len) * v.shadow_u.w, n_len > 1e-6);
            let face_shadow = sample_shadow_pcf(world_pos, world_n);
            face_rgb = mix(v.light.xyz, face_rgb, face_shadow);
        }
        color = ink + vec4f(face_rgb * color.a, color.a) * (1.-ink.a);
    }
    return Fragment(color, clamp(depth,0.,1.));
}
