//! Read-only timeline review. [`content`] lays out the ruler, authored markers,
//! scene and audio lanes, and optional actor/property rows on one time scale.
//! Scrubbing, selection, and loop ranges change review state only.

mod audio;
mod content;
mod curves;
pub mod keyframes;
mod lanes;
mod marker_source;
mod markers;
mod narration;
mod review;
pub mod ruler;
mod toolbar;
pub mod track_lanes;
pub mod track_tree;

pub(crate) use content::{TimelineContext, TimelineCoords, render_timeline_content};
pub(crate) use markers::review_markers;
