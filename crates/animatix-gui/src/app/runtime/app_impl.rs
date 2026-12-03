use super::helpers::*;
use super::*;

impl AnimatixApp {
    pub(super) fn new(
        cc: &eframe::CreationContext<'_>,
        initial_path: PathBuf,
        show_welcome: bool,
        perf_log: Option<crate::app::perf_log::PerfLogSink>,
    ) -> Result<Self, String> {
        let render_state = cc
            .wgpu_render_state
            .as_ref()
            .ok_or_else(|| "eframe wgpu render state not available".to_string())?;

        let device = &render_state.device;
        let queue = &render_state.queue;

        // Set up theme: detect OS appearance, resolve the persisted choice, apply.
        // (Resolved after `shell` is loaded below, since the choice is persisted there.)
        let system_is_dark = detect_system_dark();

        // Register egui defaults, Phosphor icons, and a system CJK fallback.
        crate::fonts::install_fonts(&cc.egui_ctx);

        let preview_surface = PreviewSurface::new(device, queue)
            .map_err(|e| format!("Preview surface init failed: {e}"))?;
        let mut shell = GuiShell::load(initial_path, show_welcome);
        let ctx = cc.egui_ctx.clone();
        shell.workspace_store.set_file_repaint(ctx.clone());
        shell
            .workspace_store
            .file_tree_loader
            .set_repaint(move || ctx.request_repaint());

        let choice = shell.ui_store.view.app_theme;
        let theme = crate::app::design_tokens::workbench::theme(choice, system_is_dark);
        eparts::set_theme(&cc.egui_ctx, theme);
        install_theme(&cc.egui_ctx, &theme, choice.is_dark(system_is_dark));

        let initial_density = shell.ui_store.view.density;

        #[cfg(feature = "theme-json")]
        let (theme_registry, theme_registry_watcher, theme_error) =
            if let Some(dir) = shell.ui_store.view.theme_dir.clone() {
                let registry = ThemeRegistry::from_directory(&dir);
                let watcher = ThemeRegistryWatcher::new(&dir);
                (
                    registry.as_ref().ok().cloned(),
                    watcher.ok(),
                    registry.err().map(|e| e.to_string()),
                )
            } else {
                (None, None, None)
            };

        let audio_engine = match AudioEngine::new() {
            Ok(engine) => Some(engine),
            Err(e) => {
                tracing::warn!("Audio playback not available: {e}");
                None
            },
        };

        // Dev-only: start with a named layout preset so screenshots can cover
        // each preset without driving the UI.
        #[cfg(feature = "dev-screenshots")]
        let shell = {
            let mut shell = shell;
            let preset = match std::env::var("ANIMATIX_LAYOUT_PRESET")
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "code" | "write" => Some(crate::app::LayoutPreset::Code),
                "animate" | "review" | "inspect" | "focus" => {
                    Some(crate::app::LayoutPreset::Animate)
                },
                _ => None,
            };
            if let Some(preset) = preset {
                let _ = crate::app::handlers::ui::handle_apply_layout(&mut shell.ui_store, preset);
            }
            shell
        };

