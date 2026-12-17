mod common;

mod audit_cli;
mod audit_p5_rules;
#[cfg(feature = "video")]
mod chapter_plan;
mod check_cli;
mod component_collisions;
mod doctor_cli;
mod export_build_errors;
mod gpu_budget_gate;
mod messages_cli;
mod project_templates;
mod public_scenes_invariants;
mod relative_keyframe;
mod render_frames_cli;
mod sorting_contract;
mod subtitles_cli;
mod time_sampling;
mod vello_gpu_render_backend;
mod verify_frames;
mod video_chapter_cli;
