//! Runtime identity and raster encoding entry points for the web player.

use wasm_bindgen::prelude::*;

/// Content identity supplied by the SDK build, independent of git dirtiness.
#[wasm_bindgen]
pub fn runtime_build_id() -> String {
    option_env!("ANIMATIX_RUNTIME_BUILD_ID").unwrap_or("development").to_string()
}

/// Encode already-rendered tight RGBA rows as PNG bytes.
#[wasm_bindgen]
pub fn encode_rgba_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, JsError> {
    #[cfg(feature = "raster-encode")]
    {
        animatix_render::encode::raster::encode_png(rgba, width, height)
            .map_err(|error| JsError::new(&error))
    }
    #[cfg(not(feature = "raster-encode"))]
    {
        let _ = (rgba, width, height);
        Err(JsError::new("raster encoding capability is unavailable"))
    }
}