        Ok(Self {
            shell,
            preview_surface,
            preview_texture_id: None,
            audio_engine,
            system_is_dark,
            last_theme_probe: Some(std::time::Instant::now()),
            applied_theme_signature: Some((choice, system_is_dark)),
            applied_motion_preference: None,
            applied_density: Some(initial_density),
            #[cfg(feature = "theme-json")]
            theme_registry,
            #[cfg(feature = "theme-json")]
            theme_registry_watcher,
            #[cfg(feature = "theme-json")]
            theme_error,
            perf_log,
            #[cfg(feature = "dev-screenshots")]
            screenshot: ScreenshotSession::from_env(),
        })
    }

    #[cfg(feature = "theme-json")]
    pub(super) fn update_json_theme(&mut self, ctx: &egui::Context) {
        let desired = self.shell.ui_store.view.theme_dir.clone();
        let current_dir =
            self.theme_registry_watcher.as_ref().map(|watcher| watcher.directory().clone());
        if current_dir != desired {
            self.theme_registry = None;
            self.theme_registry_watcher = None;
            self.theme_error = None;
            self.shell.ui_store.view.theme_names.clear();
            self.shell.ui_store.view.theme_error = None;
            if let Some(dir) = desired {
                match ThemeRegistry::from_directory(&dir) {
                    Ok(registry) => {
                        self.theme_registry = Some(registry);
                        self.shell.ui_store.view.theme_names = self
                            .theme_registry
                            .as_ref()
                            .map(ThemeRegistry::names)
                            .unwrap_or_default();
                    },
                    Err(error) => {
                        self.theme_error = Some(error.to_string());
                        self.shell.ui_store.view.theme_error = self.theme_error.clone();
                    },
                }
                match ThemeRegistryWatcher::new(&dir) {
                    Ok(watcher) => self.theme_registry_watcher = Some(watcher),
                    Err(error) => {
                        self.theme_error = Some(error);
                        self.shell.ui_store.view.theme_error = self.theme_error.clone();
                    },
                }
            }
        }

        if let Some(watcher) = &mut self.theme_registry_watcher {
            match watcher.update(std::time::Instant::now()) {
                ThemeRegistryWatcherEvent::Reloaded(registry) => {
                    let names = registry.names();
                    self.theme_registry = Some(registry);
                    self.theme_error = None;
                    self.shell.ui_store.view.theme_names = names;
                    self.shell.ui_store.view.theme_error = None;
                },
                ThemeRegistryWatcherEvent::Error(error) => {
                    self.theme_error = Some(error.clone());
                    self.shell.ui_store.view.theme_error = Some(error);
                },
                ThemeRegistryWatcherEvent::NoChange => {},
            }
        }

        if let (Some(registry), Some(name)) =
            (&self.theme_registry, &self.shell.ui_store.view.theme_name)
        {
            let dark = self.shell.ui_store.view.app_theme.is_dark(self.system_is_dark);
            if registry.install(ctx, name, dark) {
                let theme = eparts::theme_from_ctx(ctx);
                install_theme(ctx, &theme, dark);
                self.applied_theme_signature =
                    Some((self.shell.ui_store.view.app_theme, self.system_is_dark));
            }
        }
    }

    pub(super) fn handle_keyboard_shortcuts(&mut self, ctx: &egui::Context) {
        use crate::app::interaction::keyboard::{FocusContext, KeyboardAction};
        let view = &self.shell.ui_store.view;
        if view.settings_open {
            return;
        }
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            // A dialog or drawer handles its own dismissal after keyboard dispatch.
            if self.shell.modal_open()
                || (!view.preview_fullscreen && view.compact_drawer.is_some())
            {
                return;
            }
            if view.preview_fullscreen
                && ctx
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.handle_escape_shortcut();
                return;
            }
        }
        let focus = FocusContext {
            text_edit_focused: ctx.text_edit_focused(),
            inline_edit_active: false,
            command_palette_open: self.shell.ui_store.view.command_palette_open,
            find_replace_open: self.shell.ui_store.view.find_replace_open,
            unsaved_dialog_open: self.shell.ui_store.unsaved_changes.is_open,
        };

        if let Some(action) = self.shell.shortcut_registry.check(ctx, &focus) {
            match action {
                KeyboardAction::Undo => {
                    self.shell.ui_store.pending_actions.push_back(Command::Undo.into());
                },
                KeyboardAction::Redo => {
                    self.shell.ui_store.pending_actions.push_back(Command::Redo.into());
                },
                KeyboardAction::Save => {
                    self.shell.ui_store.pending_actions.push_back(Command::Save.into());
                },
                KeyboardAction::Reload => {
                    self.shell.ui_store.pending_actions.push_back(Command::Reload.into());
                },
                KeyboardAction::Rebuild => {
                    self.shell.ui_store.pending_actions.push_back(Command::Rebuild.into());
                },
                KeyboardAction::TogglePlayback => {
                    if self.shell.preview_store.preview.playback.presentation_mode {
                        self.shell.ui_store.pending_actions.push_back(Command::StepNext.into());
                    } else {
                        self.shell
                            .ui_store
                            .pending_actions
                            .push_back(Command::TogglePlayback.into());
                    }
                },
                KeyboardAction::StepNext => {
                    self.shell.ui_store.pending_actions.push_back(Command::StepNext.into());
                },
                KeyboardAction::StepPrevious => {
                    self.shell.ui_store.pending_actions.push_back(Command::StepPrevious.into());
                },
                KeyboardAction::TogglePresentationMode => {
                    self.shell
                        .ui_store
                        .pending_actions
                        .push_back(Command::TogglePresentationMode.into());
                },
                KeyboardAction::PrevKeyframe => {
                    self.shell.ui_store.pending_actions.push_back(Command::PrevKeyframe.into());
                },
                KeyboardAction::NextKeyframe => {
                    self.shell.ui_store.pending_actions.push_back(Command::NextKeyframe.into());
                },
                KeyboardAction::FrameStepForward => {
                    self.shell.ui_store.pending_actions.push_back(Command::FrameStepForward.into());
                },
                KeyboardAction::FrameStepBackward => {
                    self.shell
                        .ui_store
                        .pending_actions
                        .push_back(Command::FrameStepBackward.into());
                },
                KeyboardAction::ZoomToSelection => {
                    self.shell.ui_store.pending_actions.push_back(Command::ZoomToSelection.into());
                },
                KeyboardAction::ZoomToAll => {
                    self.shell.ui_store.pending_actions.push_back(Command::ZoomToAll.into());
                },
                KeyboardAction::OpenCommandPalette => {
                    self.shell
                        .ui_store
                        .pending_actions
                        .push_back(ShellAction::View(ViewAction::OpenCommandPalette));
                },
                KeyboardAction::OpenFindReplace => {
                    self.shell
                        .ui_store
                        .pending_actions
                        .push_back(ShellAction::View(ViewAction::OpenFindReplace));
                },
                KeyboardAction::Escape => {
                    self.handle_escape_shortcut();
                },
                KeyboardAction::EditSync => {
                    self.shell.ui_store.pending_actions.push_back(Command::ToggleEditorSync.into());
                },
                KeyboardAction::SelectScene(index) => {
                    let scene_names = self.shell.document_store.source.document.scene_names();
                    if (*index as usize) < scene_names.len() {
                        self.shell.ui_store.pending_actions.push_back(
                            Command::SelectScene(scene_names[*index as usize].clone()).into(),
                        );
                    }
                },
                KeyboardAction::ScrubBackward => self.handle_review_scrub(-1.0),
                KeyboardAction::ScrubForward => self.handle_review_scrub(1.0),
                KeyboardAction::ToggleInspector => {
                    self.shell
                        .ui_store
                        .pending_actions
                        .push_back(ShellAction::View(ViewAction::ShowInspector));
                },
                KeyboardAction::ToggleCode => {
                    self.shell
                        .ui_store
                        .pending_actions
                        .push_back(ShellAction::View(ViewAction::ShowCode));
                },
            }
        }
    }

    /// Arrow keys move the review playhead or step through presentation stops.
    fn handle_review_scrub(&mut self, direction: f64) {
        let command = if self.shell.preview_store.preview.playback.presentation_mode {
            if direction > 0.0 {
                Command::StepNext
            } else {
                Command::StepPrevious
            }
        } else {
            Command::ScrubTo(
                self.shell.preview_store.preview.playback.current_time_s()
                    + direction * self.shell.ui_store.scrub_step_s,
            )
        };
        self.shell.ui_store.pending_actions.push_back(command.into());
    }

    /// Escape: leave presentation mode or cancel a marquee selection.
    fn handle_escape_shortcut(&mut self) {
        apply_escape_shortcut(&mut self.shell.ui_store, &mut self.shell.preview_store.preview);
    }

    pub(super) fn sync_preview_surface(&mut self, frame: &mut eframe::Frame) -> Result<(), String> {
        // Capture last-good fallback before any mutable borrows
        let fallback = if self.shell.document_store.source.document.timeline.is_none()
            && self.shell.document_store.source.document.composition.is_none()
        {
            self.shell.document_store.last_good_snapshot()
        } else {
            None
        };

        let dimensions = fallback
            .as_ref()
            .map(|s| s.scene_dimensions)
            .unwrap_or(self.shell.document_store.source.document.scene_dimensions);
        let render_state = frame
            .wgpu_render_state()
            .ok_or_else(|| "wgpu render state not available".to_string())?;
        let device = &render_state.device;
        let queue = &render_state.queue;

        self.preview_surface.set_dimensions(device, dimensions);

        if self.shell.preview_store.preview_dirty {
            use animatix::timeline::{SpatialDepthMode, SpatialHitMode};
            let render_start = std::time::Instant::now();
            let displayed_time = self.shell.preview_store.preview.playback.current_time_s();
            let document = &self.shell.document_store.source.document;
            let defer_spatial_hits = fallback.is_none()
                && if let Some(composition) = &document.composition {
                    let (scene, _, blend) = composition.evaluate(displayed_time);
                    blend.is_none()
                        && composition
                            .scenes
                            .get(&scene)
                            .is_some_and(|scene| scene.timeline.uses_spatial_raster())
                } else {
                    document
                        .active_timeline()
                        .is_some_and(|timeline| timeline.uses_spatial_raster())
                };
            let debug = animatix::timeline::DebugRenderOptions {
                draw_bounds: self.shell.ui_store.view.debug_bounds,
                compute_hit_regions: !self.shell.preview_store.preview.playback.presentation_mode,
                spatial_hits: if defer_spatial_hits {
                    SpatialHitMode::Bounds
                } else {
                    SpatialHitMode::Full
                },
                spatial_depth: SpatialDepthMode::Gpu,
                draw_layout_debug: self.shell.ui_store.view.debug_layout,
                draw_spacing: self.shell.ui_store.view.debug_spacing,
            };

            let render_result = if let Some(ref snapshot) = fallback {
                match &snapshot.target {
                    crate::app::document::snapshot::BuildTargetSnapshot::Composition(c) => self
                        .preview_surface
                        .render_composition(device, queue, c, displayed_time, debug),
                    crate::app::document::snapshot::BuildTargetSnapshot::Timeline(t) => {
                        self.preview_surface.render(t, displayed_time, debug)
                    },
                    _ => Ok(()),
                }
            } else if let Some(composition) =
                self.shell.document_store.source.document.composition.as_ref()
            {
                self.preview_surface.render_composition(
                    device,
                    queue,
                    composition,
                    displayed_time,
                    debug,
                )
            } else if let Some(timeline) =
                self.shell.document_store.source.document.active_timeline()
            {
                self.preview_surface.render(timeline, displayed_time, debug)
            } else {
                Ok(())
            };

            if let Err(error) = render_result {
                self.shell.ui_store.selection.hit_regions = Default::default();
                self.shell.set_render_error(error);
                return Ok(());
            }

            // Register or update the texture with egui
            if let Some(sample_view) = self.preview_surface.sample_view() {
                let mut renderer = render_state.renderer.write();
                let texture_id = match self.preview_texture_id {
                    Some(id) => {
                        renderer.update_egui_texture_from_wgpu_texture(
                            device,
                            sample_view,
                            wgpu::FilterMode::Linear,
                            id,
                        );
                        id
                    },
                    None => renderer.register_native_texture(
                        device,
                        sample_view,
                        wgpu::FilterMode::Linear,
                    ),
                };
                self.preview_texture_id = Some(texture_id);
            }

            self.shell.preview_store.preview_dirty = false;

            // Collect runtime diagnostics from the evaluated timeline(s)
            // Skip when using fallback — fallback snapshot is immutable, not re-evaluated.
            let mut runtime_diagnostics = Vec::new();
            if fallback.is_none() {
                if let Some(composition) =
                    self.shell.document_store.source.document.composition.as_ref()
                {
                    for scene in composition.scenes.values() {
                        runtime_diagnostics.extend(scene.timeline.runtime_diagnostics());
                    }
                } else if let Some(timeline) =
                    self.shell.document_store.source.document.active_timeline()
                {
                    runtime_diagnostics.extend(timeline.runtime_diagnostics());
                }
            }
            self.shell.document_store.history.runtime_diagnostics = runtime_diagnostics;

            let hit_regions = self.preview_surface.take_hit_regions();
            self.shell.ui_store.selection.hit_regions = if defer_spatial_hits {
                hit_regions.defer_spatial_hits_at(displayed_time)
            } else {
                hit_regions
            };
            self.shell.clear_any_error();

            // Record render time
            let render_elapsed = render_start.elapsed().as_secs_f64() * 1000.0;
            self.shell.preview_store.performance_metrics.record_render(render_elapsed);
        } else if self.preview_texture_id.is_none()
            && self.preview_surface.dimensions().width > 0
            && self.preview_surface.dimensions().height > 0
        {
            // Register texture if not yet registered
            if let Some(sample_view) = self.preview_surface.sample_view() {
                let mut renderer = render_state.renderer.write();
                let texture_id =
                    renderer.register_native_texture(device, sample_view, wgpu::FilterMode::Linear);
                self.preview_texture_id = Some(texture_id);
            }
            self.shell.clear_any_error();
        }

        Ok(())
    }
}

