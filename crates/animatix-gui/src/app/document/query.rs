//! Session queries: active timeline/scene resolution and keyframe lookup.

use animatix::composition::CompositionScene;
use animatix::timeline::Timeline;

use super::DocumentSession;

impl DocumentSession {
    /// Zero-based source line of the reviewed scene's latest keyframe at or
    /// before the document-wide time in seconds.
    pub fn find_keyframe_line_at(&self, time_s: f64) -> Option<usize> {
        let scene = self.composition.as_ref().and_then(|c| super::review_scene_at_time(c, time_s));
        self.source_timing.playing_line(time_s, scene.as_deref())
    }

    pub fn is_composition(&self) -> bool {
        self.composition.is_some()
    }

    /// Interactive pause points across the document in seconds.
    pub fn pause_points_s(&self) -> Vec<f64> {
        if let Some(comp) = &self.composition {
            comp.pause_points_s().to_vec()
        } else if let Some(tl) = &self.timeline {
            tl.pause_points().iter().map(|&ms| ms as f64 / 1000.0).collect()
        } else {
            Vec::new()
        }
    }

    pub fn active_timeline(&self) -> Option<&Timeline> {
        self.active_timeline_with_scene().map(|(_, timeline)| timeline)
    }

    pub(crate) fn active_timeline_with_scene(&self) -> Option<(Option<&str>, &Timeline)> {
        if let Some(timeline) = &self.timeline {
            return Some((None, timeline));
        }
        self.active_scene_entry().map(|(name, scene)| (Some(name), &scene.timeline))
    }

    fn active_scene_entry(&self) -> Option<(&str, &CompositionScene)> {
        let composition = self.composition.as_ref()?;
        self.active_scene
            .as_ref()
            .and_then(|name| composition.scenes.get_key_value(name))
            .or_else(|| {
                composition
                    .declaration_order
                    .first()
                    .and_then(|name| composition.scenes.get_key_value(name))
            })
            .or_else(|| composition.scenes.first_key_value())
            .map(|(name, scene)| (name.as_str(), scene))
    }

    pub fn export_target(
        &self,
        scope: crate::app::document::export_target::ExportScope,
    ) -> Option<crate::app::document::export_target::ExportTargetRef<'_>> {
        use crate::app::document::export_target::{ExportScope, ExportTargetRef};

        match scope {
            ExportScope::ActiveScene => {
                if let Some(timeline) = &self.timeline {
                    return Some(ExportTargetRef::Timeline {
                        timeline,
                        start_s: 0.0,
                        duration_s: self.duration_s,
                    });
                }
                let (name, scene) = self.active_scene_entry()?;
                let start_s =
                    self.composition.as_ref()?.scene_start_times.get(name).copied().unwrap_or(0.0);
                Some(ExportTargetRef::Timeline {
                    timeline: &scene.timeline,
                    start_s,
                    duration_s: scene.duration_s.max(0.1),
                })
            },
            ExportScope::WholeComposition => {
                let composition = self.composition.as_ref()?;
                Some(ExportTargetRef::Composition {
                    composition,
                    duration_s: composition.global_duration_s.max(0.1),
                })
            },
        }
    }

    pub fn scene_names(&self) -> &[String] {
        self.composition
            .as_ref()
            .map(|composition| composition.declaration_order.as_slice())
            .unwrap_or(&[])
    }
}
