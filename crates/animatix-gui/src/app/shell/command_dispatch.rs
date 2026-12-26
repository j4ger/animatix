use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::*;
use crate::app::PendingOpen;
use crate::app::document::load_worker::LoadResponse;
use crate::app::i18n::{self, StatusText};

impl GuiShell {
    pub(crate) fn handle_command(&mut self, command: Command) -> Vec<Effect> {
        match command {
            Command::OpenFile(path) => self.command_open_file(path, None),
            Command::OpenFileAt(path, line, column) => {
                if path == self.document_store.source.file_path() {
                    self.command_scroll_to_line(line, column)
                } else {
                    self.command_open_file(path, Some((line, column)))
                }
            },
            Command::Save => self.command_save(),
            Command::Reload => self.command_reload(),
            Command::Rebuild => {
                self.submit_rebuild();
                vec![]
            },
            Command::ToggleExpandDir(path) => self.command_toggle_expand_dir(path),
            Command::SwitchWorkspace(path) => self.command_switch_workspace(path),
            Command::TogglePlayback => self.command_toggle_playback(),
            Command::SetPlaying(playing) => {
                playback::handle_set_playing(&mut self.preview_store, playing)
            },
            Command::ScrubTo(time) => self.command_scrub_to(time),
            Command::PrevKeyframe | Command::NextKeyframe => playback::handle_keyframe_step(
                &mut self.document_store,
                &mut self.preview_store,
                &mut self.ui_store,
                matches!(command, Command::NextKeyframe),
            ),
            Command::FrameStepForward | Command::FrameStepBackward => playback::handle_frame_step(
                &mut self.document_store,
                &mut self.preview_store,
                &mut self.ui_store,
                matches!(command, Command::FrameStepForward),
            ),
            Command::StepNext | Command::StepPrevious => playback::handle_presentation_step(
                &mut self.document_store,
                &mut self.preview_store,
                &mut self.ui_store,
                matches!(command, Command::StepNext),
            ),
            Command::TogglePresentationMode => self.command_toggle_presentation_mode(),
            Command::ToggleEditorSync => self.command_toggle_editor_sync(),
            Command::EditorChanged => self.command_editor_changed(),
            Command::ApplySourcePatch(ref patch) => {
                self.command_apply_source_patch(&command, patch)
            },
            Command::SelectScene(scene) => self.command_select_scene(scene),
            Command::Undo => self.command_undo(),
            Command::Redo => self.command_redo(),
            Command::ScrollToLine(line, column) => self.command_scroll_to_line(line, column),
            Command::OpenParagraphTakes {
                epoch,
                ref scene,
                ref paragraph,
            } => {
                if epoch == self.document_store.source.epoch() {
                    self.narration_takes.open_paragraph(
                        &self.document_store.source,
                        scene.clone(),
                        paragraph,
                    );
                }
                vec![]
            },
            Command::RevealNarration {
                epoch,
                scene,
                marker,
            } => self.command_reveal_narration(epoch, scene.as_deref(), &marker),
            Command::ReviewNarrationCue {
                epoch,
                scene,
                line,
                marker,
            } => self.command_review_narration_cue(epoch, scene.as_deref(), line, &marker),
            Command::ZoomToSelection => self.command_zoom_to_selection(),
            Command::ZoomToAll => self.command_zoom_to_all(),
            // Find/replace applies its edit directly in the modal handler.
            Command::FindReplaceOne | Command::FindReplaceAll => vec![],
            Command::SetWorkInputOverride { name, value } => {
                self.command_set_work_input_override(&name, value)
            },
            Command::ResetWorkInputOverrides => self.command_reset_work_input_overrides(),
        }
    }

    /// Open a document after resolving any unsaved source changes.
    fn command_open_file(
        &mut self,
        path: PathBuf,
        position: Option<(usize, usize)>,
    ) -> Vec<Effect> {
        if self.document_store.source.is_dirty() {
            self.ui_store.unsaved_changes.open(
                StatusText::message("gui-unsaved-open", [("path", path.display().to_string())]),
                match position {
                    Some((line, column)) => Command::OpenFileAt(path, line, column),
                    None => Command::OpenFile(path),
                }
                .into(),
            );
            return vec![];
        }
        let workspace = crate::app::file_tree::workspace_root_for(&path);
        match self.load_worker.submit(path.clone(), Some(workspace)) {
            Ok(token) => {
                self.pending_open = Some(PendingOpen {
                    token,
                    position,
                    source_epoch: self.document_store.source.epoch(),
                    retries: 0,
                });
                self.preview_store.preview.set_status_info(StatusText::message(
                    "gui-status-opening",
                    [("path", path.display().to_string())],
                ));
            },
            Err(err) => {
                self.pending_open = None;
                self.preview_store.preview.set_status_error(StatusText::message(
                    "gui-status-open-failed-detail",
                    [("path", path.display().to_string()), ("detail", err)],
                ));
            },
        }
        self.preview_store.preview_dirty = true;
        vec![]
    }