/// Shared Escape handler, independent of the GPU surface so cancellation is testable.
fn apply_escape_shortcut(
    ui_store: &mut crate::app::stores::UiStore,
    preview: &mut crate::app::PreviewPaneState,
) {
    if preview.playback.presentation_mode {
        ui_store.pending_actions.push_back(Command::TogglePresentationMode.into());
    } else if ui_store.selection.selection.marquee_start.take().is_some() {
        ui_store.selection.selection.marquee_current = None;
        preview.status =
            crate::app::i18n::StatusText::message("gui-status-selection-cancelled", []);
    } else if ui_store.view.preview_fullscreen {
        ui_store
            .pending_actions
            .push_back(ShellAction::View(ViewAction::TogglePreviewFullscreen));
    }
}

#[cfg(test)]
mod escape_tests {
    use super::apply_escape_shortcut;
    use crate::app::test_support::{preview_store, ui_store};

    #[test]
    fn escape_cancels_marquee_without_changing_selected_objects_or_source_commands() {
        let mut ui = ui_store();
        let mut preview = preview_store(2.0, crate::app::DEFAULT_PREVIEW_SIZE);
        ui.selection.selection.marquee_start = Some(egui::pos2(10.0, 20.0));
        ui.selection.selection.marquee_current = Some(egui::pos2(100.0, 120.0));
        ui.selection
            .selected_actors
            .pick(crate::app::preview::actor_selection::ActorTarget::new(None, "box"), true);
        apply_escape_shortcut(&mut ui, &mut preview.preview);
        assert!(ui.selection.selection.marquee_start.is_none());
        assert!(ui.selection.selection.marquee_current.is_none());
        assert!(ui.selection.selected_actors.contains(None, "box"));
        assert!(ui.pending_actions.is_empty());
        assert_eq!(preview.preview.status.canonical(), "Selection cancelled");
        apply_escape_shortcut(&mut ui, &mut preview.preview);
        assert!(ui.pending_actions.is_empty());
    }
}
