//! Integration tests for `animatix-cli` share a single test harness binary.
//!
//! Each module keeps its original regression cases. A previous command such as
//! `cargo test -p animatix-cli --test audit_cli case_name` is now
//! `cargo test -p animatix-cli --test cli_integration audit_cli::case_name`.

mod common;

mod audit_cli;
mod audit_p5_rules;
mod chapter_plan;
mod check_cli;
mod component_collisions;
mod doctor_cli;
mod export_build_errors;
mod messages_cli;
mod project_templates;
mod relative_keyframe;
mod sorting_contract;
mod subtitles_cli;
mod time_sampling;
mod vello_gpu_render_backend;
mod verify_frames;
mod video_chapter_cli;
