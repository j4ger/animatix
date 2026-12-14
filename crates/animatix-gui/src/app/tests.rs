use std::path::PathBuf;

use animatix::timeline::SceneDimensions;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use egui::Vec2;

use super::{
    GuiShell, LayoutPreset, WorkspaceTab, default_tree, diagnostics_banner_message,
    diagnostics_summary_color, fit_preview, has_source_load_failure, preview,
    primary_diagnostic_phase,
};
use crate::app::design_tokens::semantic::status::DIAGNOSTIC_ERROR;

#[test]
fn opening_a_relative_scene_reveals_its_deep_workspace_path() {
    let cwd = std::env::current_dir().unwrap();
    let workspace = tempfile::tempdir_in(&cwd).unwrap();
    std::fs::create_dir(workspace.path().join(".git")).unwrap();
    std::fs::write(workspace.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let dir = workspace.path().join("scenes/one/two/three/four/five");
    std::fs::create_dir_all(&dir).unwrap();
    let scene = dir.join("main.amx");
    std::fs::write(&scene, "#0s\nbox: Rect\n").unwrap();

    let mut shell = GuiShell::load(scene.strip_prefix(cwd).unwrap().to_path_buf(), false);
    assert_eq!(shell.workspace_store.workspace_root, workspace.path());
    shell.workspace_store.file_tree = shell.workspace_store.file_tree_loader.wait();
    assert!(
        shell
            .workspace_store
            .file_tree
            .iter()
            .any(|entry| { entry.path == scene && !entry.is_dir && entry.depth == 6 })
    );

    shell.handle_command(super::Command::ToggleExpandDir(dir));
    shell.workspace_store.file_tree = shell.workspace_store.file_tree_loader.wait();
    assert!(shell.workspace_store.file_tree.iter().all(|entry| entry.path != scene));
}

#[test]
fn switching_workspaces_updates_the_project_tree_on_a_frame() {
    let original = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let scene = original.path().join("main.amx");
    let other = destination.path().join("other.amx");
    for path in [&scene, &other] {
        std::fs::write(path, "#0s\nbox: Rect\n").unwrap();
    }

    let mut shell = GuiShell::load(scene.clone(), false);
    shell.workspace_store.file_tree = shell.workspace_store.file_tree_loader.wait();
    assert!(shell.workspace_store.file_tree.iter().any(|entry| entry.path == scene));

    let (notify, ready) = crossbeam_channel::bounded(1);
    shell.workspace_store.file_tree_loader.set_repaint(move || {
        let _ = notify.try_send(());
    });
    shell.handle_command(super::Command::SwitchWorkspace(destination.path().to_path_buf()));
    assert!(shell.workspace_store.file_tree.is_empty());
    assert!(shell.workspace_store.file_tree_loader.pending());

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while shell.workspace_store.file_tree_loader.pending() {
        ready.recv_deadline(deadline).unwrap();
        shell.prepare_frame();
    }
    assert_eq!(shell.workspace_store.file_tree.len(), 1);
    assert_eq!(shell.workspace_store.file_tree[0].path, other);
}

#[test]
fn review_uses_three_visible_panes_and_write_adds_the_shared_editor() {
    use super::persistence::{apply_layout_preset, pane_visible, show_inspector};
    let mut tree = default_tree();
    for tab in [
        WorkspaceTab::Sidebar,
        WorkspaceTab::Preview,
        WorkspaceTab::Timeline,
    ] {
        assert!(pane_visible(&tree, tab));
    }
    assert!(!pane_visible(&tree, WorkspaceTab::Code));
    assert!(!pane_visible(&tree, WorkspaceTab::Inspector));
    assert!(tree.tiles.find_pane(&WorkspaceTab::Curves).is_none());
    let timeline = tree.tiles.find_pane(&WorkspaceTab::Timeline).unwrap();
    assert_eq!(tree.tiles.parent_of(timeline), tree.root);
    show_inspector(&mut tree);
    assert!(apply_layout_preset(&mut tree, LayoutPreset::Code, 1440.0, 960.0));
    assert!(pane_visible(&tree, WorkspaceTab::Code));
    assert!(pane_visible(&tree, WorkspaceTab::Inspector));
    assert!(apply_layout_preset(&mut tree, LayoutPreset::Animate, 1440.0, 960.0));
    assert!(!pane_visible(&tree, WorkspaceTab::Code));
    assert!(pane_visible(&tree, WorkspaceTab::Inspector), "keep the user's pin");
}

#[test]
fn preview_fit_uses_scene_dimensions_aspect_ratio() {
    let fitted = fit_preview(
        SceneDimensions {
            width: 1000,
            height: 1000,
        },
        Vec2::new(400.0, 200.0),
    );
    assert!((fitted.x - fitted.y).abs() < 0.001);
}

#[test]
fn timeline_fraction_clamps_to_bounds() {
    assert_eq!(preview::timeline_fraction(-1.0, 10.0), 0.0);
    assert_eq!(preview::timeline_fraction(5.0, 10.0), 0.5);
    assert_eq!(preview::timeline_fraction(20.0, 10.0), 1.0);
}

#[test]
fn pointer_position_maps_to_scrub_time() {
    let rect = egui::Rect::from_min_max(egui::pos2(10.0, 0.0), egui::pos2(210.0, 20.0));
    assert_eq!(preview::time_from_pointer_x(rect, 10.0, 8.0), 0.0);
    assert!((preview::time_from_pointer_x(rect, 110.0, 8.0) - 4.0).abs() < 0.001);
    assert_eq!(preview::time_from_pointer_x(rect, 210.0, 8.0), 8.0);
}

#[test]
fn diagnostics_summary_color_turns_red_when_errors_exist() {
    let diagnostics = vec![Diagnostic::error(
        DiagnosticCode::SourceLoadFailure,
        DiagnosticPhase::Parse,
        "parse failed",
    )];

    assert_eq!(diagnostics_summary_color(&diagnostics), DIAGNOSTIC_ERROR);
}

#[test]
fn has_source_load_failure_detects_blocking_parse_entries() {
    let diagnostics = vec![Diagnostic::error(
        DiagnosticCode::SourceLoadFailure,
        DiagnosticPhase::Parse,
        "parse failed",
    )];

    assert!(has_source_load_failure(&diagnostics));
}

#[test]
fn primary_diagnostic_phase_prefers_parse_then_build_then_render() {
    let diagnostics = vec![
        Diagnostic::warning(
            DiagnosticCode::MediaLoadFailure,
            DiagnosticPhase::Render,
            "render warning",
        ),
        Diagnostic::error(DiagnosticCode::UnknownAction, DiagnosticPhase::Build, "build error"),
        Diagnostic::error(DiagnosticCode::SourceLoadFailure, DiagnosticPhase::Parse, "parse error"),
    ];

    assert_eq!(primary_diagnostic_phase(&diagnostics), Some(DiagnosticPhase::Parse));
}

#[test]
fn diagnostics_banner_message_shows_first_parse_error() {
    let diagnostics = vec![Diagnostic::error(
        DiagnosticCode::ParseError,
        DiagnosticPhase::Parse,
        "line 3, col 15: expected expression, found ','",
    )];

    assert_eq!(
        diagnostics_banner_message(&diagnostics, super::i18n::Language::English),
        Some("line 3, col 15: expected expression, found ','".to_string())
    );
}

#[test]
fn diagnostics_banner_message_shows_build_error_message() {
    let diagnostics = vec![Diagnostic::error(
        DiagnosticCode::UnknownAction,
        DiagnosticPhase::Build,
        "Unknown callable 'fade_ind'",
    )];

    assert_eq!(
        diagnostics_banner_message(&diagnostics, super::i18n::Language::English),
        Some("Unknown callable 'fade_ind'".to_string())
    );
}

#[test]
fn diagnostics_banner_message_shows_warning_when_no_errors() {
    let diagnostics = vec![Diagnostic::warning(
        DiagnosticCode::InvalidConfigValue,
        DiagnosticPhase::Parse,
        "parse warning",
    )];

    assert_eq!(
        diagnostics_banner_message(&diagnostics, super::i18n::Language::English),
        Some("parse warning".to_string())
    );
}

#[test]
fn diagnostics_banner_message_shows_first_error_over_warnings() {
    let diagnostics = vec![
        Diagnostic::warning(
            DiagnosticCode::InvalidConfigValue,
            DiagnosticPhase::Parse,
            "parse warning",
        ),
        Diagnostic::error(
            DiagnosticCode::UnknownAction,
            DiagnosticPhase::Build,
            "Unknown callable 'fade_ind'",
        ),
    ];

    assert_eq!(
        diagnostics_banner_message(&diagnostics, super::i18n::Language::English),
        Some("Unknown callable 'fade_ind'".to_string())
    );
}

#[test]
fn diagnostics_banner_message_shows_render_error_message() {
    let diagnostics = vec![Diagnostic::error(
        DiagnosticCode::RenderFailure,
        DiagnosticPhase::Render,
        "render failed",
    )];

    assert_eq!(
        diagnostics_banner_message(&diagnostics, super::i18n::Language::English),
        Some("render failed".to_string())
    );
}

#[test]
fn clear_render_error_removes_render_failure_state() {
    let mut shell = GuiShell::load(PathBuf::from("test_dummy.amx"), false);
    shell.set_render_error("preview failed".to_string());

    shell.clear_render_error("Live preview restored".to_string());

    assert!(shell.document_store.history.render_diagnostics.is_empty());
    assert!(shell.preview_store.preview.error.is_none());
    assert_eq!(shell.preview_store.preview.status.canonical(), "Live preview restored");
}

#[test]
fn clear_render_error_preserves_non_render_preview_failures() {
    let mut shell = GuiShell::load(PathBuf::from("test_dummy.amx"), false);
    shell.set_status("Open failed • missing.amx".to_string(), Some("missing file".to_string()));

    shell.clear_render_error("Live preview restored".to_string());

    assert!(shell.document_store.history.render_diagnostics.is_empty());
    assert_eq!(shell.preview_store.preview.error.as_deref(), Some("missing file"));
    assert_eq!(shell.preview_store.preview.status.canonical(), "Open failed • missing.amx");
}

/// A 5s preview at `time_s` with the standard 1920×1080 stage.
fn preview_at(time_s: f64) -> super::PreviewPaneState {
    let mut preview = super::PreviewPaneState::new(
        5.0,
        SceneDimensions {
            width: 1920,
            height: 1080,
        },
    );
    preview.playback.current_time_s = time_s;
    preview
}

#[test]
fn clamp_time_keeps_time_within_bounds() {
    let cases = [
        (0.0, 0.0),  // zero boundary
        (5.0, 5.0),  // max boundary
        (3.5, 3.5),  // valid time preserved
        (10.0, 5.0), // overshoot clamps to duration
        (-1.0, 0.0), // negative clamps to zero
    ];
    for (time_s, expected) in cases {
        let mut preview = preview_at(time_s);
        preview.playback.clamp_time();
        assert_eq!(preview.playback.current_time_s, expected, "clamp_time({time_s})");
    }

    // A zero duration clamps to the 0.1s minimum.
    let mut preview = super::PreviewPaneState::new(
        0.0,
        SceneDimensions {
            width: 1920,
            height: 1080,
        },
    );
    preview.playback.current_time_s = 5.0;
    preview.playback.clamp_time();
    assert_eq!(preview.playback.current_time_s, 0.1);
}

#[test]
fn clear_render_error_preserves_newer_non_render_failure_when_render_diagnostic_is_stale() {
    let mut shell = GuiShell::load(PathBuf::from("test_dummy.amx"), false);
    shell.set_render_error("preview failed".to_string());
    shell.set_status(
        "Rebuild blocked • parse/load error".to_string(),
        Some("duplicate export".to_string()),
    );

    shell.clear_render_error("Live preview restored".to_string());

    assert!(shell.document_store.history.render_diagnostics.is_empty());
    assert_eq!(shell.preview_store.preview.error.as_deref(), Some("duplicate export"));
    assert_eq!(
        shell.preview_store.preview.status.canonical(),
        "Rebuild blocked • parse/load error"
    );
}

#[test]
fn presentation_mode_clamps_at_pause_point_when_ticking() {
    let mut preview = super::PreviewPaneState::new(
        5.0,
        SceneDimensions {
            width: 1920,
            height: 1080,
        },
    );
    preview.playback.presentation_mode = true;
    preview.playback.pause_points_s = vec![1.0, 2.5];
    preview.playback.is_playing = true;
    preview.playback.current_time_s = 0.8;

    // Tick by 0.4s (overshooting 1.0s to 1.2s)
    preview.playback.tick(std::time::Duration::from_millis(400));

    assert_eq!(preview.playback.current_time_s, 1.0);
    assert!(!preview.playback.is_playing);
    assert!(preview.playback.paused_at_step);
}

#[test]
fn presentation_uses_authored_stops_on_initial_file_open() {
    let dir = super::test_support::TestTempDir::new("presentation-cold-open");
    let path = dir.path().join("talk.amx");
    std::fs::write(
        &path,
        "config { duration: 6 }\n#0s\nbox: Rect\n#1.2s\n#step 1\n#3.4s\n#pause\n#6s\n",
    )
    .unwrap();
    let mut shell = super::GuiShell::load(path, false);

    let playback = &mut shell.preview_store.preview.playback;
    assert_eq!(playback.pause_points_s, [1.2, 3.4]);
    playback.toggle_presentation_mode();
    for expected in [1.2, 3.4] {
        playback.presentation_step_next();
        playback.tick(std::time::Duration::from_secs(4));
        assert_eq!(playback.current_time_s, expected);
        assert!(!playback.is_playing);
    }
    playback.presentation_step_prev();
    assert_eq!(playback.current_time_s, 1.2);
}

#[test]
fn presentation_step_next_and_previous_navigation() {
    let mut preview = super::PreviewPaneState::new(
        5.0,
        SceneDimensions {
            width: 1920,
            height: 1080,
        },
    );
    preview.playback.presentation_mode = true;
    preview.playback.pause_points_s = vec![1.0, 2.5, 4.0];
    preview.playback.current_time_s = 1.0;
    preview.playback.is_playing = false;
    preview.playback.paused_at_step = true;

    // Resumes playback towards next pause point
    preview.playback.presentation_step_next();
    assert!(preview.playback.is_playing);
    assert!(!preview.playback.paused_at_step);

    // If step_next is pressed while playing, jumps to next pause point and pauses
    preview.playback.current_time_s = 1.8;
    preview.playback.presentation_step_next();
    assert_eq!(preview.playback.current_time_s, 2.5);
    assert!(!preview.playback.is_playing);
    assert!(preview.playback.paused_at_step);

    // Step previous jumps back to 1.0s
    preview.playback.presentation_step_prev();
    assert_eq!(preview.playback.current_time_s, 1.0);
    assert!(!preview.playback.is_playing);

    // Step previous from 1.0s jumps back to 0.0s
    preview.playback.presentation_step_prev();
    assert_eq!(preview.playback.current_time_s, 0.0);
}

#[test]
fn presentation_mode_shortcuts_registered() {
    use crate::app::keyboard::{KeyboardAction, ShortcutRegistry};
    let registry = ShortcutRegistry::new();
    assert!(registry.shortcut_for(&KeyboardAction::TogglePresentationMode).is_some());
    assert!(registry.shortcut_for(&KeyboardAction::StepNext).is_some());
    assert!(registry.shortcut_for(&KeyboardAction::StepPrevious).is_some());
}

#[test]
fn rebuild_command_submits_to_background_worker() {
    let mut shell = GuiShell::load(PathBuf::from("test_dummy.amx"), false);
    shell.preview_store.pending_rebuild_at = Some(std::time::Instant::now());

    let effects = shell.handle_command(crate::app::commands::Command::Rebuild);

    assert!(effects.is_empty());
    assert!(
        shell.preview_store.pending_rebuild_at.is_none(),
        "manual rebuild must consume the debounce timer"
    );
    assert!(
        shell.preview_store.in_flight_rebuild.is_some(),
        "manual rebuild must be submitted to the worker"
    );
    assert_eq!(shell.preview_store.preview.status.canonical(), "Building timeline…");
}

#[test]
fn frame_navigation_lands_on_the_export_grid_in_both_directions() {
    let mut preview = super::PreviewPaneState::new(
        10.0,
        SceneDimensions {
            width: 64,
            height: 64,
        },
    );
    let playback = &mut preview.playback;
    for _ in 0..201 {
        playback.frame_step_forward(25.0);
    }
    assert_eq!(playback.current_time_s(), 8.04);
    playback.frame_step_backward(25.0);
    assert_eq!(playback.current_time_s(), 8.0);
    playback.scrub_to(1.88_f64.next_down());
    playback.frame_step_forward(25.0);
    assert_eq!(playback.current_time_s(), 1.88);
    playback.scrub_to(1.88_f64.next_up());
    playback.frame_step_backward(25.0);
    assert_eq!(playback.current_time_s(), 1.88);
}

#[test]
fn composition_keyframe_commands_keep_adjacent_millisecond_cues() {
    use crate::app::{commands::Command, document::timeline_keyframe_times_s};

    for (start, first, second, last) in [(2, 3.0, 3.001, 3.1), (3, 4.0, 4.001, 4.1)] {
        let source = format!(
            "config {{ canvas_size: (480, 270) }}\n\
             # First\nconfig {{ duration: {start} }}\n#0s\nlead: Rect\n\
             #{start}s\nlet phase = 1\n\
             # Second\nconfig {{ duration: 2 }}\n#0s\nbase: Rect\nlet phase = 0\n\
             #1s\nlet phase = 1\n#1001ms\nlet phase = 2\n#1100ms\nlet phase = 3\n",
        );
        let dir = crate::app::test_support::TestTempDir::new("adjacent-composition-keyframes");
        let path = dir.path().join("cues.amx");
        std::fs::write(&path, source).unwrap();
        let mut shell = GuiShell::load(path, false);
        let composition = shell.document_store.source.document.composition.as_ref().unwrap();
        let boundary = f64::from(start);
        assert!(composition.scenes["First"].timeline.keyframe_times_s().contains(&boundary));
        assert!(composition.scenes["Second"].timeline.keyframe_times_s().contains(&0.0));
        // Two scenes share the exact cut time, but the two later cues are distinct.
        let times = timeline_keyframe_times_s(None, Some(composition));
        assert_eq!(times.iter().filter(|&&t| t == boundary).count(), 1, "{times:?}");
        for command in [Command::ScrubTo(boundary), Command::FrameStepForward] {
            shell.handle_command(Command::ScrubTo(boundary - 0.001));
            shell.ui_store.selection.selected_keyframes.push(
                crate::app::document::timeline_diff::KeyframeId {
                    scene: Some("First".into()),
                    actor: "lead".into(),
                    property: "opacity".into(),
                    time_ms: 0,
                },
            );
            shell.handle_command(command);
            assert_eq!(shell.preview_store.preview.playback.current_time_s(), boundary);
            assert_eq!(
                shell.document_store.source.document.active_scene.as_deref(),
                Some("Second")
            );
            assert!(shell.ui_store.selection.selected_keyframes.is_empty());
        }

        for (command, expected) in [
            (Command::NextKeyframe, first),
            (Command::NextKeyframe, second),
            (Command::NextKeyframe, last),
            (Command::PrevKeyframe, second),
            (Command::PrevKeyframe, first),
            (Command::PrevKeyframe, boundary),
        ] {
            shell.handle_command(command);
            assert_eq!(shell.preview_store.preview.playback.current_time_s(), expected);
        }
    }
}

fn collect_shape_text(shape: &egui::Shape, out: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
        egui::Shape::Vec(shapes) => {
            for child in shapes {
                collect_shape_text(child, out);
            }
        },
        _ => {},
    }
}

