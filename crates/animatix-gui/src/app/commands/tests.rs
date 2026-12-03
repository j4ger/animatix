use super::*;

mod command_queue_tests {
    use super::*;

    #[test]
    fn command_sender_enqueues_and_drains_commands() {
        let mut queue = CommandQueue::new();
        let sender = queue.sender();
        sender.send_command(Command::Rebuild).expect("queue should be open");
        sender.send_command(Command::ZoomToAll).expect("queue should be open");

        let mut executed = Vec::new();
        queue.drain_with(|action| executed.push(action));

        assert_eq!(executed.len(), 2);
        assert!(matches!(executed[0], ShellAction::Command(Command::Rebuild)));
        assert!(matches!(executed[1], ShellAction::Command(Command::ZoomToAll)));

        let mut remaining = Vec::new();
        queue.drain_with(|action| remaining.push(action));
        assert!(remaining.is_empty(), "drain should consume every queued command");
    }

    #[test]
    fn command_queue_drain_appends_to_per_frame_queue() {
        let mut queue = CommandQueue::new();
        queue.push(Command::Rebuild);

        let mut frame_actions = ActionQueue::default();
        queue.drain_into(&mut frame_actions);
        assert_eq!(frame_actions.len(), 1);
        assert!(matches!(frame_actions[0], ShellAction::Command(Command::Rebuild)));

        let mut remaining = Vec::new();
        queue.drain_with(|action| remaining.push(action));
        assert!(remaining.is_empty(), "drain_into should consume every queued command");
    }
}

mod workbench_boundary_tests {
    use super::*;
    use crate::app::{GuiShell, WorkspaceTab, persistence};

    fn shell() -> GuiShell {
        let mut shell =
            GuiShell::load(std::path::PathBuf::from("missing-workbench-test.amx"), false);
        shell.document_store = crate::app::test_support::make_document_store("#0s\n");
        shell
    }

    #[test]
    fn review_actions_change_view_state_without_editing_source_or_history() {
        let mut shell = shell();
        let source = r#"# Intro
#0s
intro: Text, text: "Intro"

# Outro
#0s
outro: Text, text: "Outro"
"#;
        shell.document_store = crate::app::test_support::make_document_store(source);
        let before = shell.document_store.source.document.source_text.clone();
        let actions = [
            Command::SelectScene("Outro".into()),
            Command::ScrubTo(0.5),
            Command::TogglePlayback,
        ];
        for command in actions {
            shell.handle_action(command.into());
        }
        assert_eq!(shell.document_store.source.document.source_text, before);
        assert!(shell.document_store.history.undo_stack.is_empty());
        assert!(shell.document_store.history.redo_stack.is_empty());
        assert_eq!(shell.document_store.source.document.active_scene.as_deref(), Some("Outro"));
    }

    #[test]
    fn source_editor_changes_remain_authoritative() {
        let mut shell = shell();
        shell
            .document_store
            .source
            .editor
            .set_document(std::path::Path::new("test.amx"), "#0s\n#1s\n".into());
        shell.handle_action(Command::EditorChanged.into());
        assert_eq!(shell.document_store.source.document.source_text, "#0s\n#1s\n");
        assert!(shell.preview_store.has_pending_rebuild());
    }

    #[test]
    fn narration_patch_is_one_undoable_source_edit_and_cannot_be_replayed() {
        use crate::editor::source_patch::SourcePatch;

        let mut shell = shell();
        let source = "// 原始注释\r\n#1s:\r\nbox: Rect\r\n";
        shell.document_store = crate::app::test_support::make_document_store(source);
        let start = source.find("#1s").unwrap();
        let store = &shell.document_store.source;
        let patch = SourcePatch::new(
            &store.editor,
            store.epoch(),
            start..start + 3,
            "#narration@marker".into(),
            "Bind narration timing",
        )
        .unwrap();

        shell.handle_action(Command::ApplySourcePatch(patch.clone()).into());
        let updated = source.replace("#1s", "#narration@marker");
        assert_eq!(shell.document_store.source.editor.text(), updated);
        assert_eq!(shell.document_store.source.text(), updated);
        assert_eq!(shell.document_store.history.undo_stack.len(), 1);
        assert!(shell.preview_store.has_pending_rebuild());

        shell.handle_action(Command::Undo.into());
        assert_eq!(shell.document_store.source.text(), source);
        shell.handle_action(Command::ApplySourcePatch(patch).into());
        assert_eq!(shell.document_store.source.text(), source);
        assert!(shell.document_store.history.undo_stack.is_empty());
        shell.handle_action(Command::Redo.into());
        assert_eq!(shell.document_store.source.text(), updated);
    }

