//! Web (wasm32-unknown-unknown) driver for the Animatix engine.
//!
//! Layering mirrors the GUI: parse/typecheck/expand via [`animatix_syntax`]'s
//! module system in `SourcesOnly` mode (no disk), build a `Timeline` or
//! `Composition` through the engine's font-context-aware build entry points,
//! and rasterize the evaluated `animatix::scene::Scene` with Vello GPU.
//! Presentation uses a WebGPU or WebGL2 canvas surface. Native video export
//! and plugins are unavailable on the web target.
//!
//! The `asset_urls`, `host`, `dto`, `presentation`, and `readback_core` modules
//! compile on every target so the parse→build→recycle→readback-core pipeline is
//! covered by ordinary `cargo test` runs; only the `web` module (wgpu surface,
//! wasm-bindgen exports) is wasm-only.

pub mod asset_urls;
pub mod dto;
pub mod host;
pub mod presentation;
pub mod readback_core;

#[cfg(any(test, feature = "wasm-bench"))]
pub mod bench;

#[cfg(target_arch = "wasm32")]
pub mod web;