#[test]
fn resolve_cli_path_normalizes_existing_and_missing_relative_paths() {
    use crate::app::shell::update::resolve_cli_path;

    let cwd = std::env::current_dir().unwrap();
    let dir = crate::app::test_support::TestTempDir::new("resolve-cli-path");
    let existing = dir.path().join("sub").join("scene.amx");
    std::fs::create_dir_all(existing.parent().unwrap()).unwrap();
    std::fs::write(&existing, "#0s\nbox: Rect\n").unwrap();

    let rel_existing = existing.strip_prefix(&cwd).unwrap_or(&existing);
    let dotted_existing = rel_existing
        .parent()
        .unwrap()
        .join("..")
        .join("sub")
        .join(".")
        .join("scene.amx");
    assert_eq!(resolve_cli_path(dotted_existing), std::fs::canonicalize(&existing).unwrap());

    let missing_rel = PathBuf::from("nonexistent_dir/../missing_cli_scene.amx");
    let resolved_missing = resolve_cli_path(missing_rel);
    assert!(resolved_missing.is_absolute(), "{resolved_missing:?}");
    assert!(
        !resolved_missing.to_string_lossy().contains(".."),
        "expected cleaned path without `..`, got {resolved_missing:?}"
    );
    assert_eq!(
        resolved_missing.file_name().and_then(|n| n.to_str()),
        Some("missing_cli_scene.amx")
    );
}

