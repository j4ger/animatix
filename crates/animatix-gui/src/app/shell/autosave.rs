//! Crash recovery writes unsaved edits atomically to a sibling `<path>.autosave`
//! via [`crate::app::document::write_recovery`]. Returning to the saved text
//! retires the draft owned by the current session.

use std::time::{Duration, Instant};

use crate::app::GuiShell;
use crate::app::design_tokens::spatial::{ROW_L, SPACE_3, SPACE_5};
use crate::app::design_tokens::typography::TextRole;
use crate::app::document::{clear_recovery, recovery_is_newer, recovery_path, write_recovery};
use eparts::Button;
use eparts::widget::dialog;
use eparts::widget::toast::Toast;

impl GuiShell {
    /// Persist the current autosave preferences into `app_state.ron`.
    pub(crate) fn persist_autosave_prefs(&self) {
        crate::app::persistence::save_autosave_prefs(self.ui_store.view.autosave.prefs());
    }

    /// Block saves until recovery is decided: even `Ctrl+S` on a clean
    /// document could delete the only copy of the previous session's edits.
    pub(crate) fn recovery_prompt_pending(&self) -> bool {
        self.ui_store.recovery_prompt.is_open
    }

    /// Toast to show when a save is refused because of a pending prompt.
    pub(crate) fn recovery_prompt_save_blocked(&self) -> Toast {
        Toast::warning(crate::app::i18n::text_for(
            self.ui_store.view.language,
            "gui-recovery-before-save",
        ))
    }

    /// How long until the next autosave write, for `request_repaint_after`.
    /// Returns `None` when autosave is idle for this frame.
    pub(crate) fn autosave_repaint_delay(&self, now: Instant) -> Option<Duration> {
        (self.ui_store.view.autosave.enabled
            && !self.ui_store.view.welcome_open
            && !self.ui_store.recovery_prompt.is_open
            && self.document_store.source.is_dirty())
        .then(|| self.ui_store.view.autosave.remaining(now))
    }

    /// Write live editor text when due. Failed writes wait until the next interval.
    pub(crate) fn autosave_tick(&mut self, now: Instant) {
        if self.ui_store.view.welcome_open {
            return;
        }
        // Protect the undecided sidecar; the first write is due after the decision.
        if self.ui_store.recovery_prompt.is_open {
            return;
        }
        let source_path = self.document_store.source.file_path().to_path_buf();
        self.ui_store.view.autosave.track_source(&source_path);

        if !self.document_store.source.is_dirty() {
            self.clear_owned_recovery_if_clean();
            // Reset so the next edit is snapshotted immediately.
            self.ui_store.view.autosave.last_write = None;
            return;
        }
        if !self.ui_store.view.autosave.enabled || !self.ui_store.view.autosave.is_due(now) {
            return;
        }

        let text = self.document_store.source.editor.text().to_string();
        match write_recovery(&source_path, &text) {
            Ok(draft) => {
                tracing::debug!(
                    "Autosaved {} bytes to recovery file for {}",
                    text.len(),
                    source_path.display()
                );
                self.ui_store.view.autosave.written_recovery = draft;
            },
            Err(err) => {
                tracing::warn!("Autosave failed for {}: {}", source_path.display(), err);
            },
        }
        // Record failures too, to avoid retrying every frame.
        self.ui_store.view.autosave.note_write(now);
    }

    /// Retire our draft when the document is clean, without removing a sidecar
    /// another window replaced.
    pub(crate) fn clear_owned_recovery_if_clean(&mut self) {
        if self.document_store.source.is_dirty()
            || self.ui_store.view.welcome_open
            || self.ui_store.recovery_prompt.is_open
        {
            return;
        }

        let path = self.document_store.source.file_path();
        let autosave = &mut self.ui_store.view.autosave;
        if autosave.last_source_path.as_deref() == Some(path)
            && let Some(written) = autosave.written_recovery.take()
            && written.is_current(&recovery_path(path))
        {
            clear_recovery(path);
        }
    }

