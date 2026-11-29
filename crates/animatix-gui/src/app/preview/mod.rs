pub mod context;
pub mod gesture;
pub mod gesture_router;
pub mod gestures;
pub mod overlay;
pub mod overlay_ops;
pub mod performance;
pub mod selection;
pub mod time_lens;

use std::collections::HashSet;

use animatix::timeline::SceneDimensions;
use egui::Vec2;

use super::DEFAULT_PREVIEW_SIZE;

// ─── Preview Transform ──────────────────────────────────────────────────────

/// Shared transform between preview and scene coordinates.
#[derive(Clone, Copy, Debug)]
pub struct PreviewTransform {
    pub scene_dimensions: SceneDimensions,
    pub preview_rect: egui::Rect,
    pub zoom: f32,
    pub pan: Vec2,
}

mod handles;
mod impls;
#[cfg(test)]
mod tests;

pub(crate) use handles::*;
