//! Timeline/composition rebuilds, background rebuild application, and scene sizing.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use animatix::composition::BuildTarget;
use animatix::timeline::SceneDimensions;
use animatix_syntax::source_index::SourceIndex;

use super::DocumentSession;
use super::load::diagnostics_from_module_error;
use crate::error::GuiError;

pub(crate) type ModifierCache = std::sync::Arc<animatix::timeline::ModifierCache>;

impl DocumentSession {
    pub(crate) fn invalidate_build_context(&mut self) {
        self.last_source_hash = None;
        self.last_overrides_hash = None;
        self.record_build_sources(Default::default(), true);
        self.cached_expanded = None;
        self.source_timing = Default::default();
    }

    /// Apply document/workspace base directories to every active asset cache.
    fn apply_asset_base_dirs(&mut self) {
        let document_dir = self.file_path.parent();
        let workspace_root = self.workspace_root.as_deref();
        if let Some(timeline) = &mut self.timeline {
            timeline.set_asset_base_dirs(document_dir, workspace_root);
        }
        if let Some(composition) = &mut self.composition {
            composition.set_asset_base_dirs(document_dir, workspace_root);
        }
    }

    pub fn rebuild(&mut self) -> Result<(), GuiError> {
        let asset_cache = self.asset_cache();
        self.rebuild_with_asset_cache(asset_cache)
    }

    pub(crate) fn modifier_caches(&self) -> Vec<ModifierCache> {
        if let Some(timeline) = &self.timeline {
            return timeline.modifier_cache().into_iter().collect();
        }
        self.composition
            .iter()
            .flat_map(|composition| composition.scenes.values())
            .filter_map(|scene| scene.timeline.modifier_cache())
            .collect()
    }

    /// Rebuild using an asset cache carried from a previous build.
    pub fn rebuild_with_asset_cache(
        &mut self,
        asset_cache: Option<std::sync::Arc<animatix::timeline::assets::AssetCache>>,
    ) -> Result<(), GuiError> {
        self.rebuild_with_caches(asset_cache, &self.modifier_caches(), &[])
    }

