use crate::app::*;

impl GuiShell {
    pub(crate) fn is_playing(&self) -> bool {
        self.preview_store.is_playing()
    }

    pub(crate) fn has_pending_rebuild(&self) -> bool {
        self.preview_store.has_pending_rebuild()
    }

    pub(crate) fn prepare_frame(&mut self) {
        let now = Instant::now();
        let delta = now.saturating_duration_since(self.preview_store.last_frame_at);
        self.preview_store.last_frame_at = now;

        self.workspace_store.poll_file_tree();

        self.check_hot_reload(now);

        self.autosave_tick(now);

        // Poll plugin manifests/libraries for changes and reload atomically.
        if self.plugin_manager.poll() {
            self.apply_plugin_reload();
        }

        self.export_store.poll_export_status();

        if self.preview_store.preview.playback.is_playing {
            self.preview_store.preview.playback.tick(delta);
            self.preview_store.preview_dirty = true;

            if self.ui_store.editor_sync_enabled
                && let Some(line) = self
                    .document_store
                    .source
                    .document
                    .find_keyframe_line_at(self.preview_store.preview.playback.current_time_s())
                && self.document_store.source.editor.highlighted_line != Some(line)
            {
                self.document_store.source.editor.scroll_to_line(line);
                self.document_store.source.editor.set_highlighted_line(Some(line));
            }
        }

        self.sync_active_scene_from_time();

        if let Some(deadline) = self.preview_store.pending_rebuild_at
            && now >= deadline
        {
            self.preview_store.pending_rebuild_at = None;
            self.preview_store.preview.error = None;
            if let Some(token) = crate::app::handlers::file::handle_rebuild_submit(
                &mut self.rebuild_worker,
                &mut self.document_store,
                &mut self.preview_store,
            ) {
                self.preview_store.in_flight_rebuild = Some(token);
            }
        }

        // Match the exact token so a previous document's rebuild cannot land after Open.
        for response in self.rebuild_worker.poll() {
            if self.preview_store.in_flight_rebuild == Some(response.token) {
                let elapsed_ms = response.elapsed_ms as f64;
                let effects = crate::app::handlers::file::handle_rebuild_response(
                    &mut self.document_store,
                    &mut self.preview_store,
                    &mut self.ui_store,
                    response,
                );
                self.preview_store.performance_metrics.record_rebuild(elapsed_ms);
                self.apply_effects(effects);
                self.preview_store.in_flight_rebuild = None;
            }
        }

        for response in self.load_worker.poll() {
            let Some((_, position)) =
                self.pending_open.take_if(|(token, _)| *token == response.token)
            else {
                continue;
            };
            let opened_path = response.path.clone();
            let effects = crate::app::handlers::file::handle_open_file_response(
                &mut self.document_store,
                &mut self.workspace_store,
                &mut self.preview_store,
                &mut self.ui_store,
                &mut self.plugin_manager,
                response,
            );
            self.apply_effects(effects);
            if let Some((line, column)) = position
                && self.document_store.source.file_path() == opened_path
            {
                self.handle_command(Command::ScrollToLine(line, column));
            }
            // Offer recovery before autosave can overwrite the sidecar.
            self.detect_recovery_prompt();
        }
    }

    /// Pair raw IME/text events with editor focus when diagnosing native input.
    pub(crate) fn log_input_debug(&self, ctx: &egui::Context) {
        if !tracing::enabled!(tracing::Level::DEBUG) {
            return;
        }
        let events: Vec<egui::Event> = ctx.input(|i| {
            i.events
                .iter()
                .filter(|event| matches!(event, egui::Event::Ime(_) | egui::Event::Text(_)))
                .cloned()
                .collect()
        });
        if !events.is_empty() {
            tracing::debug!(
                events = ?events,
                text_edit_focused = ctx.text_edit_focused(),
                "IME/text input"
            );
        }
    }