    pub(super) fn complete_open(&mut self, response: LoadResponse) {
        let Some(open) = self.pending_open.take_if(|open| open.token == response.token) else {
            return;
        };
        let path = response.path;
        if self.document_store.source.epoch() != open.source_epoch
            || self.document_store.source.is_dirty()
        {
            self.preview_store.preview.set_status_error(StatusText::message(
                "gui-file-open-canceled",
                [("path", path.display().to_string())],
            ));
            self.preview_store.preview_dirty = true;
            return;
        }
        if response.entry_observation.changed(&path) && open.retries < 3 {
            self.command_open_file(path, open.position);
            if let Some(pending) = &mut self.pending_open {
                pending.retries = open.retries + 1;
            }
            return;
        }
        let document = match response.result {
            Ok(document) => document,
            Err(error) => {
                self.preview_store.preview.error = Some(error.to_string());
                self.preview_store.preview.set_status_error(StatusText::message(
                    "gui-file-open-failed",
                    [("path", path.display().to_string())],
                ));
                self.preview_store.preview_dirty = true;
                return;
            },
        };
        file::apply_loaded_document(
            &mut self.document_store,
            &mut self.workspace_store,
            &mut self.preview_store,
            &mut self.ui_store,
            document,
            response.entry_observation,
        );
        if let Some((line, column)) = open.position {
            self.command_scroll_to_line(line, column);
        }
        self.detect_recovery_prompt();
    }

    fn command_toggle_expand_dir(&mut self, path: PathBuf) -> Vec<Effect> {
        file::handle_toggle_expand_dir(&mut self.workspace_store, &self.document_store, path)
    }

    /// Workspace switch flow, including the dirty-document confirmation.
    fn command_switch_workspace(&mut self, path: PathBuf) -> Vec<Effect> {
        if self.document_store.source.is_dirty() {
            self.ui_store.unsaved_changes.open(
                StatusText::message("gui-unsaved-switch", [("path", path.display().to_string())]),
                Command::SwitchWorkspace(path).into(),
            );
            return vec![];
        }
        let effects = file::handle_switch_workspace(
            &mut self.workspace_store,
            &self.document_store,
            path.clone(),
        );
        if path.is_dir() {
            self.ui_store.view.welcome_open = false;
        }
        effects
    }

    fn command_save(&mut self) -> Vec<Effect> {
        if self.recovery_prompt_pending() {
            return vec![Effect::Toast(self.recovery_prompt_save_blocked())];
        }
        self.narration_takes.checkpoint(&self.document_store.source, false);
        let effects = file::handle_save(&mut self.document_store, &mut self.preview_store);
        if !self.document_store.source.is_dirty() {
            self.workspace_store.note_saved_document();
            self.narration_takes.checkpoint(&self.document_store.source, true);
        }
        effects
    }

    fn command_reload(&mut self) -> Vec<Effect> {
        if self.recovery_prompt_pending() {
            return vec![Effect::Toast(eparts::widget::toast::Toast::warning(
                i18n::text_for(self.ui_store.view.language, "gui-recovery-before-reload"),
            ))];
        }
        if self.document_store.source.is_dirty() {
            self.ui_store
                .unsaved_changes
                .open(StatusText::message("gui-unsaved-reload", []), Command::Reload.into());
            return vec![];
        }
        file::handle_reload(
            &mut self.document_store,
            &mut self.preview_store,
            &mut self.ui_store,
            &mut self.workspace_store,
        )
    }

    fn command_set_work_input_override(
        &mut self,
        name: &str,
        value: Option<animatix::timeline::Value>,
    ) -> Vec<Effect> {
        match self.document_store.source.document.set_work_input_override(name, value) {
            Ok(true) => {
                let debounce = self.ui_store.rebuild_debounce_ms.min(60);
                self.preview_store.pending_rebuild_at =
                    Some(Instant::now() + Duration::from_millis(debounce));
                self.preview_store.preview_dirty = true;
                vec![Effect::Repaint]
            },
            Ok(false) => vec![],
            Err(detail) => vec![Effect::Toast(eparts::widget::toast::Toast::warning(detail))],
        }
    }

    fn command_reset_work_input_overrides(&mut self) -> Vec<Effect> {
        if self.document_store.source.document.reset_work_input_overrides() {
            self.preview_store.pending_rebuild_at = None;
            self.submit_rebuild();
            self.preview_store.preview_dirty = true;
            return vec![Effect::Repaint];
        }
        vec![]
    }

