//! Inherent implementations for the composition data model: queries, the
//! canonical build entry point, and the test-only build shortcuts.

use super::*;

impl Composition {
    /// Scheduled scene names in playback order, including scenes with equal start times.
    pub fn playback_order(&self) -> &[String] {
        &self.playback_order
    }

    /// Build a [`CompositionSummary`] from this composition's scene graph.
    pub fn summary(&self) -> CompositionSummary {
        let scenes = self
            .playback_order
            .iter()
            .filter_map(|name| {
                let scene = self.scenes.get(name)?;
                let start = self.scene_start_times.get(name)?;
                Some((name.clone(), *start, scene.duration_s, scene.explicit_duration_s))
            })
            .collect();
        let edges = self
            .playback_order
            .iter()
            .filter_map(|name| {
                let edge = self.edges.get(name)?;
                Some((
                    name.clone(),
                    edge.to_scene.clone(),
                    edge.transition.id.clone(),
                    edge.transition.duration_ms,
                ))
            })
            .collect();
        CompositionSummary {
            scenes,
            edges,
            total_duration_s: self.global_duration_s,
        }
    }

    /// Flatten scheduled scenes' audio onto the composition clock, including gain automation.
    pub fn audio_segments(&self) -> Vec<crate::timeline::AudioSegment> {
        self.declaration_order
            .iter()
            .filter_map(|name| Some((self.scenes.get(name)?, *self.scene_start_times.get(name)?)))
            .flat_map(|(scene, offset)| {
                scene.timeline.audio_segments().iter().cloned().map(move |mut segment| {
                    segment.start_time_s = crate::time::add_seconds(offset, segment.start_time_s);
                    if let Some(envelope) = &mut segment.volume_envelope {
                        for (time, _) in envelope {
                            *time = crate::time::add_seconds(offset, *time);
                        }
                    }
                    segment
                })
            })
            .collect()
    }

    /// Resolve authored subtitle tracks across all scheduled scenes onto the composition clock,
    /// merging tracks that share an explicit `language` tag or untagged actor label.
    pub fn subtitle_tracks(&self) -> Vec<crate::timeline::SubtitleTrack> {
        let mut tracks: Vec<crate::timeline::SubtitleTrack> = Vec::new();
        for name in self.playback_order() {
            let scene = &self.scenes[name];
            let offset = self.scene_start_times[name];
            let mut limit = scene
                .duration_s
                .min(crate::time::scene_local_seconds(self.global_duration_s, offset));
            if let Some(&cut_s) = self.scheduled_cut_limits.get(name) {
                limit = limit.min(cut_s);
            }
            for scene_track in scene.timeline.subtitle_tracks(limit) {
                let shifted_cues: Vec<_> = scene_track
                    .cues
                    .into_iter()
                    .map(|mut cue| {
                        cue.start_s = crate::time::add_seconds(offset, cue.start_s);
                        cue.end_s = crate::time::add_seconds(offset, cue.end_s);
                        cue
                    })
                    .collect();
                let existing = match &scene_track.language {
                    Some(lang) => tracks.iter_mut().find(|t| {
                        t.language.as_deref().is_some_and(|other| other.eq_ignore_ascii_case(lang))
                    }),
                    None => tracks
                        .iter_mut()
                        .find(|t| t.language.is_none() && t.label == scene_track.label),
                };
                if let Some(dest) = existing {
                    dest.cues.extend(shifted_cues);
                } else {
                    tracks.push(crate::timeline::SubtitleTrack {
                        label: scene_track.label,
                        language: scene_track.language,
                        cues: shifted_cues,
                    });
                }
            }
        }
        for track in &mut tracks {
            track.cues.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
        }
        tracks
    }

    /// Interactive pause points across the composition in global seconds.
    pub fn pause_points_s(&self) -> &[f64] {
        &self.pause_points
    }

    /// Declared work-level input schema for this composition.
    pub fn work_input_schema(&self) -> &crate::timeline::WorkInputSchema {
        &self.input_schema
    }

    /// Resolved effective work-level input values for this composition.
    pub fn effective_work_inputs(&self) -> &BTreeMap<String, crate::timeline::Value> {
        &self.effective_inputs
    }
}

impl BuildTarget {
    /// Declared work-level input schema (`config { inputs: { ... } }`) for this single- or multi-scene document.
    pub fn work_input_schema(&self) -> &crate::timeline::WorkInputSchema {
        match self {
            Self::SingleScene(timeline) => timeline.work_input_schema(),
            Self::MultiScene(composition) => composition.work_input_schema(),
        }
    }

    /// Effective work-level input values (`defaults` merged with build overrides) for this document.
    pub fn effective_work_inputs(&self) -> &BTreeMap<String, crate::timeline::Value> {
        match self {
            Self::SingleScene(timeline) => timeline.effective_work_inputs(),
            Self::MultiScene(composition) => composition.effective_work_inputs(),
        }
    }

