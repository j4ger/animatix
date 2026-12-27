use crate::app::commands::{Effect, UndoEntry};
use crate::app::stores::{DocumentStore, ExportStore, PreviewStore, UiStore};
use eparts::widget::toast::Toast;

/// Toggle the Inspector: dock on the right in wide layouts and open as a
/// temporary detail drawer in compact mode.
pub fn handle_show_inspector(ui_store: &mut UiStore) -> Vec<Effect> {
    use crate::app::{panels::CompactDrawer, persistence};
    let view = &mut ui_store.view;
    if !view.compact {
        if persistence::detail_visible(&view.tree) {
            persistence::set_detail_visible(&mut view.tree, false);
        } else {
            persistence::show_inspector(&mut view.tree);
        }
        if view.compact_drawer == Some(CompactDrawer::Detail) {
            view.compact_drawer = None;
        }
    } else if view.compact_drawer == Some(CompactDrawer::Detail) {
        view.compact_drawer = None;
        if let Some(restore) = view.compact_restore.as_mut() {
            restore.detail_visible = false;
        }
    } else {
        view.compact_drawer = Some(CompactDrawer::Detail);
    }
    vec![]
}

pub(crate) fn handle_inspect_selection(ui_store: &mut UiStore) -> Vec<Effect> {
    use crate::app::{panels::CompactDrawer, persistence};
    let view = &mut ui_store.view;
    if !view.compact {
        if !persistence::detail_visible(&view.tree) {
            persistence::show_inspector(&mut view.tree);
        }
        if view.compact_drawer == Some(CompactDrawer::Detail) {
            view.compact_drawer = None;
        }
    } else {
        view.compact_drawer = Some(CompactDrawer::Detail);
    }
    vec![]
}

pub(crate) fn handle_reveal_selection_in_outline(ui_store: &mut UiStore) -> Vec<Effect> {
    use crate::app::{
        panels::{CompactDrawer, SidebarTab},
        persistence,
    };
    if let Some(target) = ui_store.selection.selected_actors.primary() {
        ui_store.selection.outline_reveal = Some(crate::app::panels::sidebar::OutlineReveal {
            target: target.clone(),
            needs_scroll: true,
        });
        ui_store.sidebar_tab = SidebarTab::Outline;
        if ui_store.view.compact {
            ui_store.view.compact_drawer = Some(CompactDrawer::Sidebar);
        } else {
            persistence::show_sidebar(&mut ui_store.view.tree);
        }
    }
    vec![]
}

pub fn handle_show_code(ui_store: &mut UiStore) -> Vec<Effect> {
    use crate::app::LayoutPreset;
    let next = match ui_store.view.layout_preset {
        LayoutPreset::Code => LayoutPreset::Animate,
        LayoutPreset::Animate => LayoutPreset::Code,
    };
    handle_apply_layout(ui_store, next)
}

pub fn handle_show_curves(ui_store: &mut UiStore) -> Vec<Effect> {
    crate::app::persistence::toggle_curve_comparison(&mut ui_store.view.tree);
    vec![]
}

pub fn handle_show_storyboard(ui_store: &mut UiStore) -> Vec<Effect> {
    crate::app::persistence::toggle_storyboard_comparison(&mut ui_store.view.tree);
    vec![]
}

pub fn handle_show_timeline(ui_store: &mut UiStore) -> Vec<Effect> {
    crate::app::persistence::show_timeline(&mut ui_store.view.tree);
    vec![]
}

/// Idempotently reveal and activate a named workspace tab or layout preset.
pub fn handle_focus_tab(ui_store: &mut UiStore, tab: crate::app::commands::DemoTab) -> Vec<Effect> {
    use crate::app::commands::DemoTab;
    ui_store.view.settings_open = false;
    match tab {
        DemoTab::Inspector => handle_inspect_selection(ui_store),
        DemoTab::Code => handle_apply_layout(ui_store, crate::app::LayoutPreset::Code),
        DemoTab::Curves => {
            crate::app::persistence::show_curve_comparison(&mut ui_store.view.tree);
            vec![]
        },
        DemoTab::Storyboard => {
            crate::app::persistence::show_storyboard_comparison(&mut ui_store.view.tree);
            vec![]
        },
        DemoTab::Timeline => handle_show_timeline(ui_store),
        DemoTab::Animate => handle_apply_layout(ui_store, crate::app::LayoutPreset::Animate),
    }
}

