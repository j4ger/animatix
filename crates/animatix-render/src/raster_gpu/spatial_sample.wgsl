// At each output pixel center, filtering averages its four subpixel samples.
fn sample_spatial_pixel(image: texture_2d<f32>, sample_filter: sampler, center: vec2f) -> vec4f {
    let uv = center * 2.0 / vec2f(textureDimensions(image));
    return textureSampleLevel(image, sample_filter, uv, 0.0);
}
