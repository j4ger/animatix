//! Integration tests for `animatix-render` share a single test harness binary.
//!
//! Each module keeps its original regression cases. A previous command such as
//! `cargo test -p animatix-render --test offscreen_render case_name` is now
//! `cargo test -p animatix-render --test render_integration offscreen_render::case_name`.

mod common;

mod geometry_plate;
mod motion_output;
mod offscreen_blur_area_contract;
mod offscreen_render;
mod presentation_submit;
mod raster_reuse;
