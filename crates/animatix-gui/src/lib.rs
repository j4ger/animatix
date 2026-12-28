#![cfg_attr(not(test), forbid(unsafe_code))]

pub(crate) mod app;
pub(crate) mod completion_popup;
#[cfg(feature = "dev-screenshots")]
pub mod dev;
pub(crate) mod editor;
pub(crate) mod error;
pub mod fonts;
pub(crate) mod highlighting;
pub(crate) mod hot_reload;
pub(crate) mod preview_surface;

pub use app::run_gui;
