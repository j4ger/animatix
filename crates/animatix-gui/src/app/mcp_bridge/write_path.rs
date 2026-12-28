//! Off-thread Compile-Before-Commit and UI-thread atomic patch adoption for the
//! Live Studio Bridge.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use animatix_mcp::{
    BridgeResponse, PatchHunk, SavePolicy, SelectActorTarget, apply_hunks, normalize_lf,
};
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticSeverity};
use crossbeam_channel::Sender;
use eparts::widget::toast::Toast;
use serde_json::{Value, json};

use super::narration_guard::check_narration_preservation;
use super::snapshot::CompileSnapshot;
use crate::app::GuiShell;
use crate::app::SourceEpoch;
use crate::app::commands::Command;
use crate::app::document::DocumentSession;
use crate::app::document::rebuild_output::RebuildOutput;
use crate::app::document::timeline_diff::{TimelineDiff, TimelineFingerprint};
use crate::app::handlers::file::{
    capture_rebuild_view_state, preserve_rebuild_view_state, save_document,
    sync_preview_from_document,
};
use crate::app::i18n::StatusText;
use crate::app::preview::actor_selection::ActorTarget;
use crate::editor::source_patch::SourcePatch;

/// Command enqueued by the bridge worker for execution at the top of
/// `GuiShell::prepare_frame()`.
pub(crate) enum PendingBridgeCommand {
    CommitEdit {
        expected_epoch: SourceEpoch,
        expected_path: PathBuf,
        expected_instance_id: u64,
        expected_revision: u64,
        patch: Option<SourcePatch>,
        output: Option<Box<RebuildOutput>>,
        build_sources: Option<animatix_syntax::module::DiskSources>,
        source_hash: u64,
        diagnostics: Vec<Diagnostic>,
        ok: bool,
        save_policy: SavePolicy,
        auto_seek: bool,
        hunks_applied: usize,
        reply: Sender<BridgeResponse>,
        canceled: Arc<AtomicBool>,
    },
    SeekPreview {
        time_sec: Option<f64>,
        scene: Option<String>,
        select_actor: Option<SelectActorTarget>,
        reply: Sender<BridgeResponse>,
        canceled: Arc<AtomicBool>,
    },
}

impl PendingBridgeCommand {
    /// Returns true when the waiting RPC caller already timed out.
    pub(crate) fn is_caller_gone(&self) -> bool {
        match self {
            Self::CommitEdit { canceled, .. } | Self::SeekPreview { canceled, .. } => {
                canceled.load(Ordering::Acquire)
            },
        }
    }
}

/// Prepared edit result ready to commit on the UI thread, or an immediate
/// structured error response if pre-validation / trial compilation failed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_patch_edit(
    snap: &CompileSnapshot,
    requested_path: &str,
    hunks: &[PatchHunk],
    allow_diagnostics: bool,
    allow_drop_narration: bool,
    save_policy: SavePolicy,
    auto_seek: bool,
    expected_sha256: Option<&str>,
) -> Result<PreparedEdit, BridgeResponse> {
    if !matches_active_file(snap, requested_path) {
        return Err(BridgeResponse::err(
            "NOT_ACTIVE_FILE",
            "requested path is not the active Studio document",
            None,
        ));
    }
    check_expected_sha256(&snap.source_text, expected_sha256)?;

    let outcome = apply_hunks(&snap.source_text, hunks)
        .map_err(|err| BridgeResponse::err("PATCH_FAILED", err.to_string(), None))?;

    prepare_candidate_source(
        snap,
        outcome.patched,
        outcome.replacements,
        format!("MCP apply_patch ({} hunks)", hunks.len()),
        allow_diagnostics,
        allow_drop_narration,
        save_policy,
        auto_seek,
    )
}