    pub(super) fn submit_rebuild(&mut self) {
        file::handle_rebuild_submit(
            &mut self.rebuild_worker,
            &self.document_store,
            &mut self.preview_store,
        );
    }

    fn command_toggle_playback(&mut self) -> Vec<Effect> {
        playback::handle_toggle_playback(&mut self.preview_store)
    }

    fn command_scrub_to(&mut self, time: f64) -> Vec<Effect> {
        playback::handle_scrub_to(
            &mut self.document_store,
            &mut self.preview_store,
            &mut self.ui_store,
            time,
        )
    }

    fn command_toggle_presentation_mode(&mut self) -> Vec<Effect> {
        playback::handle_toggle_presentation_mode(&mut self.preview_store)
    }

    fn command_toggle_editor_sync(&mut self) -> Vec<Effect> {
        playback::handle_toggle_editor_sync(&mut self.ui_store)
    }

    fn command_editor_changed(&mut self) -> Vec<Effect> {
        playback::handle_editor_changed(
            &mut self.document_store,
            &mut self.preview_store,
            &self.ui_store,
        )
    }

    fn command_apply_source_patch(
        &mut self,
        command: &Command,
        patch: &crate::editor::source_patch::SourcePatch,
    ) -> Vec<Effect> {
        let Some(text) = patch.apply(&self.document_store.source) else {
            return vec![Effect::Notice(
                eparts::widget::toast::ToastLevel::Warning,
                crate::app::i18n::StatusText::message("gui-narration-source-stale", []),
            )];
        };
        let snapshot = self.ui_store.snapshot_with_preview(&self.preview_store);
        self.document_store.snapshot(command.clone(), snapshot.clone());
        self.document_store.replace_text_with_ui(text, snapshot);
        self.preview_store.pending_rebuild_at =
            Some(Instant::now() + Duration::from_millis(self.ui_store.rebuild_debounce_ms));
        self.preview_store.preview.error = None;
        vec![Effect::Status(crate::app::i18n::StatusText::message(
            "gui-status-patch-rebuild",
            [("action", patch.label().to_owned())],
        ))]
    }

    fn command_select_scene(&mut self, scene: String) -> Vec<Effect> {
        self.ui_store.selection.outline_reveal = None;
        self.ui_store.selection.selection.clear_tapped_place();
        self.ui_store.selection.selected_keyframes.clear();
        scene::handle_select_scene(
            &mut self.document_store,
            &mut self.preview_store,
            &mut self.ui_store,
            scene,
        )
    }

    fn command_undo(&mut self) -> Vec<Effect> {
        ui::handle_undo(&mut self.document_store, &mut self.preview_store, &mut self.ui_store)
    }

    fn command_redo(&mut self) -> Vec<Effect> {
        ui::handle_redo(&mut self.document_store, &mut self.preview_store, &mut self.ui_store)
    }

    fn command_scroll_to_line(&mut self, line: usize, column: usize) -> Vec<Effect> {
        self.reveal_source_editor();
        self.document_store
            .source
            .editor
            .set_source_view(crate::editor::narration::SourceView::Full);
        ui::handle_scroll_to_line(&mut self.document_store, line, column)
    }

    fn reveal_source_editor(&mut self) {
        self.ui_store.view.preview_fullscreen = false;
        if self.ui_store.view.layout_preset != crate::app::LayoutPreset::Code {
            ui::handle_apply_layout(&mut self.ui_store, crate::app::LayoutPreset::Code);
        }
        if self.ui_store.view.compact_drawer == Some(crate::app::panels::CompactDrawer::Detail) {
            self.ui_store.view.compact_drawer = None;
        }
    }

    fn command_reveal_narration(
        &mut self,
        epoch: crate::app::document::version::SourceEpoch,
        scene: Option<&str>,
        marker: &str,
    ) -> Vec<Effect> {
        let source = &mut self.document_store.source;
        if source.epoch() != epoch || source.editor.text() != source.text() {
            return vec![Effect::Notice(
                eparts::widget::toast::ToastLevel::Warning,
                crate::app::i18n::StatusText::message("gui-narration-cue-refresh", []),
            )];
        }
        if source.editor.reveal_narration(scene, marker) {
            self.reveal_source_editor();
            vec![]
        } else {
            vec![Effect::Notice(
                eparts::widget::toast::ToastLevel::Warning,
                crate::app::i18n::StatusText::message("gui-narration-cue-no-match", []),
            )]
        }
    }

