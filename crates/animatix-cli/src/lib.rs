//! Shared CLI library modules consumed by the `animatix` binary and tests.

pub use animatix::composition::BuildTarget;

pub mod build;
pub mod commands;
pub mod diagnostics;
pub mod frame_source;
pub mod fs_atomic;
pub mod io_paths;
pub mod output_format;
pub mod review;