/// Apply a named layout preset to the current tree.
pub fn handle_apply_layout(
    ui_store: &mut UiStore,
    preset: crate::app::LayoutPreset,
) -> Vec<Effect> {
    let (w, h) = ui_store.view.layout_size;
    if !crate::app::persistence::apply_layout_preset(&mut ui_store.view.tree, preset, w, h) {
        ui_store.view.tree = crate::app::persistence::build_tree_for(preset, w, h);
    }
    // In compact mode, keep the detail dock in its drawer. Capture the new
    // preset before reshaping so widening restores it rather than the old layout.
    if ui_store.view.compact {
        let mut restore = crate::app::persistence::capture_compact_restore(&ui_store.view.tree);
        if let Some(prior) = ui_store.view.compact_restore {
            restore.detail_visible = prior.detail_visible;
        }
        ui_store.view.compact_restore = Some(restore);
        crate::app::persistence::apply_compact_entry(&mut ui_store.view.tree);
    }
    ui_store.view.layout_preset = preset;
    ui_store.view.preview_fullscreen = false;
    vec![]
}

/// Ensure the Write (`LayoutPreset::Code`) workspace layout is active so the
/// source editor stays visible and usable when a scene fails to build.
pub(crate) fn fallback_to_write_mode_on_build_error(ui_store: &mut UiStore) {
    if ui_store.view.layout_preset != crate::app::LayoutPreset::Code
        || !crate::app::persistence::pane_visible(
            &ui_store.view.tree,
            crate::app::WorkspaceTab::Code,
        )
    {
        handle_apply_layout(ui_store, crate::app::LayoutPreset::Code);
    }
    if ui_store.view.compact_drawer == Some(crate::app::panels::CompactDrawer::Detail) {
        ui_store.view.compact_drawer = None;
    }
}

/// Rebuild the default Animate layout.
pub fn handle_reset_layout(ui_store: &mut UiStore) -> Vec<Effect> {
    let (w, h) = ui_store.view.layout_size;
    ui_store.view.tree =
        crate::app::persistence::build_tree_for(crate::app::LayoutPreset::Animate, w, h);
    if ui_store.view.compact {
        // Widening must restore the default layout after a reset.
        ui_store.view.compact_restore =
            Some(crate::app::persistence::capture_compact_restore(&ui_store.view.tree));
        crate::app::persistence::apply_compact_entry(&mut ui_store.view.tree);
    }
    ui_store.view.layout_preset = crate::app::LayoutPreset::Animate;
    ui_store.view.preview_fullscreen = false;
    ui_store.view.compact_drawer = None;
    vec![]
}

pub fn handle_open_export_dialog(
    export_store: &mut ExportStore,
    document_store: &DocumentStore,
) -> Vec<Effect> {
    use crate::app::shell::export_dialog::ExportStatus;
    if matches!(
        export_store.export_status,
        ExportStatus::Complete { .. } | ExportStatus::Failed(_) | ExportStatus::Cancelled
    ) {
        export_store.export_status = ExportStatus::Idle;
        export_store.export_start_time = None;
        export_store.export_warnings.clear();
    }
    export_store.export_dialog_open = true;
    let state = &mut export_store.export_state;
    if state.follow_canvas {
        let canvas = document_store.source.document.scene_dimensions;
        state.width = canvas.width;
        state.height = canvas.height;
    }
    if export_store.export_state.output_path.is_empty() {
        let path = crate::app::shell::export_dialog::suggest_export_filename_for(
            &document_store.source.document.file_path,
            export_store.export_state.format,
        );
        export_store.export_state.output_path = path.to_string_lossy().to_string();
    }
    vec![]
}