    /// Whether any scene in the document contains a local model space.
    pub fn uses_spatial_raster(&self) -> bool {
        match self {
            Self::SingleScene(timeline) => timeline.uses_spatial_raster(),
            Self::MultiScene(composition) => {
                composition.scenes.values().any(|scene| scene.timeline.uses_spatial_raster())
            },
        }
    }

    /// Returns the authored document canvas size, if configured.
    pub fn configured_canvas_size(&self) -> Option<(u32, u32)> {
        match self {
            Self::SingleScene(timeline) => timeline.configured_canvas_size(),
            Self::MultiScene(composition) => composition
                .scenes
                .values()
                .next()
                .and_then(|scene| scene.timeline.configured_canvas_size()),
        }
    }

    /// Returns the dimensions of the document's logical canvas.
    pub fn canvas_dimensions(&self) -> crate::timeline::SceneDimensions {
        self.configured_canvas_size().map_or_else(Default::default, |(width, height)| {
            crate::timeline::SceneDimensions { width, height }
        })
    }

    /// Resolve authored subtitle cues onto the final document clock.
    pub fn subtitle_cues(
        &self,
        track: Option<&str>,
    ) -> Vec<animatix_text::transcript::SubtitleCue> {
        match self {
            Self::SingleScene(timeline) => {
                let end = timeline.declared_duration_seconds().unwrap_or_else(|| {
                    timeline.playback_duration_seconds().max(timeline.caption_end_seconds())
                });
                timeline.subtitle_cues(end, track)
            },
            Self::MultiScene(composition) => {
                let mut cues = Vec::new();
                for name in composition.playback_order() {
                    let scene = &composition.scenes[name];
                    let offset = composition.scene_start_times[name];
                    let mut limit = scene.duration_s.min(crate::time::scene_local_seconds(
                        composition.global_duration_s,
                        offset,
                    ));
                    if let Some(&cut_s) = composition.scheduled_cut_limits.get(name) {
                        limit = limit.min(cut_s);
                    }
                    cues.extend(scene.timeline.subtitle_cues(limit, track).into_iter().map(
                        |mut cue| {
                            cue.start_s = crate::time::add_seconds(offset, cue.start_s);
                            cue.end_s = crate::time::add_seconds(offset, cue.end_s);
                            cue
                        },
                    ));
                }
                cues.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
                cues
            },
        }
    }

    /// Resolve non-empty selectable subtitle tracks onto the final document clock.
    pub fn subtitle_tracks(&self) -> Vec<crate::timeline::SubtitleTrack> {
        match self {
            Self::SingleScene(timeline) => {
                let end = timeline.declared_duration_seconds().unwrap_or_else(|| {
                    timeline.playback_duration_seconds().max(timeline.caption_end_seconds())
                });
                timeline.subtitle_tracks(end)
            },
            Self::MultiScene(composition) => composition.subtitle_tracks(),
        }
    }

    /// The mutation epoch of the whole document, for a driver keying rendered
    /// frames by content (`timeline::frame_signature`).
    ///
    /// Summed across scenes rather than maxed: epochs only ever increase, so a
    /// sum strictly increases when any scene is edited, while a max would keep
    /// reporting the same number after an edit to a scene whose epoch is not the
    /// largest — a multi-scene document whose dedup never noticed the change.
    pub fn content_epoch(&self) -> u64 {
        match self {
            Self::SingleScene(timeline) => timeline.content_epoch(),
            Self::MultiScene(composition) => {
                composition.scenes.values().map(|scene| scene.timeline.content_epoch()).sum()
            },
        }
    }

