mod common;

#[path = "../examples/offscreen_blur_area/workload.rs"]
mod offscreen_blur_area_workload;
#[path = "support/plate_oracle.rs"]
mod plate_oracle;

mod geometry_plate;
#[cfg(all(unix, feature = "video"))]
mod motion_output;
mod offscreen_blur_area_contract;
mod offscreen_render;
mod presentation_submit;
mod raster_reuse;