/// Prepared full-scene replacement ready to commit on the UI thread.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_replace_edit(
    snap: &CompileSnapshot,
    requested_path: &str,
    code: &str,
    allow_diagnostics: bool,
    allow_drop_narration: bool,
    save_policy: SavePolicy,
    auto_seek: bool,
    expected_sha256: Option<&str>,
) -> Result<PreparedEdit, BridgeResponse> {
    if !matches_active_file(snap, requested_path) {
        return Err(BridgeResponse::err(
            "NOT_ACTIVE_FILE",
            "requested path is not the active Studio document",
            None,
        ));
    }
    check_expected_sha256(&snap.source_text, expected_sha256)?;

    let normalized = normalize_lf(code);
    prepare_candidate_source(
        snap,
        normalized,
        1,
        "MCP replace_scene".to_owned(),
        allow_diagnostics,
        allow_drop_narration,
        save_policy,
        auto_seek,
    )
}

pub(crate) struct PreparedEdit {
    pub expected_epoch: SourceEpoch,
    pub expected_path: PathBuf,
    pub expected_instance_id: u64,
    pub expected_revision: u64,
    pub patch: Option<SourcePatch>,
    pub output: Option<RebuildOutput>,
    pub build_sources: Option<animatix_syntax::module::DiskSources>,
    pub source_hash: u64,
    pub diagnostics: Vec<Diagnostic>,
    pub ok: bool,
    pub save_policy: SavePolicy,
    pub auto_seek: bool,
    pub hunks_applied: usize,
}

#[allow(clippy::too_many_arguments)]
fn prepare_candidate_source(
    snap: &CompileSnapshot,
    candidate: String,
    hunks_applied: usize,
    label: String,
    allow_diagnostics: bool,
    allow_drop_narration: bool,
    save_policy: SavePolicy,
    auto_seek: bool,
) -> Result<PreparedEdit, BridgeResponse> {
    if !allow_drop_narration
        && let Err(violation) = check_narration_preservation(&snap.source_text, &candidate)
    {
        return Err(BridgeResponse::err(
            "NARRATION_PROTECTED",
            violation.summary(),
            Some(json!({
                "committed": false,
                "narration_violation": violation,
            })),
        ));
    }

    let patch = SourcePatch::from_snapshot(
        snap.epoch,
        snap.file_path.clone(),
        snap.instance_id,
        snap.source_revision,
        &snap.source_text,
        &candidate,
        label,
    );

    let trial = run_trial_compile(snap, &candidate);
    if !trial.ok && !allow_diagnostics {
        let (errors, warnings) = split_diagnostics_json(&trial.diagnostics);
        let rel_path = snap
            .workspace_root
            .as_ref()
            .and_then(|root| snap.file_path.strip_prefix(root).ok())
            .unwrap_or(&snap.file_path)
            .display()
            .to_string();
        return Err(BridgeResponse::err(
            "COMPILE_FAILED",
            "trial compilation failed; live Studio buffer and undo history were not modified",
            Some(json!({
                "committed": false,
                "path": rel_path,
                "errors": errors,
                "warnings": warnings,
                "candidate_source": candidate,
            })),
        ));
    }

    Ok(PreparedEdit {
        expected_epoch: snap.epoch,
        expected_path: snap.file_path.clone(),
        expected_instance_id: snap.instance_id,
        expected_revision: snap.source_revision,
        patch,
        output: trial.output,
        build_sources: trial.build_sources,
        source_hash: trial.source_hash,
        diagnostics: trial.diagnostics,
        ok: trial.ok,
        save_policy,
        auto_seek,
        hunks_applied,
    })
}

struct TrialCompileResult {
    ok: bool,
    output: Option<RebuildOutput>,
    build_sources: Option<animatix_syntax::module::DiskSources>,
    source_hash: u64,
    diagnostics: Vec<Diagnostic>,
}