pub fn handle_undo(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
) -> Vec<Effect> {
    if document_store.history.undo_stack.is_empty() {
        ui_store.toasts.push(Toast::info(
            crate::app::i18n::StatusText::message("gui-status-no-undo", [])
                .display(ui_store.view.language)
                .into_owned(),
        ));
        return vec![];
    }
    if let Some(entry) = document_store.history.undo_stack.pop_back() {
        let ui_after = ui_store.snapshot_with_preview(preview_store);
        document_store.history.redo_stack.push_back(UndoEntry::new(
            entry.command.clone(),
            entry.source_before.clone(),
            document_store.source.text().to_string(),
            entry.ui_before.clone(),
            ui_after.clone(),
        ));
        // Restore source via SourceStore to update epoch and invalidate caches.
        document_store.replace_text_without_snapshot(entry.source_before.clone());
        ui_store.restore_snapshot(entry.ui_before.clone());
        preview_store.preview.playback.restore_snapshot_state(
            entry.ui_before.playhead_time_s,
            entry.ui_before.loop_start_s,
            entry.ui_before.loop_end_s,
        );
        preview_store.preview.timeline_scroll_offset = entry.ui_before.timeline_scroll_offset;
        preview_store.preview_dirty = true;
        preview_store.pending_rebuild_at = Some(
            std::time::Instant::now()
                + std::time::Duration::from_millis(ui_store.rebuild_debounce_ms),
        );
        preview_store.preview.status = crate::app::i18n::StatusText::message(
            "gui-status-undo",
            [("action", entry.label.to_string())],
        );
        ui_store.toasts.push(Toast::info(
            preview_store.preview.status.display(ui_store.view.language).into_owned(),
        ));
    }
    vec![]
}

pub fn handle_redo(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
) -> Vec<Effect> {
    if document_store.history.redo_stack.is_empty() {
        ui_store.toasts.push(Toast::info(
            crate::app::i18n::StatusText::message("gui-status-no-redo", [])
                .display(ui_store.view.language)
                .into_owned(),
        ));
        return vec![];
    }
    if let Some(entry) = document_store.history.redo_stack.pop_back() {
        document_store.history.undo_stack.push_back(UndoEntry::new(
            entry.command.clone(),
            entry.source_before.clone(),
            entry.source_after.clone(),
            entry.ui_before.clone(),
            entry.ui_after.clone(),
        ));
        // Restore source via SourceStore to update epoch and invalidate caches.
        document_store.replace_text_without_snapshot(entry.source_after.clone());
        ui_store.restore_snapshot(entry.ui_after.clone());
        preview_store.preview.playback.restore_snapshot_state(
            entry.ui_after.playhead_time_s,
            entry.ui_after.loop_start_s,
            entry.ui_after.loop_end_s,
        );
        preview_store.preview.timeline_scroll_offset = entry.ui_after.timeline_scroll_offset;
        preview_store.preview_dirty = true;
        preview_store.pending_rebuild_at = Some(
            std::time::Instant::now()
                + std::time::Duration::from_millis(ui_store.rebuild_debounce_ms),
        );
        preview_store.preview.status = crate::app::i18n::StatusText::message(
            "gui-status-redo",
            [("action", entry.label.to_string())],
        );
        ui_store.toasts.push(Toast::info(
            preview_store.preview.status.display(ui_store.view.language).into_owned(),
        ));
    }
    vec![]
}

pub fn handle_scroll_to_line(
    document_store: &mut DocumentStore,
    line: usize,
    column: usize,
) -> Vec<Effect> {
    document_store.source.editor.focus_diagnostic(line, column);
    document_store.source.editor.set_highlighted_line(Some(line));
    vec![]
}

pub fn handle_zoom_to_selection(
    preview_store: &mut PreviewStore,
    ui_store: &UiStore,
    document_store: &DocumentStore,
) -> Vec<Effect> {
    if ui_store.selection.selected_actors.is_empty() {
        preview_store.preview.status =
            crate::app::i18n::StatusText::message("gui-status-zoom-no-selection", []);
        return vec![];
    }

    let selection = &ui_store.selection;
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut has_any = false;

    for (scene, label, rect) in selection.hit_regions.actor_boxes() {
        if selection.selected_actors.contains(scene, label) {
            min_x = min_x.min(rect.x0);
            min_y = min_y.min(rect.y0);
            max_x = max_x.max(rect.x1);
            max_y = max_y.max(rect.y1);
            has_any = true;
        }
    }

    if !has_any
        || !min_x.is_finite()
        || !min_y.is_finite()
        || !max_x.is_finite()
        || !max_y.is_finite()
    {
        preview_store.preview.status =
            crate::app::i18n::StatusText::message("gui-status-zoom-no-spatial-data", []);
        return vec![];
    }

    let bounds_w = (max_x - min_x).max(1.0);
    let bounds_h = (max_y - min_y).max(1.0);
    let scene_w = document_store.source.document.scene_dimensions.width as f64;
    let scene_h = document_store.source.document.scene_dimensions.height as f64;

    // Compute zoom so the selection fills ~80% of the scene viewport.
    // zoom=1.0 means the full scene fits; zoom>1 means zoomed in.
    let zoom_x = scene_w / bounds_w * 0.8;
    let zoom_y = scene_h / bounds_h * 0.8;
    let zoom = (zoom_x.min(zoom_y)).clamp(0.5, 10.0) as f32;

    let center_x = ((min_x + max_x) / 2.0) as f32;
    let center_y = ((min_y + max_y) / 2.0) as f32;

    preview_store.preview.viewport.preview_zoom = zoom;
    preview_store.preview.viewport.preview_pan = egui::Vec2::new(center_x, center_y);
    preview_store.preview.status = crate::app::i18n::StatusText::message(
        "gui-status-zoom-selection",
        [("percent", format!("{:.0}", zoom * 100.0))],
    );
    vec![Effect::Repaint]
}

