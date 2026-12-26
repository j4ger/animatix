//! Lock-free read snapshots and shared concurrency state for the Live Studio Bridge.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use animatix_syntax::diagnostics::DiagnosticSeverity;
use serde_json::{Value, json};

use crate::app::document::session_rebuild::ModifierCache;
use crate::app::document::version::SourceEpoch;
use crate::app::stores::{DocumentStore, PreviewStore, UiStore, WorkspaceStore};
use crate::app::{GuiShell, LayoutPreset};

const MAX_STATE_DIAGNOSTICS: usize = 20;

/// Non-blocking published view of Studio state served directly from `RwLock`
/// without waiting for an `egui` UI frame.
#[derive(Debug, Clone)]
pub(crate) struct PublishedStudioState {
    pub workspace_root: PathBuf,
    pub active_file: PathBuf,
    pub state_json: Value,
}

/// Clonable compile inputs captured from the live Studio session so the bridge
/// worker can run trial compilation off-thread with shared caches.
#[derive(Clone)]
pub(crate) struct CompileSnapshot {
    pub epoch: SourceEpoch,
    pub instance_id: u64,
    pub source_revision: u64,
    pub file_path: PathBuf,
    pub workspace_root: Option<PathBuf>,
    pub source_text: String,
    pub is_dirty: bool,
    pub asset_cache: Option<Arc<animatix::timeline::assets::AssetCache>>,
    pub modifier_caches: Vec<ModifierCache>,
    pub evolve_bake_cache: Arc<animatix::timeline::EvolveBakeCache>,
    pub draft_cues: Vec<animatix::narration::DraftCueTime>,
    pub work_input_overrides: std::collections::BTreeMap<String, animatix::timeline::Value>,
}

/// Shared atomic and `RwLock` state between the UI thread and the bridge worker.
static GLOBAL_NATIVE_MODAL_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Process-wide RAII guard for native `rfd::FileDialog` call sites that do not
/// hold a `&GuiShell` reference.
pub(crate) struct GlobalModalBusyGuard;

impl Drop for GlobalModalBusyGuard {
    fn drop(&mut self) {
        GLOBAL_NATIVE_MODAL_COUNT.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) fn acquire_global_modal_guard() -> GlobalModalBusyGuard {
    GLOBAL_NATIVE_MODAL_COUNT.fetch_add(1, Ordering::AcqRel);
    GlobalModalBusyGuard
}

pub(crate) struct SharedBridgeState {
    pub published: RwLock<PublishedStudioState>,
    pub compile: RwLock<CompileSnapshot>,
    /// Count of active native `rfd::FileDialog` windows guarded by `ModalBusyGuard`.
    pub native_modal_count: AtomicUsize,
    /// True when an in-app blocking dialog (e.g. unsaved changes) is open.
    pub ui_modal_open: AtomicBool,
    /// True when a crash-recovery prompt is awaiting user decision.
    pub recovery_pending: AtomicBool,
    /// Monotonic frame heartbeat counter incremented in `GuiShell::prepare_frame()`.
    pub ui_heartbeat_seq: AtomicU64,
    /// Callback to wake the `eframe` event loop after enqueueing a write.
    repaint: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl SharedBridgeState {
    pub(crate) fn new(
        document_store: &DocumentStore,
        workspace_store: &WorkspaceStore,
        preview_store: &PreviewStore,
        ui_store: &UiStore,
    ) -> Self {
        let published =
            build_published_state(document_store, workspace_store, preview_store, ui_store, false);
        let compile = build_compile_snapshot(document_store);
        Self {
            published: RwLock::new(published),
            compile: RwLock::new(compile),
            native_modal_count: AtomicUsize::new(0),
            ui_modal_open: AtomicBool::new(ui_store.unsaved_changes.is_open),
            recovery_pending: AtomicBool::new(ui_store.recovery_prompt.is_open),
            ui_heartbeat_seq: AtomicU64::new(0),
            repaint: Mutex::new(None),
        }
    }

    pub(crate) fn set_repaint<F: Fn() + Send + Sync + 'static>(&self, cb: F) {
        if let Ok(mut slot) = self.repaint.lock() {
            *slot = Some(Box::new(cb));
        }
    }

    pub(crate) fn request_repaint(&self) {
        if let Ok(slot) = self.repaint.lock()
            && let Some(cb) = slot.as_ref()
        {
            cb();
        }
    }

    pub(crate) fn is_modal_busy(&self) -> bool {
        self.native_modal_count.load(Ordering::Acquire) > 0
            || GLOBAL_NATIVE_MODAL_COUNT.load(Ordering::Acquire) > 0
            || self.ui_modal_open.load(Ordering::Acquire)
    }

    pub(crate) fn is_recovery_pending(&self) -> bool {
        self.recovery_pending.load(Ordering::Acquire)
    }