#[test]
fn missing_cli_file_opens_welcome_with_error_toast_and_preserves_app_state() {
    use crate::app::persistence::{load_app_state_at, save_app_state_at};
    use crate::app::shell::update::{InitialLoadSource, resolve_cli_path};

    let dir = crate::app::test_support::TestTempDir::new("missing-cli-welcome");
    let app_state_path = dir.path().join("app_state.ron");
    let persisted_recent = dir.path().join("previous_scene.amx");
    std::fs::write(&persisted_recent, "#0s\nbox: Rect\n").unwrap();
    save_app_state_at(&app_state_path, &persisted_recent);

    let missing_rel = PathBuf::from("examples/../definitely_missing_cli_scene_404.amx");
    let expected_resolved = resolve_cli_path(missing_rel.clone());
    let mut shell = GuiShell::load_with_source(InitialLoadSource::Cli(missing_rel));

    assert!(shell.ui_store.view.welcome_open);
    assert!(shell.ui_store.view.preserve_app_state_on_exit);
    let status = shell.preview_store.preview.status.display(shell.ui_store.view.language);
    assert!(
        status.contains("definitely_missing_cli_scene_404.amx"),
        "unexpected status: {status}"
    );

    // Exiting while still on the welcome screen caused by a bad CLI argument must
    // preserve the user's persisted app state instead of clearing `recent_file`.
    shell.persist_app_state_on_exit_at(&app_state_path);
    assert_eq!(load_app_state_at(&app_state_path), Some(persisted_recent));

    // Render a welcome frame and confirm the error toast containing the resolved
    // path is shown visibly on screen.
    let ctx = egui::Context::default();
    crate::fonts::install_fonts(&ctx);
    let theme =
        crate::app::design_tokens::workbench_theme(shell.ui_store.view.app_theme, Some(true));
    eparts::HostSetup::new(
        theme,
        true,
        shell.ui_store.view.density,
        eparts::MotionPreference::Full,
    )
    .apply(&ctx);
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        },
        |ui| shell.ui(ui, None),
    );
    output.textures_delta.clear();
    let mut rendered = Vec::new();
    for clipped in &output.shapes {
        collect_shape_text(&clipped.shape, &mut rendered);
    }
    let expected_str = expected_resolved.display().to_string();
    assert!(
        rendered.iter().any(|text| text.contains(&expected_str)),
        "expected visible welcome error toast containing `{expected_str}`, got rendered texts: {rendered:?}"
    );
}

