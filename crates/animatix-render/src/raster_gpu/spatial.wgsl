struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
    @location(2) light: vec4f,
    @location(3) params: vec4f,
}
@group(0) @binding(0) var face: texture_2d<f32>;
@group(0) @binding(1) var face_sampler: sampler;
@vertex fn vs(@builtin(vertex_index) vertex: u32,
              @location(0) tl: vec3f, @location(1) tr: vec3f,
              @location(2) bl: vec3f, @location(3) br: vec3f,
              @location(4) color: vec4f, @location(5) light: vec4f,
              @location(6) params: vec4f) -> Vertex {
    let corner = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[vertex];
    let position = array<vec3f, 4>(tl, tr, bl, br)[corner];
    let uv = vec2f(f32(corner % 2u), f32(corner / 2u));
    return Vertex(vec4f(position, 1.), uv, color, light, params);
}
struct Fragment { @location(0) color: vec4f, @builtin(frag_depth) depth: f32 }
@fragment fn fs(v: Vertex) -> Fragment {
    var depth = v.position.z;
    var color = v.color;
    if v.params.x > 0. {
        let xy = v.uv * 2. - 1.;
        let zz = 1. - dot(xy, xy);
        if zz < 0. { discard; }
        let z = sqrt(zz);
        depth -= v.params.x * z;
        if v.light.w > 0. {
            let shade = pow(.4 + .6*max(0., dot(vec3f(xy,z),v.light.xyz)), 1./2.2);
            color = vec4f(floor(color.rgb*shade*255.) / 255., 1.);
        }
    } else if v.params.y >= 0. {
        let span = v.params.y;
        let x = v.uv.x*(span+2.)-1.;
        let along = clamp(x,0.,span);
        let delta = vec2f(x-along,v.uv.y*2.-1.);
        if dot(delta,delta)>1. { discard; }
        depth = mix(v.params.z,v.params.w,along/max(span,1e-12));
    } else {
        let ink = textureSampleLevel(face, face_sampler, v.uv, 0.);
        color = ink + color*(1.-ink.a);
    }
    return Fragment(color, clamp(depth,0.,1.));
}
