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

    /// Declared work-level parameter schema (`config { inputs: { ... } }`) for this document.
    pub fn work_input_schema(&self) -> Option<&animatix::timeline::WorkInputSchema> {
        if let Some(comp) = &self.composition {
            Some(comp.work_input_schema())
        } else {
            self.timeline.as_ref().map(Timeline::work_input_schema)
        }
    }

    /// Effective resolved work-level parameter values (`defaults` merged with active overrides).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn effective_work_inputs(
        &self,
    ) -> Option<&std::collections::BTreeMap<String, animatix::timeline::Value>> {
        if let Some(comp) = &self.composition {
            Some(comp.effective_work_inputs())
        } else {
            self.timeline.as_ref().map(Timeline::effective_work_inputs)
        }
    }

    /// Validate and set or clear (`None`) one preview-only work-level parameter override
    /// against `work_input_schema` without modifying `source_text` or `is_dirty`.
    pub fn set_work_input_override(
        &mut self,
        name: &str,
        value: Option<animatix::timeline::Value>,
    ) -> Result<bool, String> {
        match value {
            Some(raw_val) => {
                let schema = self.work_input_schema().ok_or_else(|| {
                    "no built document available for work-input validation".to_string()
                })?;
                let validated = schema
                    .validate_value(name, &raw_val, animatix::timeline::OutOfBoundsPolicy::Clamp)
                    .map_err(|e| e.to_string())?;
                Ok(self.session_overrides.set(name.to_owned(), validated))
            },
            None => Ok(self.session_overrides.remove(name)),
        }
    }

    /// Clear all preview-only work-level overrides without modifying `source_text`.
    pub fn reset_work_input_overrides(&mut self) -> bool {
        self.session_overrides.clear()
    }

    /// Validate a JSON object of preview work-level overrides against `work_input_schema`
    /// and rebuild the preview session atomically without modifying `source_text`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn validate_and_apply_work_inputs(
        &mut self,
        raw: &serde_json::Map<String, serde_json::Value>,
        policy: animatix::timeline::OutOfBoundsPolicy,
    ) -> Result<(), String> {
        let schema = self
            .work_input_schema()
            .cloned()
            .ok_or_else(|| "no built document available for work-input validation".to_string())?;
        let validated = schema.validate_json_map(raw, policy, false).map_err(|errs| {
            errs.into_iter().map(|e| e.to_string()).collect::<Vec<_>>().join("; ")
        })?;
        let next = super::session_overrides::SessionOverrides::from_map(validated.overrides);
        let previous = std::mem::replace(&mut self.session_overrides, next);
        if let Err(err) = self.rebuild() {
            self.session_overrides = previous;
            return Err(err.to_string());
        }
        Ok(())
    }
}
