use super::*;
use crate::app::i18n::StatusText;
use crate::app::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InitialLoadSource {
    Cli(PathBuf),
    Recent(PathBuf),
    Welcome,
}

/// Resolve a CLI path relative to the current working directory.
///
/// Canonicalizes when the target exists so symlinks and `..` collapse; when the
/// target is missing or unreadable, keeps a clean lexically normalized absolute
/// path so error notices display an unambiguous location.
pub(crate) fn resolve_cli_path(path: PathBuf) -> PathBuf {
    let abs = std::path::absolute(&path).unwrap_or(path);
    match std::fs::canonicalize(&abs) {
        Ok(canonical) => canonical,
        Err(_) => clean_path_lexically(&abs),
    }
}

fn clean_path_lexically(path: &Path) -> PathBuf {
    use std::path::Component;

    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {},
            Component::ParentDir => {
                if !matches!(
                    out.components().next_back(),
                    Some(Component::RootDir | Component::Prefix(_))
                ) && out.file_name().is_some()
                {
                    out.pop();
                } else if !out.has_root() {
                    out.push(component.as_os_str());
                }
            },
            other => out.push(other.as_os_str()),
        }
    }
    out
}

impl GuiShell {
    pub(crate) fn check_hot_reload(&mut self, app_time: Instant) {
        let source = &mut self.document_store.source;
        let subscriptions_changed = std::mem::take(&mut source.document.build_source_watches_dirty);
        let build_source_changed = self.workspace_store.build_source_watch.update(
            &source.document.build_sources,
            subscriptions_changed,
            app_time,
            self.workspace_store.file_repaint.as_ref(),
        ) && source.document.refresh_build_sources();
        if build_source_changed {
            self.schedule_external_rebuild(
                app_time + std::time::Duration::from_millis(self.ui_store.rebuild_debounce_ms),
            );
        }
        if let Some(reloader) = &mut self.workspace_store.hot_reloader
            && matches!(reloader.update(app_time), ReloadStatus::ShouldReload { .. })
        {
            self.reload_changed_entry(app_time);
        }
    }

    pub(super) fn reload_changed_entry(&mut self, app_time: Instant) -> bool {
        let source = &mut self.document_store.source;
        let text = match std::fs::read_to_string(source.file_path()) {
            Ok(text) => text,
            Err(error) => {
                let error = crate::error::GuiError::Io {
                    path: source.file_path().to_owned(),
                    source: error,
                };
                self.preview_store.preview.error = Some(error.to_string());
                self.preview_store
                    .preview
                    .set_status_error(StatusText::message("gui-status-hot-reload-failed", []));
                return true;
            },
        };
        if text == source.text() {
            return false;
        }
        if source.is_dirty() {
            if !self.ui_store.unsaved_changes.is_open {
                self.ui_store.unsaved_changes.open(
                    StatusText::message("gui-unsaved-external-change", []),
                    Command::Reload.into(),
                );
            }
            return true;
        }
        {
            let path = self.document_store.source.file_path().to_path_buf();
            self.document_store.replace_text_without_snapshot(text);
            self.document_store.source.mark_saved();
            self.document_store.history.undo_stack.clear();
            self.document_store.history.redo_stack.clear();
            crate::app::document::clear_recovery(&path);
            self.workspace_store.note_saved_document();
            self.workspace_store.last_reload_time = Some(app_time);
            self.preview_store.preview.status = StatusText::message("gui-status-file-reloaded", []);
            self.preview_store.preview.error = None;
            self.preview_store.pending_rebuild_at = Some(
                app_time + std::time::Duration::from_millis(self.ui_store.rebuild_debounce_ms),
            );
        }
        true
    }

    pub(super) fn schedule_external_rebuild(&mut self, at: Instant) {
        let source = &mut self.document_store.source;
        source.media_changed = true;
        source.document.invalidate_media_identity();
        self.preview_store.in_flight_rebuild = None;
        self.preview_store.pending_rebuild_at = Some(at);
    }

    #[cfg(test)]
    pub(crate) fn load(initial_path: PathBuf, show_welcome: bool) -> Self {
        let source = if show_welcome {
            InitialLoadSource::Welcome
        } else {
            InitialLoadSource::Recent(initial_path)
        };
        Self::load_with_source(source)
    }

