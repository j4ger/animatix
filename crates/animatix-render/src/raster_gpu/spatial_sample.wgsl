// Sample the 1:1 hardware 4x-MSAA-resolved spatial layer at pixel center.
fn sample_spatial_pixel(image: texture_2d<f32>, sample_filter: sampler, center: vec2f) -> vec4f {
    let uv = center / vec2f(textureDimensions(image));
    return textureSampleLevel(image, sample_filter, uv, 0.0);
}