    /// Build the appropriate target from parsed AST statements with explicit
    /// options.
    ///
    /// Detects `Stmt::Scene` markers to choose single- or multi-scene mode.
    /// This is the one build implementation: every other entry point either
    /// builds [`BuildOptions`] for it or reports a composition-only result.
    ///
    /// The asset cache uses `source_path`'s directory unless the caller
    /// provided a different document base. Every scene inherits it through
    /// `options`.
    /// Single-scene programs get the `PersistTargetNotCarried` warning because a
    /// lone timeline has no successor to carry into.
    pub fn build_with_options(
        statements: &[Stmt],
        namespaces: &std::collections::HashMap<String, Namespace>,
        source_path: Option<&std::path::Path>,
        options: BuildOptions<'_>,
    ) -> BuildReport<Self> {
        let asset_cache = options
            .asset_cache
            .clone()
            .or_else(|| {
                source_path.and_then(|path| path.parent()).map(|dir| {
                    let mut cache = crate::timeline::assets::AssetCache::new();
                    cache.set_base_dirs(Some(dir), None);
                    std::sync::Arc::new(cache)
                })
            })
            .map(|mut cache| {
                if let Some(dir) = source_path.and_then(std::path::Path::parent) {
                    let dir = if dir.as_os_str().is_empty() {
                        std::path::Path::new(".")
                    } else {
                        dir
                    };
                    let cache = std::sync::Arc::make_mut(&mut cache);
                    if cache.document_dir().is_none() {
                        cache.set_document_dir(Some(dir));
                    }
                    let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
                    cache.set_project_dir(&dir);
                }
                cache
            });
        let skip_persist_target_warning = options.skip_persist_target_warning;
        let options = BuildOptions {
            asset_cache,
            ..options
        };

        let has_scenes = statements.iter().any(|s| matches!(s, Stmt::Scene { .. }));
        let mut report = if has_scenes {
            let report = Composition::build_with_options(statements, namespaces, options);
            BuildReport {
                output: BuildTarget::MultiScene(report.output),
                diagnostics: report.diagnostics,
            }
        } else {
            let report = Timeline::build_with_options(statements, namespaces, options);
            let mut diagnostics = report.diagnostics;
            // Warn about persistent actors in a truly single-scene file (no
            // successor), unless the caller speaks for persistence itself —
            // the web player does, so it opts out (`skip_persist_target_warning`).
            if !skip_persist_target_warning {
                for (label, flag) in report.output.persistence_flags_iter() {
                    if flag {
                        diagnostics.push(
                            Diagnostic::warning(
                                DiagnosticCode::PersistTargetNotCarried,
                                DiagnosticPhase::Build,
                                format!(
                                    "Actor '{}' is persisted but there is no successor scene to carry into.",
                                    label,
                                ),
                            )
                            .with_subject(label),
                        );
                    }
                }
            }
            BuildReport {
                output: BuildTarget::SingleScene(report.output),
                diagnostics,
            }
        };
        match &mut report.output {
            BuildTarget::SingleScene(timeline) => {
                timeline.validate_cue_range(
                    timeline.playback_duration_seconds(),
                    &mut report.diagnostics,
                );
            },
            BuildTarget::MultiScene(composition) => {
                for scene in composition.scenes.values_mut() {
                    scene.timeline.validate_cue_range(scene.duration_s, &mut report.diagnostics);
                }
            },
        }
        if let Some(path) = source_path {
            for diag in &mut report.diagnostics {
                if diag.location.path.is_none() {
                    diag.location.path = Some(path.to_path_buf());
                }
            }
            report.output.set_asset_source_base(path);
        }
        report
    }

    /// Build from AST with an extension context and `--set NAME=VALUE`
    /// overrides applied to the build environment.
    ///
    /// Convenience for the CLI, whose documents are always built under an
    /// extension context and may carry `--set` overrides. Overrides reach both
    /// single-scene programs and multi-scene compositions.
    pub fn from_ast_with_context_and_defines(
        statements: &[Stmt],
        namespaces: &std::collections::HashMap<String, Namespace>,
        source_path: Option<&std::path::Path>,
        context: std::sync::Arc<crate::extension_context::ExtensionContext>,
        defines: &[(String, String)],
    ) -> BuildReport<Self> {
        Self::build_with_options(
            statements,
            namespaces,
            source_path,
            BuildOptions::default().with_context(context).with_defines(defines),
        )
    }

    /// Returns the total duration in seconds, regardless of target type.
    ///
    /// This is the length the document *plays* for, so a single scene honours
    /// its declared `config { duration: N }` through
    /// [`Timeline::playback_duration_seconds`] — the GUI preview range and every
    /// export frame count come from here.
    pub fn duration_s(&self) -> f64 {
        match self {
            BuildTarget::SingleScene(timeline) => timeline.playback_duration_seconds(),
            BuildTarget::MultiScene(composition) => composition.global_duration_s,
        }
    }

    /// Scheduled audio segments on the global playback clock.
    pub fn audio_segments(&self) -> Vec<crate::timeline::AudioSegment> {
        match self {
            BuildTarget::SingleScene(timeline) => timeline.audio_segments().to_vec(),
            BuildTarget::MultiScene(composition) => composition.audio_segments(),
        }
    }

