//! Shared timeline selection for preview, inspection, and export.

use animatix::composition::Composition;
use animatix::timeline::{SceneDimensions, Timeline};

/// Identifies which scene's timeline is being reviewed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ActiveSceneId {
    /// A single-scene document (no composition).
    SingleScene,
    /// A named scene inside a composition.
    Scene(String),
}

impl std::fmt::Display for ActiveSceneId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ActiveSceneId::SingleScene => write!(f, "single-scene"),
            ActiveSceneId::Scene(name) => write!(f, "scene '{}'", name),
        }
    }
}

/// The active timeline and its scene context.
#[derive(Clone)]
// Keep scene identity available even to callers that only read the timeline.
#[allow(dead_code)]
pub struct ActiveTimelineRef<'a> {
    pub id: ActiveSceneId,
    pub timeline: &'a Timeline,
    pub composition: Option<&'a Composition>,
    pub scene_name: Option<&'a str>,
    pub duration_s: f64,
    pub dimensions: SceneDimensions,
}
