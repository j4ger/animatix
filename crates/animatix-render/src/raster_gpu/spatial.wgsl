struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
    @location(2) light: vec4f,
    @location(3) depth_radius: f32,
}
@group(0) @binding(0) var face: texture_2d<f32>;
@group(0) @binding(1) var face_sampler: sampler;
@vertex fn vs(@location(0) position: vec3f, @location(1) uv: vec2f, @location(2) color: vec4f,
              @location(3) light: vec4f, @location(4) depth_radius: f32) -> Vertex {
    return Vertex(vec4f(position, 1.), uv, color, light, depth_radius);
}
struct Fragment { @location(0) color: vec4f, @builtin(frag_depth) depth: f32 }
@fragment fn fs(v: Vertex) -> Fragment {
    var depth = v.position.z;
    var color = v.color;
    if v.depth_radius > 0. {
        let xy = v.uv * 2. - 1.;
        let zz = 1. - dot(xy, xy);
        if zz < 0. { discard; }
        let z = sqrt(zz);
        depth -= v.depth_radius * z;
        if v.light.w > 0. {
            let shade = pow(.4 + .6*max(0., dot(vec3f(xy,z),v.light.xyz)), 1./2.2);
            color = vec4f(floor(color.rgb*shade*255.) / 255., 1.);
        }
    } else {
        let ink = textureSampleLevel(face, face_sampler, v.uv, 0.);
        color = ink + color*(1.-ink.a);
    }
    return Fragment(color, clamp(depth,0.,1.));
}