pub fn handle_zoom_to_all(
    preview_store: &mut PreviewStore,
    document_store: &DocumentStore,
) -> Vec<Effect> {
    let scene_w = document_store.source.document.scene_dimensions.width as f32;
    let scene_h = document_store.source.document.scene_dimensions.height as f32;
    preview_store.preview.viewport.preview_zoom = 1.0;
    preview_store.preview.viewport.preview_pan = egui::Vec2::new(scene_w / 2.0, scene_h / 2.0);
    preview_store.preview.status = crate::app::i18n::StatusText::message("gui-status-zoom-fit", []);
    vec![Effect::Repaint]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{WorkspaceTab, test_support::ui_store};
    use std::path::PathBuf;

    #[test]
    fn curve_comparison_does_not_replace_the_inline_timeline() {
        use crate::app::persistence::pane_visible;
        let mut ui_store = ui_store();
        assert!(ui_store.view.tree.tiles.find_pane(&WorkspaceTab::Curves).is_none());
        handle_show_curves(&mut ui_store);
        assert!(ui_store.view.tree.tiles.find_pane(&WorkspaceTab::Curves).is_some());
        handle_show_curves(&mut ui_store);
        assert!(ui_store.view.tree.tiles.find_pane(&WorkspaceTab::Curves).is_none());
        assert!(pane_visible(&ui_store.view.tree, WorkspaceTab::Timeline));
    }

    #[test]
    fn inspector_overlay_and_source_editor_are_independent() {
        use crate::app::{panels::CompactDrawer, persistence};
        let mut ui_store = ui_store();
        assert!(!ui_store.view.compact);
        handle_show_inspector(&mut ui_store);
        assert!(persistence::detail_visible(&ui_store.view.tree));
        assert!(ui_store.view.compact_drawer.is_none());

        handle_show_code(&mut ui_store);
        assert!(persistence::pane_visible(&ui_store.view.tree, WorkspaceTab::Code));
        assert!(persistence::detail_visible(&ui_store.view.tree));

        handle_show_inspector(&mut ui_store);
        assert!(!persistence::detail_visible(&ui_store.view.tree));
        assert!(ui_store.view.compact_drawer.is_none());

        ui_store.view.compact = true;
        handle_show_inspector(&mut ui_store);
        assert_eq!(ui_store.view.compact_drawer, Some(CompactDrawer::Detail));
        assert!(!persistence::detail_visible(&ui_store.view.tree));
        handle_show_inspector(&mut ui_store);
        assert!(ui_store.view.compact_drawer.is_none());
    }

    #[test]
    fn inspect_selection_docks_when_wide_and_uses_drawer_when_compact() {
        use crate::app::{panels::CompactDrawer, persistence};
        let mut ui_store = ui_store();
        ui_store.view.compact = false;
        ui_store.view.compact_drawer = Some(CompactDrawer::Detail);
        handle_inspect_selection(&mut ui_store);
        assert!(persistence::detail_visible(&ui_store.view.tree));
        assert!(ui_store.view.compact_drawer.is_none());

        ui_store.view.compact = true;
        persistence::set_detail_visible(&mut ui_store.view.tree, false);
        handle_inspect_selection(&mut ui_store);
        assert_eq!(ui_store.view.compact_drawer, Some(CompactDrawer::Detail));
    }

    #[test]
    fn open_export_dialog_resets_terminal_status_and_preserves_running() {
        use crate::app::i18n::StatusText;
        use crate::app::shell::export_dialog::ExportStatus;

        let doc = crate::app::test_support::document_store_empty();
        for status in [
            ExportStatus::Complete {
                path: PathBuf::from("out.mp4"),
            },
            ExportStatus::Failed(StatusText::message("gui-export-build", [])),
            ExportStatus::Cancelled,
        ] {
            let mut export_store = ExportStore::new();
            export_store.export_status = status;
            export_store.export_start_time = Some(std::time::Instant::now());
            export_store.export_warnings.push(StatusText::message("gui-export-build", []));
            handle_open_export_dialog(&mut export_store, &doc);
            assert!(export_store.export_dialog_open);
            assert!(matches!(export_store.export_status, ExportStatus::Idle));
            assert!(export_store.export_start_time.is_none());
            assert!(export_store.export_warnings.is_empty());
        }

        let mut running_store = ExportStore::new();
        running_store.export_status = ExportStatus::Running;
        running_store.export_start_time = Some(std::time::Instant::now());
        handle_open_export_dialog(&mut running_store, &doc);
        assert!(matches!(running_store.export_status, ExportStatus::Running));
        assert!(running_store.export_start_time.is_some());
    }

    #[test]
    fn open_export_dialog_uses_dot_dir_for_bare_relative_filename() {
        let mut doc = crate::app::test_support::document_store_empty();
        doc.source.document.file_path = PathBuf::from("demo.amx");
        let mut export_store = ExportStore::new();
        handle_open_export_dialog(&mut export_store, &doc);
        assert_eq!(export_store.export_state.output_path, "./demo_export.mp4");
    }

    #[test]
    fn redo_preserves_post_edit_state_and_marks_preview_dirty() {
        use crate::app::Command;
        use crate::app::document::UiSnapshot;
        let mut doc = crate::app::test_support::document_store_empty();
        let mut preview = crate::app::test_support::preview_store(
            10.0,
            animatix::timeline::SceneDimensions {
                width: 640,
                height: 360,
            },
        );
        let mut ui = ui_store();

        let before = "#0s\nc: Circle, radius: 10\n".to_string();
        let after = "#0s\nc: Circle, radius: 20\n".to_string();
        doc.replace_text(after.clone());
        preview.preview.playback.current_time_s = 2.5;

        let ui_before = UiSnapshot {
            playhead_time_s: 1.0,
            ..Default::default()
        };
        let ui_after = UiSnapshot {
            playhead_time_s: 2.5,
            ..Default::default()
        };
        doc.history.undo_stack.push_back(UndoEntry::new(
            Command::Undo,
            before.clone(),
            after.clone(),
            ui_before.clone(),
            ui_after.clone(),
        ));

        preview.preview_dirty = false;
        handle_undo(&mut doc, &mut preview, &mut ui);
        assert_eq!(doc.source.text(), before);
        assert_eq!(preview.preview.playback.current_time_s, 1.0);
        assert!(preview.preview_dirty);

        preview.preview_dirty = false;
        handle_redo(&mut doc, &mut preview, &mut ui);
        assert_eq!(doc.source.text(), after);
        assert_eq!(preview.preview.playback.current_time_s, 2.5);
        assert!(preview.preview_dirty);

        let restored = doc.history.undo_stack.back().expect("redo pushes onto undo_stack");
        assert_eq!(restored.source_before, before);
        assert_eq!(restored.source_after, after);
        assert_eq!(restored.ui_after.playhead_time_s, 2.5);
    }

    #[test]
    fn format_source_patch_is_undoable() {
        let mut doc = crate::app::test_support::document_store_empty();
        let unformatted = "#0s\nc:Circle,radius:10\n";
        doc.replace_text(unformatted.to_string());
        let patch = doc
            .source
            .editor
            .format_source_patch(doc.source.epoch())
            .expect("unformatted source should produce a format patch");
        assert_eq!(patch.label(), "Format source");
        assert!(doc.source.editor.format_source());
        assert!(doc.source.editor.format_source_patch(doc.source.epoch()).is_none());
    }
}