    pub(crate) fn load_with_source(source: InitialLoadSource) -> Self {
        let (initial_path, is_cli, show_welcome) = match source {
            InitialLoadSource::Cli(path) => (resolve_cli_path(path), true, false),
            InitialLoadSource::Recent(path) => (path, false, false),
            InitialLoadSource::Welcome => (default_file_path(), false, true),
        };
        let workspace_root = workspace_root_for(&initial_path);
        let persistence_path = persistence_path();
        let persistence = load_workspace_persistence(&persistence_path);
        let entry_observation =
            (!show_welcome).then(|| animatix_syntax::module::DiskSource::capture(&initial_path));
        let (document, error, is_welcome, cli_open_error) = if show_welcome {
            // No recent file persisted — show welcome screen
            let doc = DocumentSession::from_error(initial_path.clone());
            (doc, None, true, None)
        } else {
            match DocumentSession::load_with_workspace(
                initial_path.clone(),
                Some(workspace_root.clone()),
            ) {
                Ok(document) => {
                    let error = document.last_rebuild_error.clone();
                    (document, error, false, None)
                },
                Err(error) => {
                    let status_detail = error.to_string();
                    let cli_error = is_cli.then(|| {
                        let concise_detail = match &error {
                            crate::error::GuiError::Io { source, .. } => source.to_string(),
                            _ => status_detail.clone(),
                        };
                        (initial_path.clone(), concise_detail)
                    });
                    let doc = DocumentSession::from_error(initial_path.clone());
                    (doc, Some(status_detail), true, cli_error)
                },
            }
        };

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
            match HotReloader::with_observation(&document.file_path, entry_observation) {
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
        ui_store.view.preserve_app_state_on_exit = cli_open_error.is_some();
        if !is_welcome && (error.is_some() || has_source_load_failure(&document.diagnostics)) {
            crate::app::handlers::ui::fallback_to_write_mode_on_build_error(&mut ui_store);
        }

        if let Some(s) = persistence.as_ref().and_then(|p| p.settings.as_ref()) {
            apply_persisted_settings(&mut ui_store, &mut preview, s);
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

        let document_store = DocumentStore::new(document, editor);
        let workspace_store = WorkspaceStore::new(
            workspace_root,
            expanded_dirs,
            persistence_path,
            hot_reloader,
            hot_reload_error,
        );
        let preview_store = PreviewStore::new(preview);
        if cfg!(test) {
            ui_store.view.mcp_bridge_enabled = false;
        }
        let mcp_bridge_enabled = ui_store.view.mcp_bridge_enabled;
        let mcp_bridge = crate::app::mcp_bridge::StudioBridge::new(
            &document_store,
            &workspace_store,
            &preview_store,
            &ui_store,
            mcp_bridge_enabled,
        );
        let mut shell = Self {
            document_store,
            workspace_store,
            preview_store,
            ui_store,
            export_store: ExportStore::new(),
            narration_takes: crate::app::narration_takes::NarrationTakes::default(),
            mcp_bridge,
            rebuild_worker: RebuildWorker::start(),
            load_worker: crate::app::document::load_worker::LoadWorker::start(),
            pending_open: None,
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

        if let Some((failed_path, detail)) = cli_open_error {
            let status = StatusText::message(
                "gui-cli-open-failed",
                [
                    ("path", failed_path.display().to_string()),
                    ("detail", detail),
                ],
            );
            let message = status.display(shell.ui_store.view.language).into_owned();
            shell.preview_store.preview.set_status_error(status);
            let mut toast = Toast::error(message);
            toast.duration = std::time::Duration::from_secs(8);
            shell.ui_store.toasts.push(toast);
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

fn apply_persisted_settings(
    ui_store: &mut UiStore,
    preview: &mut PreviewPaneState,
    s: &SettingsPersistence,
) {
    ui_store.view.language = crate::app::i18n::Language::from_key(&s.interface_language);
    ui_store.rebuild_debounce_ms = s.rebuild_debounce_ms;
    if s.scrub_step_s.is_finite() && s.scrub_step_s > 0.0 {
        ui_store.scrub_step_s = s.scrub_step_s;
    }
    if s.snap_fps.is_finite() && s.snap_fps > 0.0 {
        ui_store.snap_fps = s.snap_fps;
    }
    if s.grid_size.is_finite() && s.grid_size > 0.0 {
        preview.overlay.grid_size = s.grid_size;
    }
    ui_store.view.app_theme = match s.app_theme.as_str() {
        "light" => eparts::AppThemeChoice::Light,
        "dark" => eparts::AppThemeChoice::Dark,
        _ => eparts::AppThemeChoice::Auto,
    };
    ui_store.view.reduce_motion = s.reduce_motion;
    ui_store.view.mcp_bridge_enabled = s.mcp_bridge_enabled;
    ui_store.view.density = match s.density.as_str() {
        "compact" => eparts::Density::Compact,
        _ => eparts::Density::Default,
    };
    ui_store.view.theme_dir = s.theme_dir.clone();
    ui_store.view.theme_name = s.theme_name.clone();
    ui_store.shortcut_overrides = s.shortcuts.clone();
}
