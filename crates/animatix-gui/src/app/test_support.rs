//! Store fixtures shared by every in-crate GUI test module.

use std::collections::HashSet;
use std::path::PathBuf;

use animatix::timeline::SceneDimensions;

use crate::app::PreviewPaneState;
use crate::app::commands::{ActionQueue, Effect};
use crate::app::document::DocumentSession;
use crate::app::document::rebuild::RebuildWorker;
use crate::app::handlers::file::{handle_rebuild_response, handle_rebuild_submit};
use crate::app::persistence::default_tree;
use crate::app::preview::actor_selection::ActorSelection;
use crate::app::preview::context::PreviewContext;
use crate::app::preview::performance::PerformanceMetrics;
use crate::app::preview::selection::SelectionState;
use crate::app::stores::{DocumentStore, PreviewStore, UiStore, WorkspaceStore};
use crate::editor::EditorBuffer;

/// A unique test directory removed when its fixture drops.
pub(crate) struct TestTempDir(tempfile::TempDir);

impl TestTempDir {
    pub(crate) fn new(label: &str) -> Self {
        Self(
            tempfile::Builder::new()
                .prefix(&format!("animatix-gui-{label}-"))
                .tempdir()
                .expect("create GUI test temp dir"),
        )
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        self.0.path()
    }
}

/// A `DocumentStore` over a placeholder source that does not parse.
///
/// Use this when the test only needs the store's plumbing (history, snapshots)
/// and never reads a timeline.
pub(crate) fn document_store_empty() -> DocumentStore {
    let path = PathBuf::from("test.amx");
    let document = DocumentSession::from_error(path.clone());
    let editor = EditorBuffer::new(&path, document.source_text.clone());
    DocumentStore::new(document, editor)
}

/// A `DocumentStore` over an in-memory source that must parse and rebuild.
///
/// No temp files: `from_source` + `rebuild` produces the same parsed AST and
/// timeline the disk-loading path builds.
pub(crate) fn make_document_store(source: &str) -> DocumentStore {
    let path = PathBuf::from("test.amx");
    let mut document =
        DocumentSession::from_source(path.clone(), source.to_string()).expect("valid source");
    document.rebuild().expect("valid source should rebuild");
    let editor = EditorBuffer::new(&path, document.source_text.clone());
    DocumentStore::new(document, editor)
}

/// A loaded document plus the guard that owns its on-disk fixture.
///
/// Some tests need a session that came through `DocumentSession::load` (a real
/// `file_path`, workspace resolution, asset base dirs). The returned guard
/// keeps that file alive until the test releases the fixture.
pub(crate) fn document_store_loaded(source: &str) -> (TestTempDir, DocumentStore) {
    let dir = TestTempDir::new("document-loaded");
    let path = dir.path().join("test.amx");
    std::fs::write(&path, source).expect("write test source");
    let document = DocumentSession::load(path).expect("load parsed document");
    let editor = EditorBuffer::new(&document.file_path, document.source_text.clone());
    (dir, DocumentStore::new(document, editor))
}

/// A preview store over the given duration and scene dimensions.
pub(crate) fn preview_store(duration_s: f64, dimensions: SceneDimensions) -> PreviewStore {
    PreviewStore::new(PreviewPaneState::new(duration_s, dimensions))
}

pub(crate) struct PreviewFixture {
    commands: ActionQueue,
    selection: SelectionState,
    actors: ActorSelection,
    hit_regions: animatix_render::transition::PreviewHitRegions,
    performance: PerformanceMetrics,
}

impl PreviewFixture {
    pub(crate) fn new() -> Self {
        Self {
            commands: ActionQueue::default(),
            selection: SelectionState::default(),
            actors: ActorSelection::default(),
            hit_regions: Default::default(),
            performance: PerformanceMetrics::new(),
        }
    }

    pub(crate) fn context<'a>(
        &'a mut self,
        preview: &'a mut PreviewPaneState,
    ) -> PreviewContext<'a> {
        PreviewContext {
            scene_dimensions: preview.dimensions,
            preview,
            preview_texture_id: None,
            commands: &mut self.commands,
            selection: &mut self.selection,
            selected_actors: &mut self.actors,
            hit_regions: &self.hit_regions,
            timeline: None,
            composition: None,
            active_scene: None,
            performance_metrics: &mut self.performance,
            debug_layout: false,
            preview_fullscreen: false,
            debug_spacing: false,
            rebuild_in_progress: false,
            has_scene: true,
            source: None,
        }
    }
}

pub(crate) fn rebuild_stores(
    document: &mut DocumentStore,
    preview: &mut PreviewStore,
    ui: &mut UiStore,
) -> Vec<Effect> {
    let mut worker = RebuildWorker::start();
    handle_rebuild_submit(&mut worker, document, preview);
    let response = worker.wait_for_response();
    assert_eq!(preview.in_flight_rebuild, Some(response.token));
    handle_rebuild_response(document, preview, ui, response)
}

/// A UI store seeded with the default panel tree.
pub(crate) fn ui_store() -> UiStore {
    UiStore::new(default_tree())
}

/// A workspace store rooted at a throwaway directory.
pub(crate) fn workspace_store() -> WorkspaceStore {
    WorkspaceStore::new(
        PathBuf::from("/tmp/test"),
        HashSet::new(),
        PathBuf::from(".test_persistence.ron"),
        None,
        None,
    )
}