    #[test]
    fn inspect_and_outline_reveal_preserve_transport_in_docked_and_compact_layouts() {
        use crate::app::panels::{CompactDrawer, SidebarTab};
        use crate::app::preview::actor_selection::ActorTarget;
        let mut shell = shell();
        shell.document_store = crate::app::test_support::make_document_store(
            "# Intro\n#0s\nhero: Rect\nplay Outro [fade, 400ms]\n# Outro\n#0s\nhero: Rect\n",
        );
        shell.document_store.source.document.active_scene = Some("Intro".into());
        shell.preview_store.preview.playback.current_time_s = 0.2;
        shell.preview_store.preview.playback.is_playing = true;
        let target = ActorTarget::new(Some("Outro"), "hero");
        shell.ui_store.selection.selected_actors.pick(target.clone(), false);

        for compact in [false, true] {
            shell.ui_store.view.compact = compact;
            persistence::set_detail_visible(&mut shell.ui_store.view.tree, !compact);
            shell.ui_store.view.compact_drawer = None;
            for _ in 0..2 {
                shell.handle_action(ShellAction::View(ViewAction::InspectSelection));
            }
            if compact {
                assert_eq!(shell.ui_store.view.compact_drawer, Some(CompactDrawer::Detail));
            } else {
                assert!(persistence::detail_visible(&shell.ui_store.view.tree));
            }
            persistence::set_pane_visible(
                &mut shell.ui_store.view.tree,
                WorkspaceTab::Sidebar,
                false,
            );
            shell.handle_action(ShellAction::View(ViewAction::RevealSelectionInOutline));
            assert!(matches!(shell.ui_store.sidebar_tab, SidebarTab::Outline));
            if compact {
                assert_eq!(shell.ui_store.view.compact_drawer, Some(CompactDrawer::Sidebar));
            } else {
                assert!(persistence::pane_visible(
                    &shell.ui_store.view.tree,
                    WorkspaceTab::Sidebar
                ));
            }
            assert_eq!(shell.ui_store.selection.outline_reveal.as_ref().unwrap().target, target);
            assert_eq!(shell.ui_store.selection.selected_actors.primary(), Some(&target));
            assert_eq!(shell.preview_store.preview.playback.current_time_s(), 0.2);
            assert!(shell.preview_store.preview.playback.is_playing);
            assert_eq!(shell.document_store.source.document.active_scene.as_deref(), Some("Intro"));
        }
    }

    #[test]
    fn source_navigation_reveals_the_shared_editor_without_toggling_it_closed() {
        let mut shell = shell();
        shell
            .ui_store
            .selection
            .selected_actors
            .pick(crate::app::preview::actor_selection::ActorTarget::new(None, "pulse"), true);
        let initial_time = shell.preview_store.preview.playback.current_time_s();
        for compact in [false, true] {
            shell.ui_store.view.compact = compact;
            shell.ui_store.view.compact_drawer = Some(crate::app::panels::CompactDrawer::Detail);
            shell.handle_action(Command::ScrollToLine(1, 1).into());
            assert!(persistence::pane_visible(&shell.ui_store.view.tree, WorkspaceTab::Code));
            assert!(shell.ui_store.view.compact_drawer.is_none());
            assert_eq!(shell.preview_store.preview.playback.current_time_s(), initial_time);
            assert!(shell.ui_store.selection.selected_actors.contains(None, "pulse"));
        }
    }

