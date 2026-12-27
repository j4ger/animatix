struct Uniforms {
    progress: f32,
    transition_type: u32,
    aspect: f32,
    visibility_boundary: f32,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@group(0) @binding(0) var from_texture: texture_2d<f32>;
@group(0) @binding(1) var to_texture: texture_2d<f32>;
@group(0) @binding(2) var texture_sampler: sampler;
@group(0) @binding(3) var<uniform> uniforms: Uniforms;

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var positions = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
    );
    var uvs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(1.0, 0.0),
    );
    var out: VertexOutput;
    out.position = vec4<f32>(positions[vertex_index], 0.0, 1.0);
    out.uv = uvs[vertex_index];
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    if (uniforms.progress <= 0.0) {
        return textureSampleLevel(from_texture, texture_sampler, in.uv, 0.0);
    }
    if (uniforms.progress >= 1.0) {
        return textureSampleLevel(to_texture, texture_sampler, in.uv, 0.0);
    }
    let feather = uniforms.visibility_boundary;
    var alpha: f32 = uniforms.progress;
    switch uniforms.transition_type {
        case 0u: {
            alpha = select(0.0, 1.0, uniforms.progress >= uniforms.visibility_boundary);
        }
        case 1u: {
            alpha = uniforms.progress;
        }
        case 2u: {
            alpha = 1.0 - smoothstep(uniforms.progress - feather, uniforms.progress + feather, in.uv.x);
        }
        case 3u: {
            alpha = smoothstep(1.0 - uniforms.progress - feather, 1.0 - uniforms.progress + feather, in.uv.x);
        }
        case 4u: {
            alpha = 1.0 - smoothstep(uniforms.progress - feather, uniforms.progress + feather, in.uv.y);
        }
        case 5u: {
            alpha = smoothstep(1.0 - uniforms.progress - feather, 1.0 - uniforms.progress + feather, in.uv.y);
        }
        case 6u: {
            let p = uniforms.progress;
            let uv_from = in.uv + vec2<f32>(p, 0.0);
            let uv_to = in.uv - vec2<f32>(1.0 - p, 0.0);
            if (uv_from.x <= 1.0) {
                return textureSampleLevel(from_texture, texture_sampler, uv_from, 0.0);
            } else {
                return textureSampleLevel(to_texture, texture_sampler, uv_to, 0.0);
            }
        }
        case 7u: {
            let p = uniforms.progress;
            let uv_from = in.uv - vec2<f32>(p, 0.0);
            let uv_to = in.uv + vec2<f32>(1.0 - p, 0.0);
            if (uv_from.x >= 0.0) {
                return textureSampleLevel(from_texture, texture_sampler, uv_from, 0.0);
            } else {
                return textureSampleLevel(to_texture, texture_sampler, uv_to, 0.0);
            }
        }
        case 8u: {
            let p = uniforms.progress;
            let uv_from = in.uv + vec2<f32>(0.0, p);
            let uv_to = in.uv - vec2<f32>(0.0, 1.0 - p);
            if (uv_from.y <= 1.0) {
                return textureSampleLevel(from_texture, texture_sampler, uv_from, 0.0);
            } else {
                return textureSampleLevel(to_texture, texture_sampler, uv_to, 0.0);
            }
        }
        case 9u: {
            let p = uniforms.progress;
            let uv_from = in.uv - vec2<f32>(0.0, p);
            let uv_to = in.uv + vec2<f32>(0.0, 1.0 - p);
            if (uv_from.y >= 0.0) {
                return textureSampleLevel(from_texture, texture_sampler, uv_from, 0.0);
            } else {
                return textureSampleLevel(to_texture, texture_sampler, uv_to, 0.0);
            }
        }
        case 10u: {
            let centered = in.uv - vec2<f32>(0.5, 0.5);
            let dist = length(vec2<f32>(centered.x * uniforms.aspect, centered.y));
            let max_radius = 0.5 * length(vec2<f32>(uniforms.aspect, 1.0));
            let radius = uniforms.progress * max_radius;
            alpha = 1.0 - smoothstep(radius - feather, radius + feather, dist);
        }
        case 11u: {
            let centered = in.uv - vec2<f32>(0.5, 0.5);
            let angle = atan2(centered.x * uniforms.aspect, -centered.y);
            let angle01 = fract(angle / 6.28318530718 + 1.0);
            alpha = 1.0 - smoothstep(uniforms.progress - feather, uniforms.progress + feather, angle01);
        }
        case 12u: {
            let p = uniforms.progress;
            let center = vec2<f32>(0.5, 0.5);
            let zoom_from = mix(1.0, 1.35, p);
            let zoom_to = mix(0.8, 1.0, p);
            let uv_from = clamp(center + (in.uv - center) / zoom_from, vec2<f32>(0.0), vec2<f32>(1.0));
            let uv_to = clamp(center + (in.uv - center) / zoom_to, vec2<f32>(0.0), vec2<f32>(1.0));
            let from_color = textureSampleLevel(from_texture, texture_sampler, uv_from, 0.0);
            let to_color = textureSampleLevel(to_texture, texture_sampler, uv_to, 0.0);
            let crossfade = smoothstep(uniforms.visibility_boundary, 1.0, p);
            return mix(from_color, to_color, crossfade);
        }
        case 13u: {
            let p = uniforms.progress;
            let b = uniforms.visibility_boundary;
            if (p < b) {
                let from_color = textureSampleLevel(from_texture, texture_sampler, in.uv, 0.0);
                let w = 1.0 - smoothstep(0.0, b, p);
                return vec4<f32>(from_color.rgb * w, from_color.a);
            } else {
                let to_color = textureSampleLevel(to_texture, texture_sampler, in.uv, 0.0);
                let w = smoothstep(b, 1.0, p);
                return vec4<f32>(to_color.rgb * w, to_color.a);
            }
        }
        default: {
            alpha = uniforms.progress;
        }
    }
    let from_color = textureSampleLevel(from_texture, texture_sampler, in.uv, 0.0);
    let to_color = textureSampleLevel(to_texture, texture_sampler, in.uv, 0.0);
    return mix(from_color, to_color, alpha);
}
