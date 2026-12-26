//! Development-only visual tooling.
//!
//! This module is only compiled with the `dev-screenshots` feature. It powers
//! the headless `widget-screenshot` binary so GUI changes can be reviewed as
//! PNG artifacts without an X11/Wayland display server.

pub mod png;
pub mod screenshot_harness;

pub use crate::app::SoftwareRasterizer;
