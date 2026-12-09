//! Declarative relative layout (`above`, `below`, `left_of`, `right_of` + `gap`).
//!
//! Resolves bounds-relative bindings at build time (including forward
//! references, runtime assignments, and cycle detection) and evaluates live
//! target and self bounding boxes at frame time so dependent actors track
//! moving, resizing, or dynamically laid-out targets automatically.

mod authoring;
mod eval;

use super::RelativeEdge;
use super::property_track::Easing;
use crate::ast::Span;

pub(crate) use authoring::has_relative_placement_prop;

/// Build-only deferred relative-position binding resolved once all actors in
/// the scene have been declared.
#[derive(Clone, Debug)]
pub(crate) struct PendingRelativeBinding {
    pub(crate) owner_label: String,
    pub(crate) target_label: String,
    pub(crate) edge: RelativeEdge,
    pub(crate) gap: f32,
    pub(crate) offset: [f32; 2],
    pub(crate) t_start_ms: u64,
    pub(crate) t_end_ms: u64,
    pub(crate) easing: Easing,
    pub(crate) is_assignment: bool,
    pub(crate) subject: String,
    pub(crate) span: Option<Span>,
}
