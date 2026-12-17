//! Native Video actor backend powered by the resolved FFmpeg/ffprobe CLI sidecar.

#[cfg(not(target_arch = "wasm32"))]
mod native;

#[cfg(not(target_arch = "wasm32"))]
pub use native::native_asset_cache;

/// Create the document cache on wasm32 targets where native video decoding is unavailable.
#[cfg(target_arch = "wasm32")]
pub fn native_asset_cache() -> std::sync::Arc<animatix::timeline::assets::AssetCache> {
    std::sync::Arc::new(animatix::timeline::assets::AssetCache::new())
}
