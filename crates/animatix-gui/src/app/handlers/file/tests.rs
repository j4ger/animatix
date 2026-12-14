use super::*;
use crate::app::document::rebuild::RebuildToken;
use crate::app::document::version::SourceHash;
use crate::app::test_support::{
    TestTempDir, make_document_store, preview_store, rebuild_stores, ui_store,
};
use crate::editor::EditorBuffer;

#[test]
fn changed_canvas_reframes_without_resetting_review_time() {
    let path = PathBuf::from("review.amx");
    let mut document = DocumentSession::from_source(
        path.clone(),
        "config { canvas_size: (800, 500), duration: 7 }\n#0s\nbox: Rect".into(),
    )
    .unwrap();
    document.rebuild().unwrap();
    let editor = EditorBuffer::new(&path, document.source_text.clone());
    let store = DocumentStore::new(document, editor);
    let mut preview = preview_store(
        7.0,
        animatix::timeline::SceneDimensions {
            width: 1920,
            height: 1080,
        },
    );
    preview.preview.playback.current_time_s = 2.0;
    sync_preview_from_document(&store, &mut preview, "Ready".into(), false, false);
    assert_eq!(preview.preview.viewport.preview_pan, egui::vec2(400.0, 250.0));
    assert!(preview.preview.fit_zoom_requested);
    assert_eq!(preview.preview.playback.current_time_s, 2.0);
}

#[test]
fn save_document_reports_error_without_clearing_dirty() {
    let dir = TestTempDir::new("save-failure");
    let target = dir.path().join("scene.amx");
    std::fs::create_dir_all(&target).unwrap();

    let document = DocumentSession::from_source(target.clone(), "#0s\n".to_string()).unwrap();
    let editor = EditorBuffer::new(&target, document.source_text.clone());
    let mut store = DocumentStore::new(document, editor);
    store.source.document.is_dirty = true;

    assert!(save_document(&mut store).is_err());
    assert!(store.source.document.is_dirty);
}

#[test]
fn save_as_failure_preserves_document_path_and_dirty_state() {
    let dir = TestTempDir::new("save-as-failure");
    let dir_path = dir.path();
    let original = dir_path.join("scene.amx");
    let source = "#0s\nbox: Rect, size: (100, 100)\n";
    std::fs::write(&original, source).unwrap();

    let history = crate::app::narration_takes::seed_history_for_save_as_test(&original);
    let original_history = std::fs::read(&history).unwrap();
    let document = DocumentSession::from_source(original.clone(), source.to_string()).unwrap();
    let editor = EditorBuffer::new(&original, document.source_text.clone());
    let mut store = DocumentStore::new(document, editor);
    store.source.document.is_dirty = true;

    let mut workspace_store = WorkspaceStore::new(
        dir_path.to_path_buf(),
        HashSet::from([dir_path.to_path_buf()]),
        dir_path.join("workspace.ron"),
        None,
        None,
    );
    let mut preview_store = preview_store(1.0, store.source.document.scene_dimensions);

    // A directory at the target path makes `save_to_disk` fail after the
    // document path has already been switched to the target.
    let target = dir_path.join("blocked.amx");
    std::fs::create_dir_all(&target).unwrap();

    let before_epoch = store.source.epoch();
    let effects =
        handle_save_as(&mut store, &mut workspace_store, &mut preview_store, target.clone());

    assert_eq!(store.source.file_path(), original.as_path());
    assert_eq!(store.source.editor.document_path(), original.as_path());
    assert!(store.source.is_dirty());
    assert_eq!(store.source.epoch(), before_epoch);
    assert!(preview_store.pending_rebuild_at.is_none());
    assert_eq!(std::fs::read(history).unwrap(), original_history);
    assert!(!target.with_extension("amxn").exists());
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Notice(ToastLevel::Error, message)
                if message.canonical().starts_with("Save As failed")
                    && message.display(crate::app::i18n::Language::SimplifiedChinese)
                        .starts_with("另存为失败")
        )),
        "expected a localized Save As failure, got {effects:?}"
    );

    let fork = dir_path.join("fork.amx");
    let _ = handle_save_as(&mut store, &mut workspace_store, &mut preview_store, fork.clone());
    assert_eq!(store.source.file_path(), fork.as_path());
    assert_eq!(store.source.editor.document_path(), fork.as_path());
    assert!(!store.source.is_dirty());
    assert_eq!(std::fs::read_to_string(&fork).unwrap(), source);
    assert!(fork.with_extension("amxn").is_file());
}

#[test]
fn rebuild_preserves_playhead_selection_and_scene_when_possible() {
    let mut document_store = make_document_store(
        "# Intro\n#0s\nbox: Rect, size: (100, 100)\n#2s\nbox.color = red\n",
    );
    let mut preview_store = preview_store(5.0, document_store.source.document.scene_dimensions);
    let mut ui_store = ui_store();

    preview_store.preview.playback.current_time_s = 1.5;
    document_store.source.document.active_scene = Some("Intro".to_string());
    ui_store.selection.selected_actors.pick(
        crate::app::preview::actor_selection::ActorTarget::new(Some("Intro"), "box"),
        true,
    );

    let effects = rebuild_stores(&mut document_store, &mut preview_store, &mut ui_store);

    assert_eq!(preview_store.preview.playback.current_time_s, 1.5);
    assert_eq!(document_store.source.document.active_scene.as_deref(), Some("Intro"));
    assert!(ui_store.selection.selected_actors.contains(Some("Intro"), "box"));
    assert!(effects.is_empty());
}