#[test]
fn opening_a_scene_with_build_error_falls_back_to_write_mode() {
    use crate::app::persistence::pane_visible;
    use crate::app::shell::update::InitialLoadSource;

    let dir = crate::app::test_support::TestTempDir::new("write-fallback-open");
    let broken = dir.path().join("broken.amx");
    std::fs::write(&broken, "#0s\nbox: Rect, color: ???\n").unwrap();

    let shell = GuiShell::load_with_source(InitialLoadSource::Cli(broken));
    assert!(!shell.ui_store.view.welcome_open);
    assert!(shell.preview_store.preview.error.is_some());
    assert_eq!(shell.ui_store.view.layout_preset, LayoutPreset::Code);
    assert!(pane_visible(&shell.ui_store.view.tree, WorkspaceTab::Code));
}

#[test]
fn rebuild_failure_in_review_mode_falls_back_to_write_mode() {
    use crate::app::handlers::{file::rebuild_failed, ui::handle_apply_layout};
    use crate::app::persistence::pane_visible;

    let dir = crate::app::test_support::TestTempDir::new("write-fallback-rebuild");
    let valid = dir.path().join("scene.amx");
    std::fs::write(&valid, "#0s\nbox: Rect\n").unwrap();

    let mut shell = GuiShell::load(valid, false);
    handle_apply_layout(&mut shell.ui_store, LayoutPreset::Animate);
    assert_eq!(shell.ui_store.view.layout_preset, LayoutPreset::Animate);
    assert!(!pane_visible(&shell.ui_store.view.tree, WorkspaceTab::Code));

    let _ = rebuild_failed(
        &mut shell.document_store,
        &mut shell.preview_store,
        &mut shell.ui_store,
        "syntax error",
    );
    assert_eq!(shell.ui_store.view.layout_preset, LayoutPreset::Code);
    assert!(pane_visible(&shell.ui_store.view.tree, WorkspaceTab::Code));
    assert!(
        shell.preview_store.preview.status.canonical().is_empty(),
        "live rebuild failures should not duplicate status-bar copy alongside workbench_status_ui"
    );
    assert!(
        shell.ui_store.toasts.is_empty(),
        "live rebuild failures should not push error toasts"
    );
}
