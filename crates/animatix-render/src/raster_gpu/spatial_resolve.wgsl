struct Tile {
    // Destination origin and extent in the layer's full-density raster grid.
    origin: vec2f,
    extent: vec2f,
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
    // The tile is rasterized at 2× in both axes. Sampling at each output
    // pixel's centre with linear filtering averages the four subpixel samples.
    let local = vertex.position.xy - tile.origin;
    let texel = local * 2.0;
    let extent = tile.extent * 2.0;
    let clamped = clamp(texel, vec2f(0.5), extent - vec2f(0.5));
    return textureSampleLevel(
        source_texture,
        linear_sampler,
        clamped / vec2f(textureDimensions(source_texture)),
        0.0,
    );
}
