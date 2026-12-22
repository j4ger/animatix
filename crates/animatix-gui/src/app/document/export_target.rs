//! Export scope and its time axis for single scenes and compositions.

use animatix::composition::Composition;
use animatix::timeline::Timeline;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportScope {
    ActiveScene,
    WholeComposition,
}

#[derive(Clone, Copy)]
pub enum ExportTargetRef<'a> {
    Timeline {
        timeline: &'a Timeline,
        start_s: f64,
        duration_s: f64,
    },
    Composition {
        composition: &'a Composition,
        duration_s: f64,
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
        let max_s = self.duration_s();
        let max_s = if max_s.is_finite() {
            max_s.max(0.0)
        } else {
            0.0
        };
        if time_s.is_finite() {
            time_s.clamp(0.0, max_s)
        } else {
            0.0
        }
    }

    /// Map an export timestamp back onto the composition's playhead axis.
    pub fn playhead_at_time(&self, time_s: f64) -> f64 {
        let max_s = self.duration_s();
        let max_s = if max_s.is_finite() {
            max_s.max(0.0)
        } else {
            0.0
        };
        let time_s = if time_s.is_finite() {
            time_s.clamp(0.0, max_s)
        } else {
            0.0
        };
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