fn run_trial_compile(snap: &CompileSnapshot, candidate: &str) -> TrialCompileResult {
    let mut hasher = DefaultHasher::new();
    candidate.hash(&mut hasher);
    let source_hash = hasher.finish();

    let mut session = match DocumentSession::from_source_with_workspace(
        snap.file_path.clone(),
        candidate.to_owned(),
        snap.workspace_root.clone(),
    ) {
        Ok(s) => s,
        Err(err) => {
            return TrialCompileResult {
                ok: false,
                output: None,
                build_sources: None,
                source_hash,
                diagnostics: vec![Diagnostic::error(
                    animatix_syntax::diagnostics::DiagnosticCode::ParseError,
                    animatix_syntax::diagnostics::DiagnosticPhase::Parse,
                    err.to_string(),
                )],
            };
        },
    };
    let request_overrides_hash = snap.session_overrides.hash();
    session.evolve_bake_cache = std::sync::Arc::clone(&snap.evolve_bake_cache);
    session.session_overrides = snap.session_overrides.clone();
    let rebuild_res = session.rebuild_with_caches(
        snap.asset_cache.clone(),
        &snap.modifier_caches,
        &snap.draft_cues,
    );

    match rebuild_res {
        Ok(()) => {
            let diagnostics = session.diagnostics.clone();
            let has_error = diagnostics.iter().any(|d| d.severity == DiagnosticSeverity::Error);
            let build_sources = Some(session.build_sources.clone());
            let effective_overrides = session.session_overrides.clone();
            let output = RebuildOutput {
                raw_statements: session.raw_statements.unwrap_or_default(),
                expanded_statements: session.expanded_statements.unwrap_or_default(),
                namespaces: session.namespaces,
                components: session.components,
                module_fns: session.module_fns,
                source_index: session.source_index.unwrap_or_default(),
                timeline: session.timeline,
                composition: session.composition,
                diagnostics: session.diagnostics,
                source_timing: session.source_timing,
                duration_s: session.duration_s,
                scene_dimensions: session.scene_dimensions,
                theme_catalog: session.theme_catalog,
                request_overrides_hash,
                effective_overrides,
            };
            TrialCompileResult {
                ok: !has_error,
                output: (!has_error).then_some(output),
                build_sources,
                source_hash,
                diagnostics,
            }
        },
        Err(_) => TrialCompileResult {
            ok: false,
            output: None,
            build_sources: Some(session.build_sources),
            source_hash,
            diagnostics: session.diagnostics,
        },
    }
}