    #[test]
    fn imported_diagnostic_jump_waits_for_the_matching_file_load() {
        use crate::app::test_support::TestTempDir;

        let directory = TestTempDir::new("jump-to-declaration");
        let current = plugin_scene(directory.path(), "current", "Current", true);
        let earlier = plugin_scene(directory.path(), "earlier", "Earlier", true);
        let imported = plugin_scene(directory.path(), "imported", "Imported", true);
        std::fs::write(&imported, "#0s\nrow: Group {\n  disk: Rect\n}\n").unwrap();
        let mut shell = GuiShell::load(current.clone(), false);
        shell
            .ui_store
            .selection
            .selected_actors
            .pick(crate::app::preview::actor_selection::ActorTarget::new(None, "box"), true);
        shell.handle_action(Command::OpenFileAt(earlier, 1, 0).into());
        shell.handle_action(Command::OpenFileAt(imported.clone(), 2, 2).into());
        assert_eq!(shell.document_store.source.file_path(), current);
        assert!(
            shell
                .plugin_manager
                .manifest()
                .primitives
                .iter()
                .any(|p| p.type_name == "Current")
        );
        finish_open(&mut shell);
        assert_eq!(shell.document_store.source.file_path(), imported);
        assert_eq!(shell.document_store.source.editor.highlighted_line, Some(2));
        assert!(shell.ui_store.selection.selected_actors.is_empty());
        let document = &shell.document_store.source.document;
        assert!(document.raw_statements.is_some());
        assert_eq!(document.extension_manifest, shell.plugin_manager.manifest());
        assert_eq!(document.extension_manifest.primitives[0].type_name, "Imported");
        assert!(std::sync::Arc::ptr_eq(
            &document.extension_context,
            &shell.plugin_manager.context()
        ));
    }

    #[test]
    fn failed_or_canceled_open_keeps_the_current_document_plugins() {
        use crate::app::test_support::TestTempDir;

        let directory = TestTempDir::new("open-with-plugins");
        let current = plugin_scene(directory.path(), "current", "Current", true);
        for (scene, exists, edit, save) in [
            ("missing", false, false, false),
            ("edited", true, true, false),
            ("saved", true, true, true),
        ] {
            let requested = plugin_scene(directory.path(), scene, "Requested", exists);
            let mut shell = GuiShell::load(current.clone(), false);
            let manifest = shell.plugin_manager.manifest();
            assert!(manifest.primitives.iter().any(|primitive| primitive.type_name == "Current"));

            let rebuild = std::time::Instant::now() + std::time::Duration::from_secs(60);
            shell.preview_store.pending_rebuild_at = Some(rebuild);
            shell.handle_action(Command::OpenFile(requested).into());
            if edit {
                shell.document_store.replace_text("#0s\nchanged: Rect\n".into());
            }
            if save {
                shell.handle_action(Command::Save.into());
            }
            finish_open(&mut shell);

            assert_eq!(shell.document_store.source.file_path(), current, "{scene}");
            assert_eq!(shell.preview_store.pending_rebuild_at, Some(rebuild), "{scene}");
            assert_eq!(shell.plugin_manager.manifest(), manifest, "{scene}");
            assert_eq!(
                shell.document_store.source.document.extension_manifest, manifest,
                "{scene}"
            );
        }
    }

    #[test]
    fn open_uses_explicit_plugins_changed_while_loading() {
        use crate::app::test_support::TestTempDir;

        let directory = TestTempDir::new("open-with-updated-plugin-paths");
        let current = plugin_scene(directory.path(), "current", "Current", true);
        let requested = plugin_scene(directory.path(), "requested", "Requested", true);
        let explicit = plugin_scene(directory.path(), "explicit", "Explicit", false)
            .with_file_name("scene.amx-plugin.toml");
        let mut shell = GuiShell::load(current, false);
        shell.handle_action(Command::OpenFile(requested.clone()).into());
        assert!(shell.plugin_manager.set_explicit_plugin_paths(vec![explicit.clone()]));
        shell.apply_plugin_reload();
        finish_open(&mut shell);

        assert_eq!(shell.document_store.source.file_path(), requested);
        assert_eq!(shell.plugin_manager.explicit_plugin_paths(), &[explicit]);
        let manifest = &shell.document_store.source.document.extension_manifest;
        assert_eq!(*manifest, shell.plugin_manager.manifest());
        assert!(manifest.primitives.iter().any(|p| p.type_name == "Explicit"));
        assert!(manifest.primitives.iter().any(|p| p.type_name == "Requested"));
        assert!(!manifest.primitives.iter().any(|p| p.type_name == "Current"));
    }

