use super::*;
use crate::app::*;

impl GuiShell {
    pub(crate) fn check_hot_reload(&mut self, app_time: Instant) {
        let source = &mut self.document_store.source;
        let revision = source.document.audio_waveform_revision(self.document_store.generation.0);
        let media_changed = self
            .workspace_store
            .media_watch
            .changed(app_time, revision, || source.document.narration_asset_paths());
        let subscriptions_changed = std::mem::take(&mut source.document.import_watches_dirty);
        let import_changed = self.workspace_store.import_watch.update(
            &source.document.import_sources,
            subscriptions_changed,
            app_time,
            self.workspace_store.file_repaint.as_ref(),
        ) && source.document.refresh_imports();
        if media_changed {
            self.schedule_external_rebuild(app_time);
        } else if import_changed {
            self.schedule_external_rebuild(
                app_time + std::time::Duration::from_millis(self.ui_store.rebuild_debounce_ms),
            );
        }
        if let Some(ref mut reloader) = self.workspace_store.hot_reloader {
            match reloader.update(app_time) {
                ReloadStatus::ShouldReload { path: _ } => {
                    // A successful local save also generates a filesystem event. Preserve
                    // the editor selection and the current build when disk already matches.
                    if std::fs::read_to_string(self.document_store.source.file_path())
                        .is_ok_and(|disk| disk == self.document_store.source.text())
                    {
                        return;
                    }
                    // LiveDocument: editor is the source of truth. If the editor
                    // has unsaved changes, route through the unsaved-changes dialog so
                    // the user can Save (which overwrites the on-disk edit) or Discard
                    // (which loads the external change). Guard with is_open to avoid
                    // re-prompting every frame while the watcher keeps firing.
                    if self.document_store.source.document.is_dirty {
                        if !self.ui_store.unsaved_changes.is_open {
                            self.ui_store.unsaved_changes.open(
                                crate::app::i18n::StatusText::message(
                                    "gui-unsaved-external-change",
                                    [],
                                ),
                                Command::Reload.into(),
                            );
                        }
                        return;
                    }
                    if let Err(err) = self.document_store.source.document.reload_from_disk() {
                        self.preview_store.preview.error = Some(err.to_string());
                        self.preview_store.preview.set_status_error(
                            crate::app::i18n::StatusText::message(
                                "gui-status-hot-reload-failed",
                                [],
                            ),
                        );
                    } else {
                        self.document_store.source.mark_saved();
                        self.document_store.source.source_epoch =
                            self.document_store.source.epoch().next();
                        self.document_store.source.editor.set_document(
                            &self.document_store.source.document.file_path,
                            self.document_store.source.document.source_text.clone(),
                        );
                        self.workspace_store.last_reload_time = Some(app_time);
                        self.preview_store.preview.status =
                            crate::app::i18n::StatusText::message("gui-status-file-reloaded", []);
                        self.preview_store.preview.error = None;
                        self.preview_store.pending_rebuild_at = Some(
                            std::time::Instant::now()
                                + std::time::Duration::from_millis(
                                    self.ui_store.rebuild_debounce_ms,
                                ),
                        );
                    }
                },
                ReloadStatus::NoChange => {},
            }
        }
    }

    pub(super) fn schedule_external_rebuild(&mut self, at: Instant) {
        let source = &mut self.document_store.source;
        source.media_changed = true;
        source.document.invalidate_media_identity();
        self.preview_store.in_flight_rebuild = None;
        self.preview_store.pending_rebuild_at = Some(at);
    }