/// Execute one queued write command on the UI thread at the top of
/// `GuiShell::prepare_frame()`.
pub(crate) fn apply_pending_command(shell: &mut GuiShell, cmd: PendingBridgeCommand) {
    match cmd {
        PendingBridgeCommand::CommitEdit {
            expected_epoch,
            expected_path,
            expected_instance_id,
            expected_revision,
            patch,
            output,
            build_sources,
            source_hash,
            diagnostics,
            ok,
            save_policy,
            auto_seek,
            hunks_applied,
            reply,
            canceled,
        } => {
            if canceled.load(Ordering::Acquire) {
                return;
            }
            let response = commit_edit_on_ui_thread(
                shell,
                expected_epoch,
                &expected_path,
                expected_instance_id,
                expected_revision,
                patch,
                output.map(|boxed| *boxed),
                build_sources,
                source_hash,
                diagnostics,
                ok,
                save_policy,
                auto_seek,
                hunks_applied,
            );
            let _ = reply.send(response);
        },
        PendingBridgeCommand::SeekPreview {
            time_sec,
            scene,
            select_actor,
            reply,
            canceled,
        } => {
            if canceled.load(Ordering::Acquire) {
                return;
            }
            let response = seek_preview_on_ui_thread(shell, time_sec, scene, select_actor);
            let _ = reply.send(response);
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn commit_edit_on_ui_thread(
    shell: &mut GuiShell,
    expected_epoch: SourceEpoch,
    expected_path: &Path,
    expected_instance_id: u64,
    expected_revision: u64,
    patch: Option<SourcePatch>,
    output: Option<RebuildOutput>,
    build_sources: Option<animatix_syntax::module::DiskSources>,
    source_hash: u64,
    diagnostics: Vec<Diagnostic>,
    ok: bool,
    save_policy: SavePolicy,
    auto_seek: bool,
    hunks_applied: usize,
) -> BridgeResponse {
    if shell.recovery_prompt_pending() {
        return BridgeResponse::err(
            "STUDIO_RECOVERY_PENDING",
            "Studio has a pending crash-recovery dialog; resolve it before editing",
            None,
        );
    }
    if shell.ui_store.unsaved_changes.is_open {
        return BridgeResponse::err(
            "STUDIO_BUSY_MODAL",
            "Studio has an open unsaved-changes dialog",
            None,
        );
    }

    // Verify optimistic lock BEFORE the no-op branch so concurrent manual edits
    // cannot be missed or inadvertently saved.
    let source = &shell.document_store.source;
    let (live_instance_id, live_revision) = source.editor.source_identity();
    if source.epoch() != expected_epoch
        || source.file_path() != expected_path
        || live_instance_id != expected_instance_id
        || live_revision != expected_revision
        || source.editor.text() != source.text()
    {
        return BridgeResponse::err(
            "STALE_REVISION",
            "Studio document changed concurrently during trial compilation; retry against the latest buffer",
            None,
        );
    }

    let was_dirty = shell.document_store.source.is_dirty();

    // No-op edit (identical text): still respect explicit `save_policy: Save` if dirty.
    let Some(patch) = patch else {
        let mut persisted = !was_dirty;
        let mut save_note: Option<String> = None;
        if save_policy == SavePolicy::Save && was_dirty {
            match save_document(&mut shell.document_store) {
                Ok(()) => {
                    shell.workspace_store.note_saved_document();
                    persisted = true;
                },
                Err(err) => {
                    let msg = format!("save failed: {err}");
                    shell.ui_store.toasts.push(Toast::error(msg.clone()));
                    save_note = Some(msg);
                },
            }
        }
        let (errors, warnings) = split_diagnostics_json(&diagnostics);
        let dur = shell.document_store.source.document.duration_s;
        return BridgeResponse::ok(json!({
            "ok": ok,
            "mode": "studio_live",
            "committed": true,
            "changed": false,
            "hunks_applied": 0,
            "persisted": persisted,
            "save_note": save_note,
            "is_dirty": shell.document_store.source.is_dirty(),
            "playhead_t": shell.preview_store.preview.playback.current_time_s(),
            "duration_sec": dur,
            "duration_s": dur,
            "errors": errors,
            "warnings": warnings,
            "diagnostics": diagnostics_to_json(&diagnostics),
        }));
    };

    let Some(new_text) = patch.apply(&shell.document_store.source) else {
        return BridgeResponse::err(
            "STALE_REVISION",
            "Studio document changed concurrently during trial compilation; retry against the latest buffer",
            None,
        );
    };

    let (previous_fp, previous_time, selected_actors, selected_keyframes, active_scene) =
        capture_rebuild_view_state(&shell.document_store, &shell.preview_store, &shell.ui_store);

    let ui_snapshot = shell.ui_store.snapshot_with_preview(&shell.preview_store);
    let patch_label = patch.label().to_owned();
    shell
        .document_store
        .snapshot(Command::ApplySourcePatch(patch), ui_snapshot.clone());
    shell.document_store.replace_text_with_ui(new_text, ui_snapshot);

    // Cancel any debounced/in-flight rebuild since we adopt the prebuilt output directly.
    shell.preview_store.pending_rebuild_at = None;
    shell.preview_store.in_flight_rebuild = None;

    let mut sought_to: Option<f64> = None;

    if let Some(output) = output {
        shell.preview_store.preview.error = None;
        if let Some(sources) = build_sources {
            shell.document_store.source.document.record_build_sources(sources, true);
        }
        shell.document_store.source.document.apply_rebuild_output(output, source_hash);
        let custom_themes: Vec<_> = shell
            .document_store
            .source
            .document
            .theme_catalog
            .custom_themes()
            .map(|t| (t.name.clone(), t.origin))
            .collect();
        shell.document_store.source.editor.set_custom_themes(custom_themes);
        shell.document_store.publish_rebuild_result(true);

        let current_fp = TimelineFingerprint::from_document(&shell.document_store.source.document);
        let diff = TimelineDiff::between(&previous_fp, &current_fp);
        let _ = preserve_rebuild_view_state(
            &mut shell.document_store,
            &mut shell.preview_store,
            &mut shell.ui_store,
            &current_fp,
            previous_time,
            selected_actors,
            selected_keyframes,
            active_scene,
            &diff,
        );

        let status =
            StatusText::message("gui-status-mcp-applied", [("action", patch_label.clone())]);
        sync_preview_from_document(
            &shell.document_store,
            &mut shell.preview_store,
            status,
            false,
            false,
        );

        if auto_seek
            && let Some(target_s) =
                earliest_changed_time_s(&diff, &shell.document_store.source.document)
        {
            let clamped =
                target_s.clamp(0.0, shell.document_store.source.document.duration_s.max(0.1));
            shell.preview_store.preview.playback.scrub_to(clamped);
            shell.preview_store.preview_dirty = true;
            sought_to = Some(clamped);
        }
    } else {
        // `allow_diagnostics: true` path with compile errors: publish failure without losing last-good preview.
        let first_err = diagnostics
            .iter()
            .find(|d| d.severity == DiagnosticSeverity::Error)
            .map(|d| d.message.clone())
            .unwrap_or_else(|| "compilation failed".into());
        shell.preview_store.preview.error = Some(first_err);
        shell.document_store.source.document.diagnostics = diagnostics.clone();
        shell.document_store.publish_rebuild_result(false);
        shell.preview_store.preview_dirty = true;
    }

    let (persisted, save_note) = match save_policy {
        SavePolicy::AutoIfClean if !was_dirty => match save_document(&mut shell.document_store) {
            Ok(()) => {
                shell.workspace_store.note_saved_document();
                (true, None)
            },
            Err(err) => (false, Some(format!("auto-save failed: {err}"))),
        },
        SavePolicy::AutoIfClean => (
            false,
            Some(
                "buffer had unsaved manual edits; applied to live buffer without overwriting disk"
                    .into(),
            ),
        ),
        SavePolicy::Save => match save_document(&mut shell.document_store) {
            Ok(()) => {
                shell.workspace_store.note_saved_document();
                (true, None)
            },
            Err(err) => (false, Some(format!("save failed: {err}"))),
        },
        SavePolicy::BufferOnly => (false, None),
    };

    if let Some(note) = &save_note
        && (note.starts_with("auto-save failed:") || note.starts_with("save failed:"))
    {
        shell.ui_store.toasts.push(Toast::error(note.clone()));
    } else {
        shell.ui_store.toasts.push(Toast::info(format!("MCP: {patch_label}")));
    }

    let (errors, warnings) = split_diagnostics_json(&diagnostics);
    let dur = shell.document_store.source.document.duration_s;
    BridgeResponse::ok(json!({
        "ok": ok,
        "mode": "studio_live",
        "committed": true,
        "changed": true,
        "hunks_applied": hunks_applied,
        "persisted": persisted,
        "save_note": save_note,
        "is_dirty": shell.document_store.source.is_dirty(),
        "playhead_t": shell.preview_store.preview.playback.current_time_s(),
        "auto_sought_to": sought_to,
        "duration_sec": dur,
        "duration_s": dur,
        "errors": errors,
        "warnings": warnings,
        "diagnostics": diagnostics_to_json(&diagnostics),
    }))
}

fn seek_preview_on_ui_thread(
    shell: &mut GuiShell,
    time_sec: Option<f64>,
    scene: Option<String>,
    select_actor: Option<SelectActorTarget>,
) -> BridgeResponse {
    // Validate ALL inputs before mutating any Studio state.
    if let Some(t) = time_sec
        && (!t.is_finite() || t < 0.0)
    {
        return BridgeResponse::err(
            "INVALID_PARAMS",
            "time_sec must be a finite non-negative number",
            None,
        );
    }
    let scene_start_s = if let Some(scene_name) = &scene {
        if let Some(comp) = &shell.document_store.source.document.composition {
            if !comp.scenes.contains_key(scene_name) {
                return BridgeResponse::err(
                    "INVALID_PARAMS",
                    format!("unknown scene '{scene_name}'"),
                    None,
                );
            }
            comp.scene_start_times.get(scene_name).copied()
        } else {
            return BridgeResponse::err(
                "INVALID_PARAMS",
                format!("document is single-scene; cannot switch to scene '{scene_name}'"),
                None,
            );
        }
    } else {
        None
    };

    if let Some(scene_name) = scene {
        shell.document_store.source.document.active_scene = Some(scene_name);
        if time_sec.is_none()
            && let Some(start_s) = scene_start_s
        {
            shell.preview_store.preview.playback.scrub_to(start_s);
        }
    }

    if let Some(t) = time_sec {
        let clamped = t.clamp(0.0, shell.document_store.source.document.duration_s.max(0.1));
        shell.preview_store.preview.playback.scrub_to(clamped);
    }

    if let Some(target) = select_actor {
        let actor = ActorTarget::new(target.scene.as_deref(), &target.label);
        shell.ui_store.selection.selected_actors.pick(actor, false);
    }

    shell.preview_store.preview_dirty = true;
    shell.ui_store.toasts.push(Toast::info(format!(
        "MCP seek -> {:.2}s",
        shell.preview_store.preview.playback.current_time_s()
    )));

    BridgeResponse::ok(json!({
        "applied": true,
        "mode": "studio_live",
        "playhead_t": shell.preview_store.preview.playback.current_time_s(),
        "active_scene": shell.document_store.source.document.active_scene,
        "selected_actors": shell
            .ui_store
            .selection
            .selected_actors
            .iter()
            .map(|a| json!({ "scene": a.scene, "label": a.label }))
            .collect::<Vec<_>>(),
    }))
}

fn earliest_changed_time_s(diff: &TimelineDiff, document: &DocumentSession) -> Option<f64> {
    let mut earliest_ms: Option<f64> = None;
    for kf in diff.added_keyframes.iter().chain(diff.removed_keyframes.iter()) {
        let scene_offset_s = match (&document.composition, &kf.scene) {
            (Some(comp), Some(name)) => comp.scene_start_times.get(name).copied().unwrap_or(0.0),
            _ => 0.0,
        };
        let global_s = scene_offset_s + (kf.time_ms as f64 / 1000.0);
        earliest_ms = Some(match earliest_ms {
            Some(prev) => prev.min(global_s),
            None => global_s,
        });
    }
    earliest_ms
}

fn matches_active_file(snap: &CompileSnapshot, requested_path: &str) -> bool {
    let req = Path::new(requested_path);
    let candidate = if req.is_absolute() {
        req.to_path_buf()
    } else if let Some(root) = &snap.workspace_root {
        root.join(req)
    } else {
        snap.file_path
            .parent()
            .map(|p| p.join(req))
            .unwrap_or_else(|| req.to_path_buf())
    };
    if candidate == snap.file_path {
        return true;
    }
    match (std::fs::canonicalize(&candidate), std::fs::canonicalize(&snap.file_path)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn diagnostics_to_json(diagnostics: &[Diagnostic]) -> Vec<Value> {
    diagnostics
        .iter()
        .take(50)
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
        .collect()
}

fn split_diagnostics_json(diagnostics: &[Diagnostic]) -> (Vec<Value>, Vec<Value>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for d in diagnostics {
        let item = json!({
            "severity": match d.severity {
                DiagnosticSeverity::Error => "error",
                DiagnosticSeverity::Warning => "warning",
                DiagnosticSeverity::Info => "info",
                DiagnosticSeverity::Hint => "hint",
            },
            "code": d.code.as_str(),
            "message": d.message,
            "line": d.location.line,
            "column": d.location.column,
        });
        if d.severity == DiagnosticSeverity::Error {
            errors.push(item);
        } else {
            warnings.push(item);
        }
    }
    (errors, warnings)
}

fn check_expected_sha256(
    current_source: &str,
    expected_sha256: Option<&str>,
) -> Result<(), BridgeResponse> {
    let Some(expected) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(current_source.as_bytes());
    let mut current = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut current, "{byte:02x}");
    }
    if !current.eq_ignore_ascii_case(expected) {
        return Err(BridgeResponse::err(
            "STALE_SOURCE",
            "active Studio buffer changed since expected_sha256 was captured",
            Some(json!({
                "committed": false,
                "expected_sha256": expected,
                "current_sha256": current,
            })),
        ));
    }
    Ok(())
}