    /// Remove the sidecar after an explicit discard, except for the welcome
    /// placeholder path or an undecided recovery prompt.
    pub(crate) fn clear_recovery_for_current_document(&self) {
        if self.ui_store.view.welcome_open || self.ui_store.recovery_prompt.is_open {
            return;
        }
        clear_recovery(self.document_store.source.file_path());
    }

    /// After opening a file, offer recovery for a strictly newer sidecar
    /// before autosave can overwrite it. Leave the document untouched.
    pub(crate) fn detect_recovery_prompt(&mut self) {
        if self.ui_store.view.welcome_open || self.ui_store.recovery_prompt.is_open {
            return;
        }
        let source_path = self.document_store.source.file_path().to_path_buf();
        if !recovery_is_newer(&source_path) {
            return;
        }
        let sidecar = recovery_path(&source_path);
        tracing::info!(
            "Found newer recovery file {} for {}",
            sidecar.display(),
            source_path.display()
        );
        // Remember the document path so a later save clears the same sidecar.
        self.ui_store.view.autosave.track_source(&source_path);
        self.ui_store.recovery_prompt.open(source_path, sidecar);
    }

    /// Startup prompt: Recover the sidecar into the editor, or Discard it.
    pub(crate) fn recovery_prompt_ui(&mut self, ui: &mut egui::Ui) {
        let theme = eparts::theme(ui);
        let spec =
            dialog::DialogSpec::new("crash_recovery", [460.0, 220.0]).with_min_size([400.0, 200.0]);

        dialog::modal_with_state(ui, &spec, self.recovery_prompt_pending(), false, |ui, _dc| {
            ui.label(
                egui::RichText::new(format!(
                    "{}  {}",
                    egui_phosphor::regular::CLOCK_COUNTER_CLOCKWISE,
                    crate::app::i18n::text(ui, "gui-recovery-title"),
                ))
                .size(TextRole::Heading.size())
                .color(theme.palette.text.primary),
            );
            ui.add_space(SPACE_3);
            ui.separator();
            ui.add_space(SPACE_3);

            ui.add(
                egui::Label::new(
                    egui::RichText::new(crate::app::i18n::render(
                        ui,
                        "gui-recovery-prompt",
                        &[(
                            "path",
                            self.ui_store
                                .recovery_prompt
                                .source_path
                                .as_deref()
                                .map(|path| path.display().to_string())
                                .unwrap_or_default(),
                        )],
                    ))
                    .size(TextRole::Body.size())
                    .color(theme.palette.text.secondary),
                )
                .selectable(false),
            );
            ui.add_space(SPACE_5);

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let recover = ui.add_sized(
                        [110.0, ROW_L],
                        Button::primary(crate::app::i18n::text(ui, "gui-recovery-recover"))
                            .with_icon(egui_phosphor::regular::ARROW_CLOCKWISE),
                    );
                    if recover.clicked()
                        && let Err(err) = self.apply_recovery()
                    {
                        tracing::warn!("Recovery failed: {err}");
                        self.ui_store.toasts.push(Toast::error(crate::app::i18n::render(
                            ui,
                            "gui-recovery-failed",
                            &[("detail", err)],
                        )));
                    }

                    let discard = ui.add_sized(
                        [110.0, ROW_L],
                        Button::danger(crate::app::i18n::text(ui, "gui-action-discard"))
                            .with_icon(egui_phosphor::regular::TRASH),
                    );
                    if discard.clicked() {
                        self.discard_recovery();
                    }
                });
            });

            false
        });
    }

    /// Load the recovery sidecar into the editor and mark the document dirty.
    fn apply_recovery(&mut self) -> Result<(), String> {
        let Some(sidecar) = self.ui_store.recovery_prompt.recovery_path.clone() else {
            return Err("no recovery file recorded".to_string());
        };
        let text = std::fs::read_to_string(&sidecar).map_err(|err| err.to_string())?;

        self.document_store.replace_text(text);
        self.preview_store.pending_rebuild_at =
            Some(Instant::now() + Duration::from_millis(self.ui_store.rebuild_debounce_ms));
        self.preview_store
            .preview
            .set_status_info(crate::app::i18n::StatusText::message(
                "gui-recovery-rebuilding",
                [("path", sidecar.display().to_string())],
            ));
        self.ui_store.toasts.push(Toast::success(crate::app::i18n::text_for(
            self.ui_store.view.language,
            "gui-recovery-review-save",
        )));
        // Keep the sidecar: a second crash before Save must still be recoverable.
        self.ui_store.recovery_prompt.close();
        tracing::info!("Recovered unsaved changes from {}", sidecar.display());
        Ok(())
    }

    /// Delete the recovery sidecar and close the prompt.
    fn discard_recovery(&mut self) {
        let sidecar = self.ui_store.recovery_prompt.recovery_path.clone();
        let removed = self
            .ui_store
            .recovery_prompt
            .source_path
            .as_deref()
            .map(clear_recovery)
            .unwrap_or(false);
        if let (Some(sidecar), true) = (sidecar.as_deref(), removed) {
            tracing::info!("Discarded recovery file {}", sidecar.display());
            self.preview_store
                .preview
                .set_status_info(crate::app::i18n::StatusText::message(
                    "gui-status-recovery-discarded",
                    [],
                ));
        }
        self.ui_store.recovery_prompt.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::TestTempDir;

    #[test]
    fn escape_does_not_dismiss_the_recovery_dialog() {
        let dir = TestTempDir::new("recovery-modal");
        let source = dir.path().join("scene.amx");
        std::fs::write(&source, "#0s\nbox: Rect\n").unwrap();
        let mut shell = GuiShell::load(source.clone(), false);
        let sidecar = recovery_path(&source);
        shell.ui_store.recovery_prompt.open(source, sidecar);
        let ctx = egui::Context::default();
        eparts::set_motion_preference(&ctx, eparts::MotionPreference::Reduced);
        let id = egui::Id::unique("crash_recovery");

        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        for (time, events) in [(0.0, vec![]), (0.1, vec![escape]), (0.2, vec![])] {
            let input = egui::RawInput {
                time: Some(time),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| shell.recovery_prompt_ui(ui))
                .drop_without_applying_deltas();
            assert!(shell.recovery_prompt_pending());
            assert!(eparts::widget::overlay::is_topmost(&ctx, id));
        }
    }

    #[test]
    fn clean_exit_preserves_a_recovery_written_after_opening() {
        let dir = TestTempDir::new("external-recovery-after-open");
        let source = dir.path().join("scene.amx");
        std::fs::write(&source, "#0s\nbox: Rect\n").unwrap();
        let mut shell = GuiShell::load(source.clone(), false);
        assert!(!shell.recovery_prompt_pending());

        let other_text = "#0s\nother: Ellipse\n";
        write_recovery(&source, other_text).unwrap();
        shell.clear_owned_recovery_if_clean();

        assert_eq!(std::fs::read_to_string(recovery_path(&source)).unwrap(), other_text);
    }

    #[test]
    fn undo_retires_only_the_unchanged_session_draft_before_exit() {
        let draft = "#0s\nchanged: Ellipse\n";
        let external = "#0s\nother: Line\n";
        for replacement in [None, Some(draft), Some(external)] {
            let dir = TestTempDir::new("owned-recovery-after-undo");
            let source = dir.path().join("scene.amx");
            let saved = "#0s\noriginal: Rect\n";
            std::fs::write(&source, saved).unwrap();
            let mut shell = GuiShell::load(source.clone(), false);
            shell.ui_store.view.autosave.enabled = true;
            shell.document_store.replace_text(draft.into());
            let now = Instant::now();
            shell.autosave_tick(now);
            let sidecar = recovery_path(&source);
            assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), draft);

            if let Some(text) = replacement {
                write_recovery(&source, text).unwrap();
            }
            shell.document_store.replace_text(saved.into());
            assert!(!shell.document_store.source.is_dirty());
            shell.autosave_tick(now);

            if let Some(text) = replacement {
                assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), text);
            } else {
                assert!(!sidecar.exists());
                assert_eq!(std::fs::read_to_string(&source).unwrap(), saved);

                shell.document_store.replace_text(draft.into());
                shell.autosave_tick(now);
                assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), draft);
            }
        }
    }
}
