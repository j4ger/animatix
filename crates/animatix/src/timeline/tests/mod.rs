use super::*;

#[cfg(test)]
mod support;
#[cfg(test)]
pub(crate) use support::build_timeline;

#[cfg(test)]
mod actor_constructors_and_coords;
#[cfg(test)]
mod backdrop;
#[cfg(test)]
mod bar_chart;
#[cfg(test)]
mod build;
#[cfg(test)]
mod build_diagnostics;
#[cfg(test)]
mod callout;
#[cfg(test)]
mod camera;
#[cfg(test)]
mod child_order;
#[cfg(test)]
mod color_scale;
#[cfg(test)]
mod colorscheme;
#[cfg(test)]
mod component_arrays;
mod component_functions;
#[cfg(test)]
mod components;
#[cfg(test)]
mod connector;
mod contact_shadow;
#[cfg(test)]
mod container_helpers;
#[cfg(test)]
mod coordinate_frame;
#[cfg(test)]
mod counter_affixes;
#[cfg(test)]
mod frame_actor_shadow_audit;
mod frame_component_methods;
#[cfg(test)]
mod frame_dedup;
#[cfg(test)]
mod graph_contracts;
#[cfg(test)]
mod group_relative_sizes;
#[cfg(test)]
mod handoff;
#[cfg(test)]
mod instant_compound_assignments;
#[cfg(test)]
mod keyframe_times;
#[cfg(test)]
mod layout;
#[cfg(test)]
mod legacy_compat;
#[cfg(test)]
mod legend;
#[cfg(test)]
mod lookup;
#[cfg(test)]
mod mask;
#[cfg(test)]
mod media;
#[cfg(test)]
mod messages;
mod plan_syntax;
#[cfg(test)]
mod plot_transitions;
mod plot_visibility;
#[cfg(test)]
mod relative_layout;
mod scene_eval;
#[cfg(test)]
mod scene_stats;
#[cfg(test)]
mod shape_bounds;
#[cfg(test)]
mod solo;
#[cfg(test)]
mod spatial_3d;
#[cfg(test)]
mod stagger;
#[cfg(test)]
mod stroke_progress_override;
#[cfg(test)]
mod taffy_layout;
#[cfg(test)]
mod text;
#[cfg(test)]
mod text_intrinsic_width;
#[cfg(test)]
mod text_path_bounds;
#[cfg(test)]
mod text_time_regressions;
#[cfg(test)]
mod timeline_core;
#[cfg(test)]
mod timing_and_config;
#[cfg(test)]
mod transcript_cache;
#[cfg(test)]
mod transform_cache;
#[cfg(test)]
mod variable_tracks;

pub(crate) use timeline_core::without_content_lints;
#[cfg(test)]
mod dsl_ergonomics;