#[test]
fn rebuild_preserves_playhead_when_unrelated_actor_is_added() {
    let mut document_store =
        make_document_store("#0s\nbox: Rect, size: (100, 100)\n#2s\nbox.color = red\n");
    let mut preview_store = preview_store(5.0, document_store.source.document.scene_dimensions);
    let mut ui_store = ui_store();
    preview_store.preview.playback.current_time_s = 1.5;
    ui_store
        .selection
        .selected_actors
        .pick(crate::app::preview::actor_selection::ActorTarget::new(None, "box"), true);

    document_store.replace_text(
        "#0s\nbox: Rect, size: (100, 100)\ncircle: Ellipse, radius_x: 20, radius_y: 20\n#2s\nbox.color = red\n"
            .to_string(),
    );

    rebuild_stores(&mut document_store, &mut preview_store, &mut ui_store);

    assert_eq!(preview_store.preview.playback.current_time_s, 1.5);
    assert!(ui_store.selection.selected_actors.contains(None, "box"));
}

#[test]
fn rebuild_moves_playhead_to_nearest_keyframe_when_duration_shrinks() {
    let mut document_store =
        make_document_store("#0s\nbox: Rect, size: (100, 100)\n#2s\nbox.color = red\n");
    let mut preview_store = preview_store(5.0, document_store.source.document.scene_dimensions);
    let mut ui_store = ui_store();
    preview_store.preview.playback.current_time_s = 3.5;

    document_store.replace_text("#0s\nbox: Rect, size: (100, 100)\n".to_string());

    rebuild_stores(&mut document_store, &mut preview_store, &mut ui_store);

    assert_eq!(preview_store.preview.playback.current_time_s, 0.0);
}

#[test]
fn rebuild_drops_selection_and_removed_scene_with_status() {
    let mut document_store = make_document_store(
        "# Intro\n#0s\ntitle: Text, text: \"Hi\"\n# Diagram\n#0s\ngraph: Rect, size: (100, 100)\n",
    );
    let mut preview_store = preview_store(5.0, document_store.source.document.scene_dimensions);
    let mut ui_store = ui_store();
    preview_store.preview.playback.current_time_s = 3.5;
    document_store.source.document.active_scene = Some("Diagram".to_string());
    ui_store.selection.selected_actors.pick(
        crate::app::preview::actor_selection::ActorTarget::new(Some("Diagram"), "graph"),
        true,
    );
    ui_store.selection.selected_keyframes.push(KeyframeId {
        scene: Some("Diagram".to_string()),
        actor: "graph".to_string(),
        property: "size".to_string(),
        time_ms: 0,
    });

    document_store.replace_text("# Intro\n#0s\ntitle: Text, text: \"Hi\"\n".to_string());

    let effects = rebuild_stores(&mut document_store, &mut preview_store, &mut ui_store);

    assert!(!ui_store.selection.selected_actors.contains(Some("Diagram"), "graph"));
    assert!(ui_store.selection.selected_keyframes.is_empty());
    assert_eq!(
        preview_store.preview.status.canonical(),
        "Built timeline • 0.10s total duration • scene 'Diagram' removed • removed Diagram / graph"
    );
    assert!(effects.is_empty());
}

#[test]
fn stale_rebuilds_leave_the_current_preview_and_finish_only_the_matching_request() {
    let mut document_store = make_document_store("#0s\nbox: Rect, size: (100, 100)\n");
    let stale_epoch = document_store.source.epoch();
    document_store.source.source_epoch = stale_epoch.next();
    let mut preview_store = preview_store(1.0, document_store.source.document.scene_dimensions);
    let mut ui_store = ui_store();

    let current = RebuildToken(99);
    preview_store.in_flight_rebuild = Some(current);
    for (token, source_epoch) in [
        (RebuildToken(98), document_store.source.epoch()),
        (current, stale_epoch),
    ] {
        let response = RebuildResponse {
            token,
            source_epoch,
            source_hash: SourceHash(0),
            build_sources: None,
            result: Err(crate::app::document::rebuild_output::RebuildFailure {
                error: "stale build".into(),
                diagnostics: Vec::new(),
                partial_source_index: None,
            }),
            elapsed_ms: 1.0,
        };
        let effects = handle_rebuild_response(
            &mut document_store,
            &mut preview_store,
            &mut ui_store,
            response,
        );
        assert!(effects.is_empty());
        assert!(preview_store.preview.error.is_none());
        assert_eq!(preview_store.in_flight_rebuild, (token != current).then_some(current));
    }
    assert!(!preview_store.has_pending_rebuild());
}
