struct Tile {
    // Destination origin in the layer's output grid.
    origin: vec2f,
    padding: vec2f,
}

@group(0) @binding(0) var source_texture: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> tile: Tile;

struct Vertex {
    @builtin(position) position: vec4f,
}

@vertex
fn vs(@builtin(vertex_index) index: u32) -> Vertex {
    let xy = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return Vertex(vec4f(xy * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0));
}

@fragment
fn fs(vertex: Vertex) -> @location(0) vec4f {
    return sample_spatial_pixel(source_texture, linear_sampler, vertex.position.xy - tile.origin);
}