    pub(crate) fn load(initial_path: PathBuf, show_welcome: bool) -> Self {
        let workspace_root = workspace_root_for(&initial_path);
        let persistence_path = persistence_path();
        let persistence = load_workspace_persistence(&persistence_path);
        let plugin_paths = persistence
            .as_ref()
            .and_then(|p| p.settings.as_ref())
            .map(|settings| settings.plugin_paths.clone())
            .unwrap_or_default();
        let plugin_manager = DocumentPluginManager::new_with_explicit_paths(
            initial_path.clone(),
            workspace_root.clone(),
            plugin_paths,
        );
        let (mut document, error, is_welcome) = if show_welcome {
            // No recent file persisted — show welcome screen
            let doc = DocumentSession::from_error(initial_path.clone());
            (doc, None, true)
        } else {
            let context = plugin_manager.context();
            let manifest = plugin_manager.manifest();
            match DocumentSession::load_with_extension(
                initial_path.clone(),
                context,
                manifest,
                Some(workspace_root.clone()),
            ) {
                Ok(document) => {
                    let error = document.last_rebuild_error.clone();
                    (document, error, false)
                },
                Err(error) => {
                    // Persisted file missing/deleted — fall back to welcome
                    let doc = DocumentSession::from_error(initial_path.clone());
                    (doc, Some(error.to_string()), true)
                },
            }
        };

        document.set_plugin_epoch(plugin_manager.epoch());

        let mut expanded_dirs = HashSet::from([workspace_root.clone()]);
        expand_file_ancestors(&workspace_root, &document.file_path, &mut expanded_dirs);
        let tree = persistence.as_ref().map(|p| p.tree.clone()).unwrap_or_else(default_tree);
        let window_size =
            persistence.as_ref().and_then(|p| p.window_size).unwrap_or([1440.0, 960.0]);
        let window_maximized =
            persistence.as_ref().and_then(|p| p.window_maximized).unwrap_or(false);
        let (hot_reloader, hot_reload_error) = if is_welcome {
            (None, None)
        } else {
            match HotReloader::new(&document.file_path) {
                Ok(reloader) => (Some(reloader), None),
                Err(err) => (None, Some(err)),
            }
        };
        let duration_s = document.duration_s.max(0.1);
        let mut preview = PreviewPaneState::new(duration_s, document.scene_dimensions);
        preview.playback.pause_points_s = document.pause_points_s();
        if has_source_load_failure(&document.diagnostics) {
            preview.set_status_error(crate::app::handlers::file::opened_status(&document));
        }
        preview.error = error.clone();

        let editor = EditorBuffer::new(&document.file_path, document.source_text.clone());

        let mut ui_store = UiStore::new(tree);
        if let Some(preset) = persistence.as_ref().and_then(|p| p.layout_preset) {
            ui_store.view.layout_preset = preset;
        }
        ui_store.recent_files = crate::app::persistence::load_recent_files();
        ui_store.view.welcome_open = is_welcome;

        // Apply persisted settings
        if let Some(s) = persistence.as_ref().and_then(|p| p.settings.as_ref()) {
            ui_store.view.language = crate::app::i18n::Language::from_key(&s.interface_language);
            ui_store.rebuild_debounce_ms = s.rebuild_debounce_ms;
            ui_store.scrub_step_s = s.scrub_step_s;
            ui_store.snap_fps = s.snap_fps;
            preview.overlay.grid_size = s.grid_size;
            ui_store.view.app_theme = match s.app_theme.as_str() {
                "light" => eparts::AppThemeChoice::Light,
                "dark" => eparts::AppThemeChoice::Dark,
                _ => eparts::AppThemeChoice::Auto,
            };
            ui_store.view.reduce_motion = s.reduce_motion;
            ui_store.view.density = match s.density.as_str() {
                "compact" => eparts::Density::Compact,
                _ => eparts::Density::Default,
            };
            ui_store.view.theme_dir = s.theme_dir.clone();
            ui_store.view.theme_name = s.theme_name.clone();
            ui_store.shortcut_overrides = s.shortcuts.clone();
        }

        // Autosave preferences live in `app_state.ron` (not the workspace layout
        // file), defaulting on when absent so older profiles gain recovery.
        let autosave_prefs = crate::app::persistence::load_autosave_prefs();
        ui_store.view.autosave = crate::app::stores::ui_store::AutosaveState::from_prefs(
            autosave_prefs.enabled,
            autosave_prefs.interval_s,
        );

        let shortcut_registry = match ShortcutRegistry::with_overrides(&ui_store.shortcut_overrides)
        {
            Ok(registry) => registry,
            Err(error) => {
                tracing::warn!(
                    "Failed to apply persisted shortcuts, dropping invalid overrides: {error}"
                );
                ui_store.shortcut_overrides.clear();
                ShortcutRegistry::new()
            },
        };

        let mut shell = Self {
            document_store: DocumentStore::new(document, editor),
            workspace_store: WorkspaceStore::new(
                workspace_root,
                expanded_dirs,
                persistence_path,
                hot_reloader,
                hot_reload_error,
            ),
            preview_store: PreviewStore::new(preview),
            ui_store,
            export_store: ExportStore::new(),
            narration_takes: crate::app::narration_takes::NarrationTakes::default(),
            rebuild_worker: RebuildWorker::start(),
            load_worker: crate::app::document::load_worker::LoadWorker::start(),
            pending_open: None,
            plugin_manager,
            external_commands: CommandQueue::new(),
            shortcut_registry,
            window_size,
            window_maximized,
        };
        shell
            .workspace_store
            .request_file_tree(shell.document_store.source.file_path(), false);
        if let Some(s) = persistence.as_ref().and_then(|p| p.settings.as_ref()) {
            shell.document_store.history.undo_limit = s.undo_limit;
        }

        let plugin_issues = shell.plugin_manager.snapshot().issues;
        if !plugin_issues.is_empty() {
            let message = plugin_issues
                .iter()
                .map(|issue| {
                    issue
                        .path
                        .as_ref()
                        .map(|path| format!("{}: {}", path.display(), issue.message))
                        .unwrap_or_else(|| issue.message.clone())
                })
                .collect::<Vec<_>>()
                .join("; ");
            shell.ui_store.toasts.push(Toast::warning(
                crate::app::i18n::StatusText::message(
                    "gui-file-plugin-load",
                    [("detail", message)],
                )
                .display(shell.ui_store.view.language)
                .into_owned(),
            ));
        }

        if !is_welcome {
            shell.document_store.publish_rebuild_result(
                error.is_none()
                    && !has_source_load_failure(&shell.document_store.source.document.diagnostics),
            );
            // Offer crash recovery when a newer sidecar exists. Runs before the
            // UI loop so the prompt's `is_open` is set on the first frame.
            shell.detect_recovery_prompt();
        }
        shell
    }
}
