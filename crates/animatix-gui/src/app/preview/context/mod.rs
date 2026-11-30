//! PreviewContext: shared state and helper methods for the preview canvas.
//!
//! The struct lives here so it can be imported by both the main preview panel
//! UI function (`preview_panel_ui`) and the gesture handlers.

mod camera;
mod handles;
mod overlay;
mod selection;
mod spatial_picking;

#[cfg(test)]
mod tests;

use crate::app::preview::actor_selection::ActorSelection;

use animatix::timeline::{SceneDimensions, Timeline};

use crate::app::PreviewPaneState;
use crate::app::commands::ActionQueue;
use crate::app::preview::performance::PerformanceMetrics;
use crate::app::preview::selection as preview_selection;

pub(crate) struct PreviewContext<'a> {
    pub scene_dimensions: SceneDimensions,
    pub preview: &'a mut PreviewPaneState,
    pub preview_texture_id: Option<egui::TextureId>,
    pub commands: &'a mut ActionQueue,
    pub selection: &'a mut preview_selection::SelectionState,
    pub selected_actors: &'a mut ActorSelection,
    pub hit_regions: &'a animatix_render::transition::PreviewHitRegions,
    pub timeline: Option<&'a Timeline>,
    pub composition: Option<&'a animatix::composition::Composition>,
    pub active_scene: Option<&'a str>,
    /// Performance metrics for the HUD overlay.
    pub performance_metrics: &'a mut PerformanceMetrics,
    /// Show layout debug overlay (container labels, slot outlines, sizes).
    pub debug_layout: bool,
    pub preview_fullscreen: bool,
    /// Show padding/gap regions as overlay.
    pub debug_spacing: bool,
    /// True while a timeline rebuild is running.
    pub rebuild_in_progress: bool,
    /// True when there is an active non-empty scene to preview.
    pub has_scene: bool,
    /// Current source text of the document for editor jumps.
    pub source: Option<(&'a str, &'a [animatix_syntax::ast::Stmt])>,
}