    /// Interactive pause points on the same global clock as frame sampling.
    pub fn pause_points_s(&self) -> impl DoubleEndedIterator<Item = f64> + '_ {
        let (local, global) = match self {
            Self::SingleScene(timeline) => (timeline.pause_points(), &[][..]),
            Self::MultiScene(composition) => (&[][..], composition.pause_points_s()),
        };
        local.iter().map(|&ms| ms as f64 / 1000.0).chain(global.iter().copied())
    }

    /// The next pause point strictly after the requested sample time.
    pub fn step_next(&self, seconds: f64) -> Option<f64> {
        super::presentation::next_pause(self.pause_points_s(), seconds)
    }

    /// The previous pause point strictly before the requested sample time.
    pub fn step_prev(&self, seconds: f64) -> Option<f64> {
        super::presentation::previous_pause(self.pause_points_s(), seconds)
    }

    /// Return the active scene name at `global_time_s`, or `None` for single-scene documents.
    pub fn active_scene_name_at(&self, global_time_s: f64) -> Option<String> {
        match self {
            BuildTarget::SingleScene(_) => None,
            BuildTarget::MultiScene(composition) => {
                let (name, _, _) = composition.evaluate(global_time_s);
                (!name.is_empty()).then_some(name)
            },
        }
    }

    fn active_timeline_at(&self, global_time_s: f64) -> Option<&Timeline> {
        match self {
            BuildTarget::SingleScene(timeline) => Some(timeline),
            BuildTarget::MultiScene(composition) => {
                let (name, _, _) = composition.evaluate(global_time_s);
                composition.scenes.get(&name).map(|entry| &entry.timeline)
            },
        }
    }

    /// Update pointer position/button state on the active scene's `Timeline`.
    pub fn update_pointer_at(&self, global_time_s: f64, x: f64, y: f64, down: bool) {
        if let Some(tl) = self.active_timeline_at(global_time_s) {
            tl.update_pointer(x, y, down);
        }
    }

    /// Dispatch a pointer event (`click`, `pointer_enter`, `pointer_leave`, `pointermove`)
    /// to the active scene's `Timeline`.
    pub fn dispatch_pointer_event_at(
        &self,
        global_time_s: f64,
        event: &str,
        x: f64,
        y: f64,
        down: bool,
    ) -> bool {
        self.active_timeline_at(global_time_s)
            .is_some_and(|tl| tl.dispatch_pointer_event(event, x, y, down))
    }

    /// Advance the independent `τ` interaction clock on the active scene's `Timeline`.
    pub fn advance_tau_at(&self, global_time_s: f64, dt_ms: f64) -> bool {
        self.active_timeline_at(global_time_s).is_some_and(|tl| tl.advance_tau(dt_ms))
    }

    /// Return the compile-time `FrameDeps` bitmask for the active scene at `global_time_s`.
    pub fn frame_deps_at(&self, global_time_s: f64) -> crate::timeline::interaction::FrameDeps {
        self.active_timeline_at(global_time_s)
            .map(Timeline::frame_deps)
            .unwrap_or_default()
    }

    /// Whether the active scene has any in-flight pose transitions on the `τ` clock.
    pub fn has_active_pose_transitions_at(&self, global_time_s: f64) -> bool {
        self.active_timeline_at(global_time_s)
            .is_some_and(Timeline::has_active_pose_transitions)
    }

    /// Whether the active scene declares any `on` event handlers (enables opt-in hit testing).
    pub fn has_on_events_at(&self, global_time_s: f64) -> bool {
        self.active_timeline_at(global_time_s).is_some_and(Timeline::has_on_events)
    }

    fn set_asset_source_base(&mut self, source_path: &std::path::Path) {
        let document_dir = source_path.parent();
        match self {
            BuildTarget::SingleScene(timeline) => {
                std::sync::Arc::make_mut(&mut timeline.asset_cache)
                    .set_base_dirs(document_dir, None);
            },
            BuildTarget::MultiScene(composition) => {
                for scene in composition.scenes.values_mut() {
                    std::sync::Arc::make_mut(&mut scene.timeline.asset_cache)
                        .set_base_dirs(document_dir, None);
                }
            },
        }
    }
}

impl Composition {
    /// Returns true if the composition has at least one scene.
    pub fn has_scenes(&self) -> bool {
        !self.scenes.is_empty()
    }

    /// Configure document/workspace base directories for relative asset URLs.
    pub fn set_asset_base_dirs(
        &mut self,
        document_dir: Option<&std::path::Path>,
        workspace_root: Option<&std::path::Path>,
    ) {
        for scene in self.scenes.values_mut() {
            scene.timeline.set_asset_base_dirs(document_dir, workspace_root);
        }
    }
}

/// Test-only shortcuts that keep the composition tests on the canonical build
/// path without repeating the option set at every call site.
#[cfg(test)]
impl Composition {
    pub(super) fn build_test(
        statements: &[Stmt],
        namespaces: &std::collections::HashMap<String, Namespace>,
    ) -> BuildReport<Self> {
        Self::build_with_options(statements, namespaces, BuildOptions::default())
    }
}

#[cfg(test)]
impl BuildTarget {
    pub(super) fn build_test(
        statements: &[Stmt],
        namespaces: &std::collections::HashMap<String, Namespace>,
    ) -> BuildReport<Self> {
        Self::build_with_options(statements, namespaces, None, BuildOptions::default())
    }
}
