//! Raster PNG encoding for tightly packed RGBA buffers.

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
    let mut output = Vec::new();
    image::codecs::png::PngEncoder::new(&mut output)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|error| error.to_string())?;
    Ok(output)
}
