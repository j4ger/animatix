//! Modal dialogs and overlay screens for the application shell.
//!
//! Includes the welcome/onboarding screen, transient diagnostics peek overlay,
//! workspace switcher dialog, and unsaved changes confirmation dialog.

use std::path::PathBuf;

use animatix_syntax::diagnostics::Diagnostic;
use egui::Stroke;

use super::GuiShell;
use crate::app::commands::{ActionQueue, Command, ShellAction, ViewAction};
use crate::app::components::dialog_title_row;
use crate::app::design_tokens::spatial::welcome::TOP_OFFSET_FRAC as WELCOME_TOP_OFFSET_FRAC;
use crate::app::design_tokens::spatial::{
    RADIUS_L, ROW_L, SPACE_2, SPACE_3, SPACE_5, STROKE_WIDTH, spatial,
};
use crate::app::design_tokens::typography::TextRole;
use crate::app::handlers::file;
use eparts::Button;
use eparts::widget::dialog;
use eparts::widget::toast::Toast;

impl GuiShell {
    /// Welcome / onboarding screen shown when no document is loaded.
    pub(crate) fn welcome_screen_ui(&mut self, ui: &mut egui::Ui, commands: &mut ActionQueue) {
        let theme = eparts::theme(ui);
        let sp = spatial(ui);
        let avail = ui.available_rect_before_wrap();
        ui.painter().rect_filled(avail, 0.0, theme.palette.surface.base);

        ui.vertical_centered(|ui| {
            ui.add_space(avail.height() * WELCOME_TOP_OFFSET_FRAC);

            egui::Frame::new()
                .fill(theme.palette.surface.surface)
                .stroke(Stroke::new(STROKE_WIDTH, theme.palette.border.default))
                .corner_radius(RADIUS_L)
                .inner_margin(egui::Margin::symmetric(40, 36))
                .show(ui, |ui| {
                    ui.set_max_width(280.0);

                    ui.vertical_centered(|ui| {
                        // Icon with circular background
                        let icon_size = 56.0;
                        let (icon_rect, _) = ui.allocate_exact_size(
                            egui::vec2(icon_size, icon_size),
                            egui::Sense::hover(),
                        );
                        ui.painter().circle_filled(
                            icon_rect.center(),
                            icon_size * 0.5,
                            theme.palette.surface.widget,
                        );
                        ui.painter().text(
                            icon_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            egui_phosphor::regular::FILM_STRIP,
                            TextRole::Display.font_id(),
                            theme.palette.accent.primary,
                        );
                        ui.add_space(sp.base.space_5 * 1.5);

                        // Title
                        ui.label(
                            egui::RichText::new(crate::app::i18n::text(ui, "gui-welcome-title"))
                                .font(TextRole::Heading.font_id())
                                .color(theme.palette.text.primary)
                                .strong(),
                        );
                        ui.add_space(sp.base.space_2);

                        // Subtitle
                        ui.label(
                            egui::RichText::new(crate::app::i18n::text(ui, "gui-welcome-tagline"))
                                .size(TextRole::Body.size())
                                .color(theme.palette.text.secondary),
                        );
                        ui.add_space(sp.base.space_5 * 2.5);

                        let btn_w = ui.available_width();

                        let starter_label = crate::app::i18n::text(ui, "gui-welcome-new-project");
                        if ui
                            .add_sized(
                                egui::vec2(btn_w, sp.welcome.btn_height),
                                Button::primary(starter_label)
                                    .with_icon(egui_phosphor::regular::PLUS),
                            )
                            .clicked()
                        {
                            commands.push_back(ShellAction::View(ViewAction::NewProject(
                                animatix_render::delivery::ProjectTemplate::Minimal,
                            )));
                        }

                        ui.add_space(sp.base.space_3);

                        if ui
                            .add_sized(
                                egui::vec2(btn_w, sp.welcome.btn_height),
                                Button::ghost(crate::app::i18n::text(ui, "gui-welcome-new-scene"))
                                    .with_icon(egui_phosphor::regular::FILE_PLUS),
                            )
                            .clicked()
                        {
                            commands.push_back(ShellAction::View(ViewAction::NewFile));
                        }

                        ui.add_space(sp.base.space_3);

                        // Secondary: open existing file
                        let open_resp = ui.add_sized(
                            egui::vec2(btn_w, sp.welcome.btn_height),
                            Button::ghost(crate::app::i18n::text(ui, "gui-welcome-open-file"))
                                .with_icon(egui_phosphor::regular::FOLDER_OPEN),
                        );
                        if open_resp.clicked()
                            && let Some(path) = {
                                let _modal = self.mcp_bridge_modal_guard();
                                rfd::FileDialog::new().add_filter("Animatix", &["amx"]).pick_file()
                            }
                        {
                            commands.push_back(Command::OpenFile(path).into());
                        }

                        ui.add_space(sp.base.space_3);

                        // Tertiary: open workspace
                        let ws_resp = ui.add_sized(
                            egui::vec2(btn_w, sp.welcome.btn_height),
                            Button::ghost(crate::app::i18n::text(ui, "gui-welcome-workspace"))
                                .with_icon(egui_phosphor::regular::FOLDER_NOTCH),
                        );
                        if ws_resp.clicked()
                            && let Some(path) = {
                                let _modal = self.mcp_bridge_modal_guard();
                                rfd::FileDialog::new().pick_folder()
                            }
                        {
                            commands.push_back(Command::SwitchWorkspace(path).into());
                        }

                        let recent: Vec<_> =
                            self.ui_store.recent_files.iter().take(4).cloned().collect();
                        if !recent.is_empty() {
                            ui.add_space(sp.base.space_4);
                            ui.separator();
                            ui.add_space(sp.base.space_3);
                            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                ui.label(
                                    egui::RichText::new(crate::app::i18n::text(
                                        ui,
                                        "gui-welcome-recent",
                                    ))
                                    .size(TextRole::Micro.size())
                                    .color(theme.palette.text.muted),
                                );
                                ui.add_space(sp.base.space_1);
                                for path in recent {
                                    let name = path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .map(str::to_owned)
                                        .unwrap_or_else(|| path.display().to_string());
                                    if ui
                                        .add_sized(
                                            egui::vec2(btn_w, sp.base.row_m),
                                            Button::ghost(name)
                                                .with_icon(
                                                    egui_phosphor::regular::CLOCK_COUNTER_CLOCKWISE,
                                                )
                                                .with_tooltip(path.display().to_string()),
                                        )
                                        .clicked()
                                    {
                                        commands.push_back(Command::OpenFile(path).into());
                                    }
                                }
                            });
                        }
                    });
                });
        });
    }

    /// Transient diagnostics overlay raised from the status-bar chip.
    ///
    /// Anchored above the chip so the counts stay readable without docking the
    /// bottom panel. Transient by design: Escape, a click outside, or picking a
    /// diagnostic (which also scrolls the editor to it) closes it.
    pub(crate) fn diagnostics_peek_ui(
        &mut self,
        ui: &mut egui::Ui,
        chip_rect: egui::Rect,
        diagnostics: &[Diagnostic],
    ) {
        let theme = eparts::theme(ui);
        let screen = ui.ctx().viewport_rect();
        let width = 440.0f32.min(screen.width() - 16.0).max(32.0);
        // Anchor the bottom edge of the overlay above the status bar chip.
        let x = (chip_rect.right() - width).max(screen.left() + 8.0);
        let y = (chip_rect.top() - 8.0).max(screen.top() + 8.0);
        let errors = diagnostics.iter().filter(|d| d.is_error()).count();
        let warnings = diagnostics.len() - errors;
        let mut close = false;
        let mut scroll_to = None;

        let overlay = egui::Area::new(egui::Id::unique("diagnostics_peek"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(egui::pos2(x, y))
            .constrain(true)
            .show(ui.ctx(), |ui| {
                ui.set_width(width);
                egui::Frame::new()
                    .fill(theme.palette.surface.panel)
                    .stroke(Stroke::new(STROKE_WIDTH, theme.palette.border.default))
                    .corner_radius(RADIUS_L)
                    .inner_margin(egui::Margin::same(8))
                    .shadow(theme.elevation_overlay())
                    .show(ui, |ui| {
                        ui.set_width(width - 16.0);
                        ui.horizontal(|ui| {
                            let (icon, color) = if errors > 0 {
                                (egui_phosphor::regular::X_CIRCLE, theme.palette.status.error)
                            } else if warnings > 0 {
                                (egui_phosphor::regular::WARNING, theme.palette.status.warning)
                            } else {
                                (egui_phosphor::regular::CHECK_CIRCLE, theme.palette.status.success)
                            };
                            ui.label(
                                egui::RichText::new(icon).size(TextRole::Body.size()).color(color),
                            );
                            ui.label(
                                egui::RichText::new(
                                    crate::app::components::diagnostics::diagnostic_counts(
                                        ui, errors, warnings,
                                    ),
                                )
                                .size(TextRole::BodyS.size())
                                .color(theme.palette.text.primary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let pin = ui.add(
                                        Button::ghost("")
                                            .with_icon(egui_phosphor::regular::ARROW_SQUARE_DOWN)
                                            .with_tooltip(crate::app::i18n::text(
                                                ui,
                                                "gui-diagnostics-pin",
                                            )),
                                    );
                                    if pin.clicked() {
                                        self.ui_store.view.diagnostics_panel_visible = true;
                                        close = true;
                                    }
                                    let dismiss = ui.add(
                                        Button::ghost("")
                                            .with_icon(egui_phosphor::regular::X)
                                            .with_tooltip(crate::app::i18n::text(
                                                ui,
                                                "gui-diagnostics-close",
                                            )),
                                    );
                                    if dismiss.clicked() {
                                        close = true;
                                    }
                                },
                            );
                        });
                        ui.separator();
                        egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                            if diagnostics.is_empty() {
                                ui.add_space(SPACE_2);
                                ui.label(
                                    egui::RichText::new(crate::app::i18n::text(
                                        ui,
                                        "gui-diagnostic-all-clear",
                                    ))
                                    .size(TextRole::BodyS.size())
                                    .color(theme.palette.status.success),
                                );
                            } else if let Some(target) =
                                crate::app::components::diagnostics::diagnostics_rows(
                                    ui,
                                    diagnostics,
                                )
                            {
                                scroll_to = Some(
                                    crate::app::components::diagnostics::navigation_command(target),
                                );
                                close = true;
                            }
                        });
                    });
            })
            .response;

        if let Some(command) = scroll_to {
            self.ui_store.pending_actions.push_back(command.into());
        }

        let escape = ui.ctx().input(|i| i.key_pressed(egui::Key::Escape));
        let clicked_outside = ui.ctx().input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !overlay.rect.contains(p) && !chip_rect.contains(p))
        });
        if close || escape || clicked_outside {
            self.ui_store.view.diagnostics_peek_open = false;
        }
    }

    /// Workspace switcher dialog — small centered window for typing a directory path.
    pub(crate) fn workspace_switcher_ui(&mut self, ui: &mut egui::Ui) {
        let theme = eparts::theme(ui);
        let spec = dialog::DialogSpec::new("workspace_switcher", [400.0, 140.0])
            .with_min_size([360.0, 120.0]);

        let mut commands = ActionQueue::default();
        let open = dialog::modal(ui, &spec, |ui, _dc| -> bool {
            let title = crate::app::i18n::text(ui, "gui-workspace-switch-title");
            let title_close = dialog_title_row(ui, &title);
            let mut body_close = false;

            ui.add_space(SPACE_3);
            ui.separator();
            ui.add_space(SPACE_3);

            ui.label(
                egui::RichText::new(crate::app::i18n::text(ui, "gui-workspace-directory-path"))
                    .size(TextRole::BodyS.size())
                    .color(theme.palette.text.secondary),
            );
            ui.add_space(SPACE_2);
            eparts::TextField::new(&mut self.ui_store.workspace_switcher_path)
                .placeholder("/path/to/workspace")
                .show(ui);
            ui.add_space(SPACE_3);

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let confirm = ui.add_sized(
                        [80.0, 28.0],
                        Button::primary(crate::app::i18n::text(ui, "gui-action-switch")),
                    );
                    if confirm.clicked() {
                        let path = PathBuf::from(&self.ui_store.workspace_switcher_path);
                        commands.push_back(Command::SwitchWorkspace(path).into());
                        body_close = true;
                    }

                    let cancel = ui.add_sized(
                        [80.0, 28.0],
                        Button::ghost(crate::app::i18n::text(ui, "gui-action-cancel")),
                    );
                    if cancel.clicked() {
                        body_close = true;
                    }
                });
            });

            title_close || body_close
        });

        if !open {
            self.ui_store.view.workspace_switcher_open = false;
        }

        for cmd in commands {
            let effects = self.handle_action(cmd);
            self.apply_effects(effects);
        }
    }

    /// Confirmation dialog for unsaved changes (Save / Discard / Cancel).
    pub(crate) fn unsaved_changes_dialog_ui(&mut self, ui: &mut egui::Ui) {
        let theme = eparts::theme(ui);
        let spec = dialog::DialogSpec::new("unsaved_changes", [400.0, 200.0])
            .with_min_size([360.0, 180.0]);

        let open = dialog::modal(ui, &spec, |ui, _dc| -> bool {
            let title_close = dialog_title_row(
                ui,
                &format!(
                    "{}  {}",
                    egui_phosphor::regular::FLOPPY_DISK,
                    crate::app::i18n::text(ui, "gui-unsaved-title")
                ),
            );
            let mut body_close = false;

            ui.add_space(SPACE_3);
            ui.separator();
            ui.add_space(SPACE_3);

            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        self.ui_store.unsaved_changes.message.display(self.ui_store.view.language),
                    )
                    .size(TextRole::Body.size())
                    .color(theme.palette.text.secondary),
                )
                .selectable(false),
            );
            ui.add_space(SPACE_5);

            let mut save_failed = false;
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let save = ui.add_sized(
                        [90.0, ROW_L],
                        Button::primary(crate::app::i18n::text(ui, "gui-command-save"))
                            .with_icon(egui_phosphor::regular::FLOPPY_DISK),
                    );
                    if save.clicked() {
                        if self.recovery_prompt_pending() {
                            // Saving here would clear a sidecar the user has not
                            // decided on yet; make them resolve that first.
                            self.ui_store.toasts.push(self.recovery_prompt_save_blocked());
                            save_failed = true;
                        } else if let Err(err) = {
                            self.narration_takes.checkpoint(&self.document_store.source, false);
                            let res = file::save_document(&mut self.document_store);
                            if res.is_ok() {
                                self.workspace_store.note_saved_document();
                            }
                            res
                        } {
                            // Keep the dialog open if saving fails so unsaved edits are not lost.
                            let message = crate::app::i18n::StatusText::message(
                                "gui-status-save-failed",
                                [("detail", err)],
                            );
                            self.ui_store.toasts.push(Toast::error(
                                message.display(self.ui_store.view.language).into_owned(),
                            ));
                            save_failed = true;
                        } else {
                            self.narration_takes.checkpoint(&self.document_store.source, true);
                            let was_close = self.ui_store.unsaved_changes.pending_close;
                            let pending = self.ui_store.unsaved_changes.pending_action.take();
                            self.ui_store.unsaved_changes.close();
                            if let Some(action) = pending {
                                let effects = self.handle_action(action);
                                self.apply_effects(effects);
                            }
                            if was_close {
                                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            body_close = !self.ui_store.unsaved_changes.is_open;
                        }
                    }

                    let discard = ui.add_sized(
                        [90.0, ROW_L],
                        Button::danger(crate::app::i18n::text(ui, "gui-action-discard"))
                            .with_icon(egui_phosphor::regular::TRASH),
                    );
                    if discard.clicked() {
                        let was_close = self.ui_store.unsaved_changes.pending_close;
                        let pending = self.ui_store.unsaved_changes.pending_action.take();
                        let is_workspace_switch = matches!(
                            pending,
                            Some(ShellAction::Command(Command::SwitchWorkspace(_)))
                        );
                        if is_workspace_switch {
                            // Switching workspaces keeps the current document open; revert
                            // to the last saved buffer instead of silently clearing is_dirty.
                            if let Ok(disk_text) =
                                std::fs::read_to_string(self.document_store.source.file_path())
                            {
                                self.document_store.replace_text(disk_text);
                                self.document_store.source.mark_saved();
                            } else {
                                self.document_store.source.document.is_dirty = false;
                            }
                        } else {
                            self.document_store.source.document.is_dirty = false;
                        }
                        // The user explicitly threw the edits away, so the
                        // recovery sidecar must not resurrect them. Skipped when
                        // a recovery prompt is still pending, since that sidecar
                        // is a separate, undecided copy.
                        self.clear_recovery_for_current_document();
                        self.ui_store.unsaved_changes.close();
                        if let Some(action) = pending {
                            let effects = self.handle_action(action);
                            self.apply_effects(effects);
                        }
                        if was_close {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        body_close = !self.ui_store.unsaved_changes.is_open;
                    }

                    let cancel = ui.add_sized(
                        [90.0, ROW_L],
                        Button::ghost(crate::app::i18n::text(ui, "gui-action-cancel")),
                    );
                    if cancel.clicked() {
                        self.ui_store.unsaved_changes.close();
                        body_close = true;
                    }
                });
            });

            if save_failed {
                return false;
            }

            title_close || body_close
        });

        if !open {
            self.ui_store.unsaved_changes.close();
        }
    }
}