    pub(crate) fn rebuild_with_caches(
        &mut self,
        asset_cache: Option<std::sync::Arc<animatix::timeline::assets::AssetCache>>,
        modifier_caches: &[ModifierCache],
        draft_cues: &[animatix::narration::DraftCueTime],
    ) -> Result<(), GuiError> {
        // A failed build must retry even when the last-good timeline is retained.
        let mut hasher = DefaultHasher::new();
        self.source_text.hash(&mut hasher);
        let source_hash = hasher.finish();
        let overrides_hash = self.session_overrides.hash();
        if self.last_source_hash == Some(source_hash)
            && self.last_overrides_hash == Some(overrides_hash)
            && self.last_rebuild_error.is_none()
            && !self.build_sources.iter().any(|(path, observed)| observed.changed(path))
            && (self.timeline.is_some() || self.composition.is_some())
        {
            // Undo may restore the last built text before the debounced build runs.
            self.source_timing = super::source_timing::SourceTiming::from_document(self);
            return Ok(());
        }

        let result = match self.load_program() {
            Ok(result) => result,
            Err(err) => {
                let err_string = err.to_string();
                self.last_rebuild_error = Some(err_string.clone());
                self.raw_statements = None;
                self.expanded_statements = None;
                self.source_index = None;
                self.namespaces = HashMap::new();
                // Retain component metadata from the last-good build.
                self.timeline = None;
                self.composition = None;
                self.active_scene = None;
                self.source_timing = Default::default();
                self.diagnostics = diagnostics_from_module_error(&err, &self.file_path);
                self.duration_s = 0.1;
                self.scene_dimensions = SceneDimensions::default();
                return Err(GuiError::Build {
                    message: err_string,
                });
            },
        };

        let expanded = match result.expanded {
            Ok(expanded) => expanded,
            Err(error) => {
                let message = error.to_string();
                self.diagnostics = result.type_diagnostics;
                self.diagnostics.extend(error.diagnostics);
                self.last_rebuild_error = Some(message.clone());
                return Err(GuiError::Build { message });
            },
        };

        if let Some(error) = result.type_diagnostics.iter().find(|diagnostic| diagnostic.is_error())
        {
            let message = error.message.clone();
            self.diagnostics = result.type_diagnostics;
            self.last_rebuild_error = Some(message.clone());
            return Err(GuiError::Build { message });
        }

        // Load project + global custom themes and watch their source files for hot reload.
        let (raw_themes, load_warnings) =
            animatix_analyzer::themes::load_theme_catalog(Some(&self.file_path));
        for warning in &load_warnings {
            tracing::warn!(
                "Theme config warning ({}): {}",
                warning
                    .path
                    .as_deref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<theme>".into()),
                warning.message
            );
        }
        for watched_path in &raw_themes.watched_paths {
            let observed = animatix_syntax::module::DiskSource::capture(watched_path);
            self.build_sources
                .entry(watched_path.clone())
                .and_modify(|earlier| earlier.observe_also(&observed))
                .or_insert(observed);
        }
        let (resolved_themes, resolve_warnings) =
            animatix::timeline::ThemeCatalog::from_raw(&raw_themes);
        for warning in &resolve_warnings {
            tracing::warn!(
                "Theme resolution warning ({}): {}",
                warning
                    .path
                    .as_deref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<theme>".into()),
                warning.message
            );
        }
        let theme_catalog = std::sync::Arc::new(resolved_themes);
        self.theme_catalog = std::sync::Arc::clone(&theme_catalog);

        // Build source index from raw (non-expanded) statements
        let source_index = SourceIndex::build(&result.raw_statements);

        let mut build_options = animatix::timeline::BuildOptions {
            quality: Some(animatix::timeline::BuildQuality::Draft),
            draft_cue_times: animatix::narration::DraftCueTimes::new(draft_cues),
            function_context: Some(&result.function_context),
            asset_cache: Some(
                asset_cache.unwrap_or_else(animatix_render::video_assets::native_asset_cache),
            ),
            observe_disk_sources: true,
            modifier_caches,
            evolve_bake_cache: Some(std::sync::Arc::clone(&self.evolve_bake_cache)),
            ..Default::default()
        }
        .with_expanded(&expanded);
        if !theme_catalog.is_empty() {
            build_options = build_options.with_theme_catalog(std::sync::Arc::clone(&theme_catalog));
        }
        if !self.session_overrides.is_empty() {
            let current_schema = animatix::timeline::extract_work_input_schema(
                &expanded.statements,
                &result.namespaces,
                Some(&theme_catalog),
            );
            self.session_overrides.prune_against_schema(&current_schema);
        }
        if !self.session_overrides.is_empty() {
            build_options = build_options.with_input_values(self.session_overrides.values());
        }

        let report = BuildTarget::build_with_options(
            &expanded.statements,
            &result.namespaces,
            Some(&self.file_path),
            build_options,
        );
        match &report.output {
            BuildTarget::SingleScene(timeline) => self.observe_asset_inputs([timeline]),
            BuildTarget::MultiScene(composition) => {
                self.observe_asset_inputs(composition.scenes.values().map(|scene| &scene.timeline))
            },
        }
        let mut all_diagnostics = result.type_diagnostics;
        all_diagnostics.extend(report.diagnostics);
        if let Some(error) = all_diagnostics.iter().find(|diagnostic| {
            diagnostic.severity == animatix_syntax::diagnostics::DiagnosticSeverity::Error
        }) {
            let message = error.message.clone();
            self.diagnostics = all_diagnostics;
            self.last_rebuild_error = Some(message.clone());
            return Err(GuiError::Build { message });
        }
        self.last_rebuild_error = None;
        self.duration_s = report.output.duration_s().max(0.1);
        self.scene_dimensions = report.output.canvas_dimensions();
        self.raw_statements = Some(result.raw_statements);
        self.expanded_statements = Some(expanded.statements);
        self.source_index = Some(source_index);
        self.namespaces = result.namespaces;
        self.components = result.components;
        self.module_fns = result.module_fns;
        self.diagnostics = all_diagnostics;
        // Plot paths are keyed by parameter hash; unchanged plots reuse their paths.
        let old_plot_cache = self
            .timeline
            .as_ref()
            .map(|t| t.plot_path_cache.clone())
            .or_else(|| {
                self.composition.as_ref().and_then(|c| {
                    c.scenes.values().next().map(|s| s.timeline.plot_path_cache.clone())
                })
            })
            .unwrap_or_default();

        match report.output {
            BuildTarget::SingleScene(mut timeline) => {
                timeline.plot_path_cache = old_plot_cache;
                self.timeline = Some(timeline);
                self.composition = None;
                self.active_scene = None;
            },
            BuildTarget::MultiScene(mut composition) => {
                if self
                    .active_scene
                    .as_ref()
                    .is_none_or(|scene| !composition.scenes.contains_key(scene))
                {
                    self.active_scene = composition.declaration_order.first().cloned();
                }
                for scene in composition.scenes.values_mut() {
                    scene.timeline.plot_path_cache.clone_from(&old_plot_cache);
                }
                self.timeline = None;
                self.composition = Some(composition);
            },
        }

        self.source_timing = super::source_timing::SourceTiming::from_document(self);

        // Relative asset URLs need the document/workspace base directories.
        self.apply_asset_base_dirs();

        self.last_source_hash = Some(source_hash);
        self.last_overrides_hash = Some(self.session_overrides.hash());

        Ok(())
    }