    fn plugin_scene(
        root: &std::path::Path,
        dir: &str,
        primitive: &str,
        exists: bool,
    ) -> std::path::PathBuf {
        let dir = root.join(dir);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("scene.amx-plugin.toml"),
            format!("[[primitives]]\ntype_name = \"{primitive}\"\n"),
        )
        .unwrap();
        let path = dir.join("scene.amx");
        if exists {
            std::fs::write(&path, "#0s\nbox: Rect\n").unwrap();
        }
        path
    }

    fn finish_open(shell: &mut GuiShell) {
        use std::time::{Duration, Instant};

        assert!(shell.pending_open.is_some());
        let deadline = Instant::now() + Duration::from_secs(15);
        while shell.pending_open.is_some() && Instant::now() < deadline {
            shell.prepare_frame();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(shell.pending_open.is_none(), "load did not finish");
    }

    #[test]
    fn mode_and_settings_routes_leave_document_transport_and_selection_in_place() {
        use crate::app::LayoutPreset;
        let mut shell = shell();
        shell.document_store = crate::app::test_support::make_document_store("#0s\npulse: Rect\n");
        shell.preview_store.preview.playback.duration_s = 3.0;
        shell.handle_action(Command::ScrubTo(1.25).into());
        shell
            .ui_store
            .selection
            .selected_actors
            .pick(crate::app::preview::actor_selection::ActorTarget::new(None, "pulse"), true);

        let source = shell.document_store.source.text().to_owned();
        shell.handle_action(ShellAction::View(ViewAction::ApplyLayout(LayoutPreset::Code)));
        shell.handle_action(ShellAction::View(ViewAction::OpenSettings));
        assert!(shell.ui_store.view.settings_open);
        shell.ui_store.view.settings_open = false;
        assert_eq!(shell.ui_store.view.layout_preset, LayoutPreset::Code);
        shell.handle_action(ShellAction::View(ViewAction::ApplyLayout(LayoutPreset::Animate)));

        assert_eq!(shell.document_store.source.text(), source);
        assert_eq!(shell.preview_store.preview.playback.current_time_s(), 1.25);
        assert!(shell.ui_store.selection.selected_actors.contains(None, "pulse"));
    }

    #[test]
    fn fullscreen_is_a_reversible_view_without_dock_mutation() {
        let mut shell = shell();
        let before = ron::to_string(&shell.ui_store.view.tree).unwrap();
        for expected in [true, false] {
            shell.handle_action(ShellAction::View(ViewAction::TogglePreviewFullscreen));
            assert_eq!(shell.ui_store.view.preview_fullscreen, expected);
            assert_eq!(ron::to_string(&shell.ui_store.view.tree).unwrap(), before);
        }
    }

    #[test]
    fn in_flight_manual_rebuild_blocks_export_of_last_good_snapshot() {
        let dir = crate::app::test_support::TestTempDir::new("export-in-flight-rebuild");
        let path = dir.path().join("scene.amx");
        std::fs::write(&path, "#0s\nbox: Rect, size: (100, 100)\n").unwrap();

        let mut shell = GuiShell::load(path, false);
        assert!(shell.document_store.current.is_some());
        assert!(!shell.document_store.snapshot_is_stale());
        assert!(!shell.document_store.showing_last_good());
        assert!(shell.document_store.source.document.last_rebuild_error.is_none());
        assert!(!shell.preview_store.has_pending_rebuild());

        shell.handle_action(Command::Rebuild.into());
        assert!(shell.preview_store.in_flight_rebuild.is_some());

        let effects = shell.handle_action(ShellAction::View(ViewAction::OpenExportDialog));

        assert!(matches!(
            effects.first(),
            Some(Effect::Status(message)) if message.canonical().contains("Export unavailable")
        ));
        assert!(!shell.export_store.export_dialog_open);
    }

    #[test]
    fn pending_build_blocks_export_dialog() {
        let mut shell = shell();
        shell.handle_action(Command::EditorChanged.into());
        let effects = shell.handle_action(ShellAction::View(ViewAction::OpenExportDialog));
        assert!(
            matches!(effects.first(), Some(Effect::Status(message)) if message.canonical().contains("Export unavailable"))
        );
    }
}
