//! Timeline track lanes rendering: static action blocks and speech/transcript review.

use animatix::timeline::Timeline;
use egui::{Align2, FontId, Pos2, Rect, Sense, Stroke};

use super::TimelineCoords;
use crate::app::PreviewPaneState;
use crate::app::commands::{ActionQueue, Command};
use crate::app::design_tokens::spatial::{RADIUS_S, STROKE_WIDTH, Spatial};
use crate::app::design_tokens::typography::TextRole;

mod impls;

/// Property groups for per-property lanes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PropertyGroup {
    Transform,
    Style,
    Shape,
    Text,
    Effects,
}

/// Non-registry internal engine track lane names grouped for timeline lane coloring.
/// Authored built-in properties resolve directly from [`animatix_core::property::descriptor`].
pub(crate) const INTERNAL_LANE_GROUPS: &[(PropertyGroup, &[&str])] = &[
    (
        PropertyGroup::Transform,
        &[
            "motion_offset",
            "layout_size",
            "placement_mode",
            "position_binding",
        ],
    ),
    (PropertyGroup::Style, &["stroke_color", "morph_options"]),
    (
        PropertyGroup::Shape,
        &[
            "shape_type",
            "line_from",
            "line_to",
            "arc_angles",
            "vector_paths",
        ],
    ),
    (PropertyGroup::Text, &["text_content", "text_paths"]),
];

/// Render static, colored action blocks with their duration labels.
mod action;
mod speech;

pub(crate) use action::render_action_blocks;
pub(crate) use impls::{action_category_color, property_group_color, property_group_for_prop};
pub(crate) use speech::{render_speech_track, speech_row_count};