    pub(crate) fn ui(&mut self, ui: &mut egui::Ui, preview_texture_id: Option<egui::TextureId>) {
        let theme = eparts::theme(ui);
        // Track the window size so layout presets and reset can size themselves.
        let screen = ui.ctx().content_rect();
        self.ui_store.view.layout_size = (screen.width(), screen.height());
        let mut commands: ActionQueue = ActionQueue::default();
        commands.append(&mut self.ui_store.pending_actions);
        self.external_commands.drain_into(&mut commands);

        // Settings is a temporary route, not a dock layout or a modal over
        // the workbench. Keep the document, cursor and transport stores intact.
        if self.ui_store.view.settings_open && !self.ui_store.view.command_palette_open {
            self.handle_actions(commands);
            self.settings_page_ui(ui);
            if self.ui_store.unsaved_changes.is_open {
                self.unsaved_changes_dialog_ui(ui);
            }
            if self.ui_store.recovery_prompt.is_open {
                self.recovery_prompt_ui(ui);
            }
            self.ui_store.toasts.show(ui, Instant::now());
            return;
        }

        // Global shortcuts live in `runtime.rs`; handle only local dismissal here.

        if !self.ui_store.view.welcome_open && !self.ui_store.view.preview_fullscreen {
            egui::Panel::top("toolbar")
                .frame(egui::Frame::NONE)
                .resizable(false)
                .show(ui, |ui| self.toolbar_ui(ui, &mut commands));
        }

        let diagnostics = self.document_store.combined_diagnostics();

        if self.ui_store.view.diagnostics_panel_visible && !self.ui_store.view.preview_fullscreen {
            self.diagnostics_panel_ui(ui, &diagnostics);
        }

        // The diagnostics button in the footer anchors its peek overlay.
        let diagnostics_chip_rect = if self.ui_store.view.preview_fullscreen {
            None
        } else {
            self.status_bar_ui(ui, &diagnostics, &theme)
        };

        if self.ui_store.view.diagnostics_peek_open {
            match diagnostics_chip_rect {
                Some(chip_rect) => self.diagnostics_peek_ui(ui, chip_rect, &diagnostics),
                // The welcome screen has no chip to anchor the overlay.
                None => self.ui_store.view.diagnostics_peek_open = false,
            }
        }

        if self.pending_open.is_none() && !self.ui_store.view.welcome_open {
            self.narration_takes.update_voiceover_history(&self.document_store.source);
        }

        // Keep the dock’s panel background continuous across resized tiles.
        let workspace_rect = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme.palette.surface.panel))
            .show(ui, |ui| {
                if self.ui_store.view.welcome_open {
                    let mut welcome_cmds = ActionQueue::default();
                    self.welcome_screen_ui(ui, &mut welcome_cmds);
                    for cmd in welcome_cmds {
                        let effects = self.handle_action(cmd);
                        self.apply_effects(effects);
                    }
                } else {
                    self.workspace_ui(ui, preview_texture_id, &mut commands);
                }
            })
            .response
            .rect;

        // Update cursor time from editor position (bi-directional sync)
        self.ui_store.cursor_time_s = self
            .document_store
            .source
            .editor
            .cursor_line
            .and_then(|line| self.document_store.source.document.source_timing.at_line(line));

        self.handle_actions(commands);

        // Compact drawers stay inside the workspace. Modals own Escape and hide them.
        if !self.ui_store.view.welcome_open
            && !self.modal_open()
            && !self.ui_store.view.preview_fullscreen
        {
            let mut drawer_cmds = ActionQueue::default();
            self.compact_sidebar_drawer_ui(ui, workspace_rect, &mut drawer_cmds);
            self.inspector_drawer_ui(ui, workspace_rect, &mut drawer_cmds);
            self.handle_actions(drawer_cmds);
        }

        self.narration_takes_ui(ui.ctx());

        if self.ui_store.view.workspace_switcher_open {
            self.workspace_switcher_ui(ui);
        }

        self.export_dialog_ui(ui);

        if self.ui_store.view.shortcuts_open {
            self.shortcut_cheat_sheet_ui(ui);
        }

        if self.ui_store.view.plugin_status_open {
            self.plugin_status_ui(ui);
        }

        if self.ui_store.view.command_palette_open {
            self.command_palette_ui(ui);
        }

        if self.ui_store.view.find_replace_open {
            self.find_replace_ui(ui);
        }

        if self.ui_store.unsaved_changes.is_open {
            self.unsaved_changes_dialog_ui(ui);
        }

        if self.ui_store.recovery_prompt.is_open {
            self.recovery_prompt_ui(ui);
        }

        let now = Instant::now();
        self.ui_store.toasts.show(ui, now);
    }

    /// Collapsible diagnostics panel (or a success banner when clean).
    fn diagnostics_panel_ui(&mut self, ui: &mut egui::Ui, diagnostics: &[Diagnostic]) {
        egui::Panel::bottom("diagnostics_panel")
            .resizable(true)
            .default_size(180.0)
            .min_size(80.0)
            .max_size(400.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if diagnostics.is_empty() {
                    ui.add_space(SPACE_4);
                    self.diagnostics_clear_row(ui);
                } else {
                    let has_error = diagnostics.iter().any(|d| d.is_error());
                    if let Some(message) = diagnostics_banner_message(
                        diagnostics,
                        crate::app::i18n::current_language(ui.ctx()),
                    ) {
                        ui.add_space(SPACE_2);
                        ui.add(Alert::new(
                            message,
                            if has_error {
                                AlertLevel::Error
                            } else {
                                AlertLevel::Warning
                            },
                        ));
                        ui.add_space(SPACE_2);
                    }
                    if let Some(target) = components::diagnostics::diagnostics_list(
                        ui,
                        diagnostics,
                        &mut self.ui_store.view.diagnostics_panel_visible,
                    ) {
                        self.ui_store
                            .pending_actions
                            .push_back(components::diagnostics::navigation_command(target).into());
                    }
                }
            });
    }

    fn diagnostics_clear_row(&mut self, ui: &mut egui::Ui) -> egui::Response {
        ui.horizontal(|ui| {
            ui.add(Alert::new(
                crate::app::i18n::text(ui, "gui-diagnostic-all-clear"),
                AlertLevel::Success,
            ));
            let close = ui.add(
                Button::icon(egui_phosphor::regular::X)
                    .with_size(eparts::Size::Sm)
                    .with_tooltip(crate::app::i18n::text(ui, "gui-diagnostics-close")),
            );
            if close.clicked() {
                self.ui_store.view.diagnostics_panel_visible = false;
            }
            close
        })
        .inner
    }

    /// Return the diagnostics button rect to anchor the peek overlay.
    fn status_bar_ui(
        &mut self,
        ui: &mut egui::Ui,
        diagnostics: &[Diagnostic],
        theme: &eparts::Theme,
    ) -> Option<egui::Rect> {
        let sp = crate::app::design_tokens::spatial::spatial(ui);
        egui::Panel::bottom("status_bar")
            .frame(
                egui::Frame::new()
                    .fill(theme.palette.surface.panel)
                    .inner_margin(egui::Margin::symmetric(sp.base.space_5 as i8, 0)),
            )
            .exact_size(sp.base.row_l + sp.base.space_1)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if !self.ui_store.view.welcome_open {
                        self.workbench_status_ui(ui);
                    }
                    let errors =
                        diagnostics.iter().filter(|diagnostic| diagnostic.is_error()).count();
                    let warnings = diagnostics.len() - errors;
                    let status = self
                        .preview_store
                        .preview
                        .status
                        .display(crate::app::i18n::current_language(ui.ctx()));
                    let compact = ui.available_width() < 310.0;
                    if !status.is_empty() && !compact {
                        ui.separator();
                        let is_error =
                            self.preview_store.preview.status_severity == StatusSeverity::Error;
                        let color = if is_error {
                            theme.palette.text.primary
                        } else {
                            theme.palette.text.secondary
                        };
                        let label = egui::Label::new(
                            egui::RichText::new(status.as_ref())
                                .font(TextRole::BodyS.font_id())
                                .color(color),
                        )
                        .truncate();
                        let width = (ui.available_width() - 170.0).max(0.0);
                        if width > 0.0 {
                            // Reserve a row so a notice cannot move the workspace above it.
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, sp.base.row_s),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(label).on_hover_text(
                                        self.preview_store
                                            .preview
                                            .error
                                            .as_deref()
                                            .unwrap_or(status.as_ref()),
                                    )
                                },
                            );
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.status_diagnostics_ui(ui, errors, warnings, theme, compact)
                    })
                    .inner
                })
                .inner
            })
            .inner
    }

    fn status_diagnostics_ui(
        &mut self,
        ui: &mut egui::Ui,
        errors: usize,
        warnings: usize,
        theme: &eparts::Theme,
        compact: bool,
    ) -> Option<egui::Rect> {
        use egui_phosphor::regular as icons;

        let (icon, color) = if errors > 0 {
            (icons::X_CIRCLE, theme.palette.status.error)
        } else if warnings > 0 {
            (icons::WARNING, theme.palette.status.warning)
        } else {
            (icons::CHECK_CIRCLE, theme.palette.status.success)
        };
        use crate::app::i18n::{current_language, with_arg};
        let language = current_language(ui.ctx());
        let label = components::diagnostics::diagnostic_counts(ui, errors, warnings);
        let button = if compact || errors + warnings == 0 {
            Button::icon(icon)
        } else {
            Button::ghost(&label).with_icon(icon)
        };
        let chip = ui.add(
            button
                .icon_color(color)
                .hover_icon_color(color)
                .with_tooltip(with_arg(language, "gui-diagnostics-peek-help", "label", label))
                .active(
                    self.ui_store.view.diagnostics_panel_visible
                        || self.ui_store.view.diagnostics_peek_open,
                ),
        );
        if chip.double_clicked() {
            self.ui_store.view.diagnostics_peek_open = false;
            self.ui_store.view.diagnostics_panel_visible =
                !self.ui_store.view.diagnostics_panel_visible;
        } else if chip.clicked() {
            self.ui_store.view.diagnostics_peek_open = !self.ui_store.view.diagnostics_peek_open;
        }
        Some(chip.rect)
    }

    pub(crate) fn workspace_ui(
        &mut self,
        ui: &mut egui::Ui,
        preview_texture_id: Option<egui::TextureId>,
        commands: &mut ActionQueue,
    ) {
        // Reconcile the dock only at the breakpoint. Compact uses a detail drawer;
        // leaving compact restores the previous pane visibility.
        let avail = ui.available_size();
        let fullscreen = self.ui_store.view.preview_fullscreen;
        let compact = crate::app::persistence::compact_for_width(avail.x);
        let was_compact = self.ui_store.view.compact;
        if !fullscreen && compact != was_compact {
            let transition = crate::app::persistence::reconcile_compact(
                &mut self.ui_store.view.tree,
                was_compact,
                compact,
                &mut self.ui_store.view.compact_restore,
            );
            if transition != crate::app::persistence::CompactTransition::Unchanged {
                tracing::debug!(
                    compact,
                    width = avail.x,
                    ?transition,
                    "workspace compact-mode changed"
                );
            }
            self.ui_store.set_compact(compact);
            if compact
                && self.ui_store.view.compact_restore.is_some_and(|state| state.detail_visible)
            {
                self.ui_store.view.compact_drawer = Some(panels::CompactDrawer::Detail);
            } else if !compact && crate::app::persistence::detail_visible(&self.ui_store.view.tree)
            {
                self.ui_store.view.compact_drawer = None;
            }
        }

        let preset = self.ui_store.view.layout_preset;
        if !fullscreen && compact {
            // The fixed icon rail ignores the ordinary sidebar floor.
            crate::app::persistence::enforce_compact_layout(
                &mut self.ui_store.view.tree,
                preset,
                avail.x,
                avail.y,
            );
        } else if !fullscreen {
            // Enforce pixel floors before layout, even below the preset's reference size.
            crate::app::persistence::enforce_layout_bounds(
                &mut self.ui_store.view.tree,
                preset,
                avail.x,
                avail.y,
            );
        }

        // Overlay find matches on cached syntax highlights without invalidating them.
        self.document_store.source.editor.set_find_state(
            &self.ui_store.find_query,
            self.ui_store.find_case_sensitive,
            self.ui_store.find_whole_word,
            self.ui_store.find_regex,
            self.ui_store.find_last_match,
        );

        let previous_height = self.preview_store.preview.timeline_content_height;
        let tree = &mut self.ui_store.view.tree;
        let mut behavior = panels::behavior::WorkspaceBehavior {
            language: crate::app::i18n::current_language(ui.ctx()),
            voiceover_history: &self.narration_takes.voiceover_history,
            document_store: &mut self.document_store,
            workspace_store: &mut self.workspace_store,
            preview_store: &mut self.preview_store,
            commands,
            preview_texture_id,
            shortcut_registry: &self.shortcut_registry,
            collapsed_actors: &mut self.ui_store.view.collapsed_actors,
            expanded_properties: &mut self.ui_store.view.expanded_properties,
            selected_actors: &mut self.ui_store.selection.selected_actors,
            outline_reveal: &mut self.ui_store.selection.outline_reveal,
            selected_keyframes: &mut self.ui_store.selection.selected_keyframes,
            hit_regions: &self.ui_store.selection.hit_regions,
            selection: &mut self.ui_store.selection.selection,
            sidebar_tab: &mut self.ui_store.sidebar_tab,
            compact,
            compact_drawer: &mut self.ui_store.view.compact_drawer,
            preview_fullscreen: fullscreen,
            debug_layout: self.ui_store.view.debug_layout,
            debug_spacing: self.ui_store.view.debug_spacing,
        };
        if fullscreen {
            use egui_tiles::Behavior as _;
            let _ =
                behavior.pane_ui(ui, egui_tiles::TileId::from_u64(0), &mut WorkspaceTab::Preview);
        } else {
            tree.ui(&mut behavior, ui);
            if let Some(desired) = self.preview_store.preview.timeline_content_height
                && previous_height != Some(desired)
            {
                crate::app::persistence::fit_timeline_content(
                    tree,
                    avail.y,
                    previous_height,
                    desired,
                );
                ui.ctx().request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_diagnostics_keeps_panel_dismissible() {
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        let mut shell = GuiShell::load("missing-diagnostics-test.amx".into(), false);
        shell.ui_store.view.diagnostics_panel_visible = true;
        let mut button = egui::Rect::NOTHING;
        let mut frame = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600.0, 500.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| button = shell.diagnostics_clear_row(ui).rect,
            );
            output.textures_delta.clear();
            button.center()
        };
        let pos = frame(Vec::new());
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(pos), click(true)]);
        frame(vec![click(false)]);
        assert!(!shell.ui_store.view.diagnostics_panel_visible);
    }

    #[test]
    fn status_message_does_not_resize_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scene.amx");
        std::fs::write(&path, "#0s\n#1s\n").unwrap();
        let mut shell = GuiShell::load(path, false);
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        let theme = eparts::Theme::default();
        ctx.style_mut_of(egui::Theme::Dark, |style| {
            style.visuals = theme.to_visuals(true);
            style.spacing.item_spacing = egui::vec2(4.0, 4.0);
        });
        eparts::set_theme(&ctx, theme);
        let status = crate::app::i18n::StatusText::message("gui-status-selection-cancelled", []);
        let mut workspace_bottoms = Vec::new();
        for notice in [Default::default(), status] {
            shell.preview_store.preview.status = notice;
            for _ in 0..2 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1440.0, 960.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        shell.status_bar_ui(ui, &[], &theme);
                        workspace_bottoms.push(ui.available_rect_before_wrap().bottom());
                    },
                );
                output.textures_delta.clear();
            }
        }
        assert_eq!(workspace_bottoms[1], workspace_bottoms[3], "{workspace_bottoms:?}");
    }
}
