//! Export target resolution for single-scene and multi-scene documents.
//!
//! These types replace ad hoc `document.timeline.clone()` patterns in the
//! export dialog by providing a unified resolution API.

use animatix::composition::Composition;
use animatix::timeline::{SceneDimensions, Timeline};

/// Which part of the document to export.
#[derive(Debug, Clone, PartialEq)]
// `Scene(_)` is resolved by `active_timeline`/`export_target` and matched in the
// resolver; the export dialog only constructs the other two scopes today.
#[allow(dead_code)]
pub enum ExportScope {
    ActiveScene,
    WholeComposition,
    Scene(String),
}

/// Borrowed export target with duration/dimensions.
#[derive(Clone, Copy)]
// `dimensions` is carried so renderer sizing needs no second lookup; the current
// call sites read `duration_s()` only.
#[allow(dead_code)]
pub enum ExportTargetRef<'a> {
    Timeline {
        timeline: &'a Timeline,
        start_s: f64,
        duration_s: f64,
        dimensions: SceneDimensions,
    },
    Composition {
        composition: &'a Composition,
        duration_s: f64,
        dimensions: SceneDimensions,
    },
}

impl<'a> ExportTargetRef<'a> {
    /// Convert the preview playhead to the time axis used by this export.
    pub fn time_at_playhead(&self, playhead_s: f64) -> f64 {
        let time_s = match self {
            Self::Timeline { start_s, .. } => {
                animatix::time::scene_local_seconds(playhead_s, *start_s)
            },
            Self::Composition { .. } => playhead_s,
        };
        time_s.clamp(0.0, self.duration_s())
    }

    /// Map an export timestamp back onto the composition's playhead axis.
    pub fn playhead_at_time(&self, time_s: f64) -> f64 {
        let time_s = time_s.clamp(0.0, self.duration_s());
        match self {
            Self::Timeline { start_s, .. } => animatix::time::add_seconds(*start_s, time_s),
            Self::Composition { .. } => time_s,
        }
    }

    pub fn duration_s(&self) -> f64 {
        match self {
            ExportTargetRef::Timeline { duration_s, .. } => *duration_s,
            ExportTargetRef::Composition { duration_s, .. } => *duration_s,
        }
    }
}

/// Owned export target for background export threads.
///
/// Timeline is boxed to keep this enum small and to avoid moving a large,
/// non-Sync type into the worker closure. Renderer calls that require owned
/// timelines clone once inside the worker.
#[derive(Clone)]
pub enum ExportTargetOwned {
    Timeline(Box<Timeline>),
    Composition(Box<Composition>),
}