    pub(crate) fn touch_heartbeat(&self) {
        self.ui_heartbeat_seq.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn heartbeat_seq(&self) -> u64 {
        self.ui_heartbeat_seq.load(Ordering::Acquire)
    }

    pub(crate) fn sync_from_shell(&self, shell: &GuiShell) {
        let ui_modal = shell.ui_store.unsaved_changes.is_open;
        let recovery = shell.recovery_prompt_pending();
        self.ui_modal_open.store(ui_modal, Ordering::Release);
        self.recovery_pending.store(recovery, Ordering::Release);
        let modal_busy = self.native_modal_count.load(Ordering::Acquire) > 0
            || GLOBAL_NATIVE_MODAL_COUNT.load(Ordering::Acquire) > 0
            || ui_modal
            || recovery;

        let published = build_published_state(
            &shell.document_store,
            &shell.workspace_store,
            &shell.preview_store,
            &shell.ui_store,
            modal_busy,
        );
        if let Ok(mut guard) = self.published.write() {
            *guard = published;
        }

        let compile = build_compile_snapshot(&shell.document_store);
        if let Ok(mut guard) = self.compile.write() {
            *guard = compile;
        }
    }
}

fn build_compile_snapshot(document_store: &DocumentStore) -> CompileSnapshot {
    let source = &document_store.source;
    CompileSnapshot {
        epoch: source.epoch(),
        instance_id: source.editor.source_identity().0,
        source_revision: source.editor.source_identity().1,
        file_path: source.file_path().to_path_buf(),
        workspace_root: source.document.workspace_root.clone(),
        source_text: source.text().to_owned(),
        is_dirty: source.is_dirty(),
        asset_cache: if source.media_changed {
            None
        } else {
            source.document.asset_cache()
        },
        modifier_caches: source.document.modifier_caches(),
        evolve_bake_cache: Arc::clone(&source.document.evolve_bake_cache),
        draft_cues: source.editor.draft_narration_cues().to_vec(),
        work_input_overrides: source.document.work_input_overrides.clone(),
    }
}

fn build_published_state(
    document_store: &DocumentStore,
    workspace_store: &WorkspaceStore,
    preview_store: &PreviewStore,
    ui_store: &UiStore,
    modal_busy: bool,
) -> PublishedStudioState {
    let workspace_root = workspace_store.workspace_root.clone();
    let active_file = document_store.source.file_path().to_path_buf();
    let active_rel = active_file
        .strip_prefix(&workspace_root)
        .unwrap_or(&active_file)
        .to_string_lossy()
        .replace('\\', "/");

    let doc = &document_store.source.document;
    let selection = build_selection_json(document_store, ui_store);

    let all_diags = document_store.combined_diagnostics();
    let error_count = all_diags.iter().filter(|d| d.severity == DiagnosticSeverity::Error).count();
    let warning_count =
        all_diags.iter().filter(|d| d.severity == DiagnosticSeverity::Warning).count();
    let diag_items: Vec<Value> = all_diags
        .iter()
        .take(MAX_STATE_DIAGNOSTICS)
        .map(|d| {
            json!({
                "severity": match d.severity {
                    DiagnosticSeverity::Error => "error",
                    DiagnosticSeverity::Warning => "warning",
                    DiagnosticSeverity::Info => "info",
                    DiagnosticSeverity::Hint => "hint",
                },
                "code": d.code.as_str(),
                "line": d.location.line,
                "col": d.location.column,
                "message": d.message,
            })
        })
        .collect();

    let layout_mode = match ui_store.view.layout_preset {
        LayoutPreset::Code => "write",
        LayoutPreset::Animate => "review",
    };

    let state_json = json!({
        "mode": "studio_live",
        "workspace_root": workspace_root.display().to_string(),
        "active_file": active_rel,
        "active_file_abs": active_file.display().to_string(),
        "is_dirty": document_store.source.is_dirty(),
        "epoch": document_store.source.epoch().0,
        "source_revision": document_store.source.editor.source_identity().1,
        "active_scene": doc.active_scene,
        "playhead_t": preview_store.preview.playback.current_time_s(),
        "duration_s": doc.duration_s,
        "layout_mode": layout_mode,
        "selection": selection,
        "diagnostics": {
            "error_count": error_count,
            "warning_count": warning_count,
            "truncated": all_diags.len().saturating_sub(MAX_STATE_DIAGNOSTICS),
            "items": diag_items,
        },
        "modal_busy": modal_busy,
        "recovery_pending": ui_store.recovery_prompt.is_open,
    });

    PublishedStudioState {
        workspace_root,
        active_file,
        state_json,
    }
}

fn build_selection_json(document_store: &DocumentStore, ui_store: &UiStore) -> Vec<Value> {
    let doc = &document_store.source.document;
    let raw_statements = doc.raw_statements.as_deref();
    let source_text = document_store.source.text();

    ui_store
        .selection
        .selected_actors
        .iter()
        .map(|target| {
            let timeline = match (&doc.composition, &target.scene) {
                (Some(comp), Some(scene_name)) => comp.scenes.get(scene_name).map(|s| &s.timeline),
                _ => doc.timeline.as_ref(),
            };
            let entity = timeline.and_then(|tl| tl.world().get_id(&target.label));
            let actor_type = entity.zip(timeline).map(|(id, tl)| tl.world().actor_type(id));
            let runtime_span =
                entity.zip(timeline).and_then(|(id, tl)| tl.world().decl_span(id).copied());

            let decl_span = raw_statements.zip(actor_type).and_then(|(stmts, ty)| {
                crate::app::panels::inspector::source::parsed_declaration(
                    source_text,
                    stmts,
                    target.scene.as_deref(),
                    &target.label,
                    ty,
                    runtime_span.as_ref(),
                )
            });

            match decl_span {
                Some(span) => json!({
                    "scene": target.scene,
                    "label": target.label,
                    "actor_type": actor_type,
                    "decl_line_range": [span.start_line, span.end_line],
                }),
                None => json!({
                    "scene": target.scene,
                    "label": target.label,
                    "actor_type": actor_type,
                    "decl_line_range": Value::Null,
                    "source_note": "generated_or_imported",
                }),
            }
        })
        .collect()
}