    fn command_review_narration_cue(
        &mut self,
        epoch: crate::app::document::version::SourceEpoch,
        scene: Option<&str>,
        line: usize,
        marker: &str,
    ) -> Vec<Effect> {
        let source = &self.document_store.source;
        let document = &source.document;
        if source.epoch() != epoch
            || source.editor.text() != source.text()
            || self.preview_store.has_pending_rebuild()
            || document.last_rebuild_error.is_some()
        {
            return vec![Effect::Notice(
                eparts::widget::toast::ToastLevel::Warning,
                crate::app::i18n::StatusText::message("gui-narration-cue-rebuild", []),
            )];
        }
        let resolve = |statements: &[animatix_syntax::ast::Stmt]| {
            crate::app::panels::timeline_panel::review_markers(
                statements,
                document.timeline.as_ref(),
                document.composition.as_ref(),
                &document.diagnostics,
            )
            .iter()
            .find(|target| {
                target.scene.as_deref() == scene
                    && target
                        .expression
                        .split_once('@')
                        .is_some_and(|(_, tail)| tail.split_whitespace().next() == Some(marker))
                    && (target.line == Some(line)
                        || animatix_syntax::narration::is_implicit_anchor(marker))
            })
            .and_then(|target| target.time_s)
        };
        let time = document.raw_statements.as_deref().and_then(resolve);
        let mut effects = ui::handle_show_timeline(&mut self.ui_store);
        if let Some(time) = time {
            effects.extend(self.command_scrub_to(time).into_iter().filter(|effect| {
                !matches!(effect, Effect::EditorScroll(_) | Effect::EditorHighlight(_))
            }));
        } else {
            effects.push(Effect::Notice(
                eparts::widget::toast::ToastLevel::Warning,
                crate::app::i18n::StatusText::message("gui-narration-cue-unresolved", []),
            ));
        }
        effects
    }

    fn command_zoom_to_selection(&mut self) -> Vec<Effect> {
        ui::handle_zoom_to_selection(&mut self.preview_store, &self.ui_store, &self.document_store)
    }

    fn command_zoom_to_all(&mut self) -> Vec<Effect> {
        ui::handle_zoom_to_all(&mut self.preview_store, &self.document_store)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use crate::app::commands::{Command, Effect, ShellAction};
    use crate::app::document::{recovery_path, write_recovery};
    use crate::app::test_support::TestTempDir;

    use super::*;

    #[test]
    fn open_retries_when_the_entry_changes_before_acceptance() {
        let dir = TestTempDir::new("open-entry-replaced");
        let current = dir.path().join("current.amx");
        let requested = dir.path().join("requested.amx");
        let replacement = dir.path().join("replacement.tmp");
        std::fs::write(&current, "#0s\ncurrent: Rect\n").unwrap();
        std::fs::write(&requested, "#0s\nold: Rect\n").unwrap();
        let mut shell = GuiShell::load(current.clone(), false);
        shell.handle_action(Command::OpenFile(requested.clone()).into());
        let response = shell.load_worker.wait_for_response();
        let updated = "#0s\nfresh: Rect\n";
        std::fs::write(&replacement, updated).unwrap();
        std::fs::rename(replacement, &requested).unwrap();
        shell.complete_open(response);

        assert_eq!(shell.document_store.source.file_path(), current);
        let response = shell.load_worker.wait_for_response();
        shell.complete_open(response);
        assert!(shell.pending_open.is_none());
        assert_eq!(shell.document_store.source.file_path(), requested);
        assert_eq!(shell.document_store.source.text(), updated);
    }

    #[test]
    fn reload_keeps_pending_recovery_until_user_decides() {
        let dir = TestTempDir::new("reload-pending-recovery");
        let source_path = dir.path().join("scene.amx");
        let disk_text = "#0s\nbox: Rect, size: (100, 100)\n";
        let recovery_text = "#0s\nbox: Rect, size: (200, 200)\n";
        std::fs::write(&source_path, disk_text).expect("write source");

        // Make recovery strictly newer even on filesystems with coarse mtime precision.
        std::fs::File::options()
            .write(true)
            .open(&source_path)
            .expect("open source")
            .set_modified(SystemTime::now() - Duration::from_secs(600))
            .expect("backdate source");
        write_recovery(&source_path, recovery_text).expect("write recovery sidecar");

        let mut shell = GuiShell::load(source_path.clone(), false);
        let sidecar = recovery_path(&source_path);
        assert!(shell.recovery_prompt_pending());
        assert!(!shell.document_store.source.is_dirty());
        assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), recovery_text);

        let effects = shell.handle_action(ShellAction::Command(Command::Reload));

        let expected = i18n::text_for(shell.ui_store.view.language, "gui-recovery-before-reload");
        assert!(matches!(
            effects.first(),
            Some(Effect::Toast(toast)) if toast.message == expected
        ));
        assert!(shell.recovery_prompt_pending());
        assert_eq!(shell.document_store.source.text(), disk_text);
        assert_eq!(
            std::fs::read_to_string(&sidecar).unwrap(),
            recovery_text,
            "reload must preserve the only recovery copy until Recover or Discard"
        );
    }
}
