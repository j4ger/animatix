use super::*;
use crate::app::document::rebuild::RebuildToken;
use crate::app::document::version::SourceHash;
use crate::app::test_support::{TestTempDir, preview_store, rebuild_stores, ui_store};
use crate::editor::EditorBuffer;

#[test]
fn save_as_rebuilds_identical_source_from_the_new_directory() {
    let dir = TestTempDir::new("save-as-rebuild");
    let original = dir.path().join("scene.amx");
    let new_dir = dir.path().join("new");
    let target = new_dir.join("scene.amx");
    let source = r#"import "./palette.amx" as theme
#0s
swatch: Rect, size: (30, 20), color: theme::accent
"#;
    std::fs::create_dir_all(&new_dir).unwrap();
    std::fs::write(&original, source).unwrap();
    let palette = dir.path().join("palette.amx");
    let new_palette = new_dir.join("palette.amx");
    std::fs::write(&palette, "pub let accent = (1.0, 0.0, 0.0, 1.0)").unwrap();
    std::fs::write(&new_palette, "pub let accent = (0.0, 0.0, 1.0, 1.0)").unwrap();
    let mut document = DocumentSession::from_source(original.clone(), source.into()).unwrap();
    document.rebuild().unwrap();
    assert_eq!(document.namespaces["theme"].definition_path, palette.canonicalize().unwrap());
    let editor = EditorBuffer::new(&original, source.into());
    let mut store = DocumentStore::new(document, editor);
    store.publish_rebuild_result(true);
    let before = store.source.epoch();

    let mut workspace = WorkspaceStore::new(
        dir.path().to_path_buf(),
        HashSet::new(),
        dir.path().join("workspace.ron"),
        None,
        None,
    );
    let mut preview = preview_store(1.0, store.source.document.scene_dimensions);
    let mut ui = ui_store();
    let mut plugins = DocumentPluginManager::new(original.clone(), dir.path().to_path_buf());
    handle_save_as(&mut store, &mut workspace, &mut preview, &mut plugins, original);
    assert_eq!(store.source.epoch(), before);
    assert!(!store.snapshot_is_stale());
    assert!(!preview.has_pending_rebuild());

    handle_save_as(&mut store, &mut workspace, &mut preview, &mut plugins, target.clone());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), source);
    assert!(!store.source.is_dirty());
    assert_eq!(store.source.epoch(), before.next());
    assert!(store.snapshot_is_stale());
    assert!(store.last_good_snapshot().is_some());
    assert!(preview.pending_rebuild_at.is_some());
    let stale_response = RebuildResponse {
        token: RebuildToken(1),
        source_epoch: before,
        source_hash: SourceHash(0),
        plugin_epoch: store.source.document.plugin_epoch,
        build_sources: None,
        result: Err(crate::app::document::rebuild_output::RebuildFailure {
            error: "old path".into(),
            diagnostics: Vec::new(),
            partial_source_index: None,
            transcript_paths: Default::default(),
        }),
        elapsed_ms: 1.0,
    };
    preview.in_flight_rebuild = Some(stale_response.token);
    handle_rebuild_response(&mut store, &mut preview, &mut ui, stale_response);
    assert!(store.snapshot_is_stale());
    assert!(store.source.document.last_rebuild_error.is_none());
    rebuild_stores(&mut store, &mut preview, &mut ui);
    assert_eq!(
        store.source.document.namespaces["theme"].definition_path,
        new_palette.canonicalize().unwrap()
    );
    assert!(!store.snapshot_is_stale());
    assert!(!preview.has_pending_rebuild());
}
