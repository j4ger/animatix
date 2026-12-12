//! Raster PNG encoding for tightly packed RGBA buffers.

#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
use image::ImageEncoder;

/// Encode already-rendered tight RGBA rows as PNG bytes.
pub fn encode_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    if width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(4))
        .map(|size| size as usize)
        != Some(rgba.len())
    {
        return Err("RGBA buffer does not match image dimensions".to_string());
    }
    encode(rgba, width, height)
}

#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
fn encode(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    image::codecs::png::PngEncoder::new(&mut output)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|error| error.to_string())?;
    Ok(output)
}

#[cfg(all(feature = "raster-encode", target_arch = "wasm32"))]
fn encode(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(rgba))
        .map_err(|error| error.to_string())?;
    Ok(output)
}