    fn observe_asset_inputs<'a>(
        &mut self,
        timelines: impl IntoIterator<Item = &'a animatix::timeline::Timeline>,
    ) {
        for inputs in timelines.into_iter().filter_map(|t| t.asset_cache().disk_sources()) {
            for (path, observed) in inputs {
                self.build_sources
                    .entry(path.clone())
                    .and_modify(|earlier| earlier.observe_also(observed))
                    .or_insert_with(|| observed.clone());
            }
        }
    }

    /// Apply a successful background rebuild output to this session.
    /// Carries forward caches (plot_path_cache, modifier programs) from the
    /// current session since the background worker started from a fresh session.
    pub fn apply_rebuild_output(
        &mut self,
        output: crate::app::document::rebuild_output::RebuildOutput,
        source_hash: u64,
    ) {
        // Reuse parameter-hashed plot paths, as in the foreground build.
        let old_plot_cache = self
            .timeline
            .as_ref()
            .map(|t| t.plot_path_cache.clone())
            .or_else(|| {
                self.composition.as_ref().and_then(|c| {
                    c.scenes.values().next().map(|s| s.timeline.plot_path_cache.clone())
                })
            })
            .unwrap_or_default();

        self.last_rebuild_error = None;
        self.raw_statements = Some(output.raw_statements);
        self.expanded_statements = Some(output.expanded_statements);
        self.namespaces = output.namespaces;
        self.components = output.components;
        self.module_fns = output.module_fns;
        self.source_index = Some(output.source_index);
        self.diagnostics = output.diagnostics;
        self.source_timing = output.source_timing;
        self.duration_s = output.duration_s;
        self.scene_dimensions = output.scene_dimensions;
        self.theme_catalog = output.theme_catalog;
        self.last_source_hash = Some(source_hash);
        self.last_overrides_hash = Some(output.effective_overrides.hash());
        if self.session_overrides.hash() == output.request_overrides_hash {
            self.session_overrides = output.effective_overrides;
        }

        if let Some(mut timeline) = output.timeline {
            timeline.plot_path_cache = old_plot_cache;
            self.timeline = Some(timeline);
            self.composition = None;
            self.active_scene = None;
        } else if let Some(mut composition) = output.composition {
            if self
                .active_scene
                .as_ref()
                .is_none_or(|scene| !composition.scenes.contains_key(scene))
            {
                self.active_scene = composition.declaration_order.first().cloned();
            }
            for scene in composition.scenes.values_mut() {
                scene.timeline.plot_path_cache.clone_from(&old_plot_cache);
            }
            self.timeline = None;
            self.composition = Some(composition);
        } else {
            self.timeline = None;
            self.composition = None;
            self.active_scene = None;
        }
        self.apply_asset_base_dirs();
    }

    /// Record a failed background build without replacing the last-good AST,
    /// timeline or source index.
    pub fn apply_rebuild_failure(
        &mut self,
        failure: &crate::app::document::rebuild_output::RebuildFailure,
    ) {
        self.last_rebuild_error = Some(failure.error.clone());
        self.diagnostics = failure.diagnostics.clone();
        if self.source_index.is_none() {
            self.source_index = failure.partial_source_index.clone();
        }
    }

    /// Returns the asset cache carried by the current timeline or composition.
    pub fn asset_cache(&self) -> Option<std::sync::Arc<animatix::timeline::assets::AssetCache>> {
        self.timeline.as_ref().map(|timeline| timeline.asset_cache_arc()).or_else(|| {
            self.composition.as_ref().and_then(|composition| {
                composition.scenes.values().next().map(|scene| scene.timeline.asset_cache_arc())
            })
        })
    }
}
