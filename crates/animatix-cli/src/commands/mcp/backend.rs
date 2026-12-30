//! Dual-mode MCP backend: transparently bridges to a running `animatix-gui`
//! Live Studio instance when available, or executes directly via Animatix's
//! in-process headless compiler, audit engine, and offscreen renderer.

use std::path::{Path, PathBuf};

use animatix_mcp::{
    BackendError, BridgeRequest, BridgeResponse, CallToolResult, McpBackend, PatchHunk, SavePolicy,
    SelectActorTarget, WorkspacePathGuard, apply_hunks, normalize_lf,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::bridge_client::{BridgeClient, BridgeClientError};
use super::compile::compile_source;
#[cfg(test)]
pub(super) use super::review_support::{MAX_MCP_DIAGNOSTICS, compact_commit_audit};
pub(super) use super::review_support::{
    attach_commit_audit, attach_commit_audit_prebuilt, bridge_error_to_backend,
    check_expected_sha256_headless, compile_report_json, insert_bounded_diagnostics,
    parse_audit_policy, run_fast_audit_report_prebuilt, serialize_layout_frames, sha256_hex,
    validate_audit_times, validate_display_width, write_bytes_atomic_preserving_mode,
};
use super::visual::VisualEngine;
use animatix_syntax::narration::check_narration_preservation;

const MAX_DISCOVERED_FILES: usize = 200;

/// Operating mode selected via CLI flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendMode {
    /// Connect to a live Studio Bridge when present; smoothly fall back to headless.
    Auto,
    /// Require a live Studio Bridge; return an error if Studio is unavailable.
    StudioOnly,
    /// Always run standalone headless without discovering Studio instances.
    Headless,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckSceneArgs {
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    entry_path: Option<String>,
    #[serde(default = "default_true")]
    include_audit: bool,
    #[serde(default)]
    include_source: bool,
    #[serde(default)]
    scene: Option<String>,
    #[serde(default)]
    candidates: bool,
    #[serde(default)]
    policy: Option<String>,
    #[serde(default)]
    times: Option<Vec<f64>>,
    #[serde(default)]
    display_width: Option<u32>,
    #[serde(default)]
    include_layout: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyPatchArgs {
    path: String,
    hunks: Vec<PatchHunk>,
    #[serde(default)]
    allow_diagnostics: bool,
    #[serde(default)]
    allow_drop_narration: bool,
    #[serde(default)]
    save_policy: SavePolicy,
    #[serde(default = "default_true")]
    auto_seek: bool,
    #[serde(default)]
    expected_sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplaceSceneArgs {
    path: String,
    code: String,
    #[serde(default)]
    allow_diagnostics: bool,
    #[serde(default)]
    allow_drop_narration: bool,
    #[serde(default)]
    save_policy: SavePolicy,
    #[serde(default = "default_true")]
    auto_seek: bool,
    #[serde(default)]
    expected_sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SeekPreviewArgs {
    #[serde(default)]
    time_sec: Option<f64>,
    #[serde(default)]
    scene: Option<String>,
    #[serde(default)]
    select_actor: Option<SelectActorTarget>,
}

fn default_true() -> bool {
    true
}

struct SubmoduleTargetMeta {
    resolved: PathBuf,
    display_label: String,
    source: String,
    from_live_buffer: bool,
    is_dirty: bool,
}

/// Dual-mode MCP backend operating on a workspace directory, transparently
/// routing active-scene calls to a live `animatix-gui` Studio Bridge when running.
pub struct HeadlessBackend {
    guard: WorkspacePathGuard,
    visual: VisualEngine,
    version: String,
    mode: BackendMode,
    bridge: Option<BridgeClient>,
}

impl HeadlessBackend {
    pub fn with_mode(
        workspace: &Path,
        version: impl Into<String>,
        mode: BackendMode,
    ) -> Result<Self, String> {
        let guard = WorkspacePathGuard::new(workspace).map_err(|err| err.to_string())?;
        let bridge = if mode == BackendMode::Headless {
            None
        } else {
            BridgeClient::discover(guard.root())
        };
        if mode == BackendMode::StudioOnly && bridge.is_none() {
            return Err("no live Animatix Studio GUI session found (--studio-only)".into());
        }
        Ok(Self {
            guard,
            visual: VisualEngine::default(),
            version: version.into(),
            mode,
            bridge,
        })
    }

    fn call_bridge(&mut self, req: &BridgeRequest) -> Result<Option<BridgeResponse>, BackendError> {
        if self.mode == BackendMode::Headless {
            return Ok(None);
        }
        if self.bridge.is_none() {
            self.bridge = BridgeClient::discover(self.guard.root());
        }
        let Some(client) = self.bridge.clone() else {
            if self.mode == BackendMode::StudioOnly {
                return Err(BackendError::ToolError(
                    "no live Animatix Studio GUI session found (--studio-only)".into(),
                ));
            }
            return Ok(None);
        };

        let is_mutating =
            matches!(req, BridgeRequest::ApplyPatch { .. } | BridgeRequest::ReplaceScene { .. });
        match client.call(req) {
            Ok(resp) => Ok(Some(resp)),
            Err(BridgeClientError::Connect(_)) => {
                self.bridge = BridgeClient::discover(self.guard.root());
                if let Some(fresh) = self.bridge.clone()
                    && let Ok(resp) = fresh.call(req)
                {
                    return Ok(Some(resp));
                }
                self.bridge = None;
                if self.mode == BackendMode::StudioOnly {
                    return Err(BackendError::ToolError(
                        "Animatix Studio GUI session disconnected (--studio-only)".into(),
                    ));
                }
                Ok(None)
            },
            Err(BridgeClientError::Transport(err)) => {
                self.bridge = None;
                if is_mutating {
                    return Err(BackendError::ToolError(format!(
                        "Studio bridge connection dropped after sending edit request ({err}); inspect `get_studio_state` before retrying to avoid duplicate edits"
                    )));
                }
                self.bridge = BridgeClient::discover(self.guard.root());
                if let Some(fresh) = self.bridge.clone()
                    && let Ok(resp) = fresh.call(req)
                {
                    return Ok(Some(resp));
                }
                self.bridge = None;
                if self.mode == BackendMode::StudioOnly {
                    return Err(BackendError::ToolError(
                        "Animatix Studio GUI session disconnected (--studio-only)".into(),
                    ));
                }
                Ok(None)
            },
            Err(BridgeClientError::Protocol(msg)) => {
                self.bridge = None;
                if self.mode == BackendMode::StudioOnly {
                    return Err(BackendError::ToolError(msg));
                }
                Ok(None)
            },
        }
    }

    fn fetch_live_active_source(
        &mut self,
    ) -> Result<Option<(PathBuf, String, bool)>, BackendError> {
        let Some(BridgeResponse::Ok { data }) =
            self.call_bridge(&BridgeRequest::GetActiveSource)?
        else {
            return Ok(None);
        };
        let Some(path) = data.get("path").and_then(|v| v.as_str()) else {
            return Ok(None);
        };
        let Some(source) = data.get("source").and_then(|v| v.as_str()) else {
            return Ok(None);
        };
        let is_dirty = data.get("is_dirty").and_then(|v| v.as_bool()).unwrap_or(false);
        Ok(Some((PathBuf::from(path), source.to_owned(), is_dirty)))
    }

    fn discover_amx_files(&self) -> (Vec<String>, bool) {
        super::discovery::discover_amx_files(&self.guard, MAX_DISCOVERED_FILES)
    }

    fn resolve_entry_target_meta(
        &self,
        raw_path: Option<&str>,
        active_source: Option<&(PathBuf, String, bool)>,
    ) -> Result<Option<SubmoduleTargetMeta>, BackendError> {
        if let Some(raw) = raw_path {
            let target_path = self
                .guard
                .resolve_existing(raw)
                .map_err(|err| BackendError::ToolError(err.to_string()))?;
            require_amx_extension(&target_path, raw)?;
            if let Some((active_path, live_src, is_dirty)) = active_source
                && same_canonical_path(&target_path, active_path)
            {
                return Ok(Some(SubmoduleTargetMeta {
                    resolved: target_path,
                    display_label: raw.to_owned(),
                    source: live_src.clone(),
                    from_live_buffer: true,
                    is_dirty: *is_dirty,
                }));
            }
            let disk = std::fs::read_to_string(&target_path)
                .map_err(|err| BackendError::ToolError(format!("cannot read '{raw}': {err}")))?;
            return Ok(Some(SubmoduleTargetMeta {
                resolved: target_path,
                display_label: raw.to_owned(),
                source: disk,
                from_live_buffer: false,
                is_dirty: false,
            }));
        }
        if let Some((active_path, live_src, is_dirty)) = active_source {
            let raw = active_path.to_string_lossy().into_owned();
            if let Ok(target_path) = self.guard.resolve_existing(&raw)
                && require_amx_extension(&target_path, &raw).is_ok()
            {
                let rel = self.guard.relative_display(&target_path);
                return Ok(Some(SubmoduleTargetMeta {
                    resolved: target_path,
                    display_label: rel,
                    source: live_src.clone(),
                    from_live_buffer: true,
                    is_dirty: *is_dirty,
                }));
            }
        }
        Ok(None)
    }
}

impl McpBackend for HeadlessBackend {
    fn server_version(&self) -> &str {
        &self.version
    }

    fn get_studio_state(&mut self) -> Result<Value, BackendError> {
        if let Some(resp) = self.call_bridge(&BridgeRequest::GetStudioState)? {
            return match resp {
                BridgeResponse::Ok { mut data } => {
                    let (files, files_truncated) = self.discover_amx_files();
                    if let Some(obj) = data.as_object_mut() {
                        obj.insert("files".into(), json!(files));
                        obj.insert("files_truncated".into(), json!(files_truncated));
                    }
                    Ok(data)
                },
                BridgeResponse::Err {
                    code,
                    message,
                    details,
                } => Err(bridge_error_to_backend(code, message, details)),
            };
        }

        let (files, files_truncated) = self.discover_amx_files();
        Ok(json!({
            "mode": "headless",
            "workspace_root": self.guard.root().display().to_string(),
            "files": files,
            "files_truncated": files_truncated,
            "active_file": Value::Null,
            "playhead_t": Value::Null,
            "selection": [],
        }))
    }

    fn get_active_source(&mut self) -> Result<Option<(String, String, bool)>, BackendError> {
        let Some((active_path, source, is_dirty)) = self.fetch_live_active_source()? else {
            return Ok(None);
        };
        Ok(Some((self.guard.relative_display(&active_path), source, is_dirty)))
    }

    fn check_scene(&mut self, raw_args: Value) -> Result<CallToolResult, BackendError> {
        let args: CheckSceneArgs = parse_args(raw_args)?;
        let active_source = self.fetch_live_active_source()?;

        let submodule_target = if args.entry_path.is_some() {
            self.resolve_entry_target_meta(args.path.as_deref(), active_source.as_ref())?
        } else {
            None
        };

        let effective_path = args.entry_path.as_deref().or(args.path.as_deref());
        let (resolved, source, from_live_buffer, from_live_dirty) =
            match (effective_path, active_source) {
                (Some(raw_path), live_opt) => {
                    let resolved = self
                        .guard
                        .resolve_existing(raw_path)
                        .map_err(|err| BackendError::ToolError(err.to_string()))?;
                    require_amx_extension(&resolved, raw_path)?;
                    if let Some((active_path, live_src, is_dirty)) = live_opt
                        && same_canonical_path(&resolved, &active_path)
                    {
                        (resolved, live_src, true, is_dirty)
                    } else {
                        let disk = std::fs::read_to_string(&resolved).map_err(|err| {
                            BackendError::ToolError(format!("cannot read '{raw_path}': {err}"))
                        })?;
                        (resolved, disk, false, false)
                    }
                },
                (None, Some((active_path, live_src, is_dirty))) => {
                    let raw = active_path.to_string_lossy().into_owned();
                    let resolved = self
                        .guard
                        .resolve_existing(&raw)
                        .map_err(|err| BackendError::ToolError(err.to_string()))?;
                    require_amx_extension(&resolved, &raw)?;
                    (resolved, live_src, true, is_dirty)
                },
                (None, None) => {
                    return Err(BackendError::InvalidParams(
                        "`path` is required in headless mode (no active Studio buffer)".into(),
                    ));
                },
            };

        let policy = parse_audit_policy(args.policy.as_deref())?;
        let times = validate_audit_times(args.times.as_deref())?;
        let display_width = validate_display_width(args.display_width)?;

        let report = compile_source(&resolved, &source);
        let need_review = args.include_audit || args.include_layout;
        let (audit_json, layout_json) = if need_review {
            if !report.ok {
                let skipped = args.include_audit.then(|| {
                    json!({
                        "skipped": true,
                        "reason": "static audit skipped because scene compilation reported errors"
                    })
                });
                (skipped, None)
            } else {
                let audit_report = run_fast_audit_report_prebuilt(
                    &resolved,
                    &source,
                    &report,
                    args.scene.as_deref(),
                    args.candidates,
                    policy,
                    times,
                    display_width,
                )?;
                let audit_val =
                    args.include_audit.then(|| audit_report.to_brief_json(10, args.candidates));
                let layout_val = args
                    .include_layout
                    .then(|| serialize_layout_frames(&audit_report, report.target.as_ref()));
                (audit_val, layout_val)
            }
        } else {
            (None, None)
        };

        let mut payload =
            compile_report_json(&self.guard, &resolved, &report, audit_json, Some(&source));
        if let Some(obj) = payload.as_object_mut() {
            if let Some(layout) = layout_json {
                obj.insert("layout".into(), json!(layout));
            }
            obj.insert(
                "mode".into(),
                json!(if from_live_buffer {
                    "studio_live"
                } else {
                    "headless"
                }),
            );
            obj.insert("from_live_buffer".into(), json!(from_live_buffer));
            obj.insert("is_dirty".into(), json!(from_live_dirty));
            obj.insert("source_sha256".into(), json!(sha256_hex(&source)));
            if args.include_source {
                obj.insert("source".into(), json!(source));
            }
            if args.entry_path.is_some() {
                obj.insert("entry_path".into(), json!(self.guard.relative_display(&resolved)));
            }
            if let Some(target_meta) = submodule_target {
                let is_distinct = !same_canonical_path(&target_meta.resolved, &resolved);
                if args.path.is_some() || is_distinct {
                    obj.insert(
                        "target_path".into(),
                        json!(self.guard.relative_display(&target_meta.resolved)),
                    );
                    obj.insert(
                        "target_source_sha256".into(),
                        json!(sha256_hex(&target_meta.source)),
                    );
                    obj.insert(
                        "target_from_live_buffer".into(),
                        json!(target_meta.from_live_buffer),
                    );
                    obj.insert("target_is_dirty".into(), json!(target_meta.is_dirty));
                    if args.include_source && is_distinct {
                        obj.insert("target_source".into(), json!(target_meta.source));
                    }
                }
                if target_meta.is_dirty && is_distinct {
                    obj.insert(
                        "note".into(),
                        json!(format!(
                            "`{}` has unsaved edits in Live Studio; `entry_path` reads imported modules from disk, so save `{}` first to validate those edits in entry context",
                            target_meta.display_label, target_meta.display_label
                        )),
                    );
                }
            }
        }
        CallToolResult::json(&payload)
            .map_err(|err| BackendError::ToolError(format!("serialization error: {err}")))
    }

    fn apply_patch(&mut self, raw_args: Value) -> Result<CallToolResult, BackendError> {
        let args: ApplyPatchArgs = parse_args(raw_args)?;
        let resolved = self.guard.resolve_existing(&args.path).map_err(|err| {
            let msg = err.to_string();
            if msg.contains("does not exist") || msg.contains("No such file") {
                BackendError::ToolError(format!(
                    "{msg}; use `replace_scene` to create a new file (note: a prior `replace_scene` that returned `COMPILE_FAILED` did not write the file to disk)"
                ))
            } else {
                BackendError::ToolError(msg)
            }
        })?;
        require_amx_extension(&resolved, &args.path)?;

        let bridge_req = BridgeRequest::ApplyPatch {
            path: resolved.display().to_string(),
            hunks: args.hunks.clone(),
            allow_diagnostics: args.allow_diagnostics,
            allow_drop_narration: args.allow_drop_narration,
            save_policy: args.save_policy,
            auto_seek: args.auto_seek,
            expected_sha256: args.expected_sha256.clone(),
        };
        if let Some(resp) = self.call_bridge(&bridge_req)? {
            match resp {
                BridgeResponse::Ok { mut data } => {
                    if data.get("ok").and_then(Value::as_bool) == Some(true)
                        && let Ok(Some((active_path, live_src, _))) =
                            self.fetch_live_active_source()
                        && same_canonical_path(&resolved, &active_path)
                    {
                        attach_commit_audit(&mut data, &resolved, &live_src);
                    }
                    return CallToolResult::json(&data).map_err(|err| {
                        BackendError::ToolError(format!("serialization error: {err}"))
                    });
                },
                BridgeResponse::Err { ref code, .. } if code == "NOT_ACTIVE_FILE" => {},
                BridgeResponse::Err {
                    code,
                    message,
                    details,
                } => {
                    return Err(bridge_error_to_backend(code, message, details));
                },
            }
        }

        let before = std::fs::read_to_string(&resolved).map_err(|err| {
            BackendError::ToolError(format!("cannot read '{}': {err}", args.path))
        })?;
        check_expected_sha256_headless(&before, args.expected_sha256.as_deref())?;

        let patch_outcome = apply_hunks(&before, &args.hunks).map_err(|err| {
            BackendError::ToolErrorJson(json!({
                "ok": false,
                "committed": false,
                "code": "PATCH_FAILED",
                "error": err.to_string(),
            }))
        })?;

        if !args.allow_drop_narration
            && let Err(violation) = check_narration_preservation(&before, &patch_outcome.patched)
        {
            return Err(BackendError::ToolErrorJson(json!({
                "ok": false,
                "committed": false,
                "code": "NARRATION_PROTECTED",
                "error": violation.summary(),
                "narration_violation": {
                "removed_anchors": violation.removed_anchors,
                "broken_paragraph_anchors": violation.broken_paragraph_anchors,
            },
            })));
        }

        let report = compile_source(&resolved, &patch_outcome.patched);
        if !report.ok && !args.allow_diagnostics {
            let mut err_payload = json!({
                "ok": false,
                "committed": false,
                "code": "COMPILE_FAILED",
                "path": self.guard.relative_display(&resolved),
                "error": "compile-before-commit rejected patch due to compilation errors (disk untouched)",
            });
            insert_bounded_diagnostics(
                &mut err_payload,
                &report.errors,
                &report.warnings,
                Some(&patch_outcome.patched),
            );
            return Err(BackendError::ToolErrorJson(err_payload));
        }

        write_bytes_atomic_preserving_mode(&resolved, patch_outcome.patched.as_bytes())?;
        let mut payload = json!({
            "ok": report.ok,
            "mode": "headless",
            "committed": true,
            "path": self.guard.relative_display(&resolved),
            "source_sha256": sha256_hex(&patch_outcome.patched),
            "replacements": patch_outcome.replacements,
            "first_changed_line": patch_outcome.first_changed_line,
            "diff": patch_outcome.diff,
            "duration_sec": report.duration_sec,
            "dimensions": [report.dimensions.0, report.dimensions.1],
            "scenes": report.scenes,
        });
        insert_bounded_diagnostics(
            &mut payload,
            &report.errors,
            &report.warnings,
            Some(&patch_outcome.patched),
        );
        if report.ok {
            attach_commit_audit_prebuilt(&mut payload, &resolved, &patch_outcome.patched, &report);
        }
        CallToolResult::json(&payload)
            .map_err(|err| BackendError::ToolError(format!("serialization error: {err}")))
    }

    fn replace_scene(&mut self, raw_args: Value) -> Result<CallToolResult, BackendError> {
        let args: ReplaceSceneArgs = parse_args(raw_args)?;
        let resolved = self
            .guard
            .resolve_for_write(&args.path)
            .map_err(|err| BackendError::ToolError(err.to_string()))?;
        require_amx_extension(&resolved, &args.path)?;

        let bridge_req = BridgeRequest::ReplaceScene {
            path: resolved.display().to_string(),
            code: args.code.clone(),
            allow_diagnostics: args.allow_diagnostics,
            allow_drop_narration: args.allow_drop_narration,
            save_policy: args.save_policy,
            auto_seek: args.auto_seek,
            expected_sha256: args.expected_sha256.clone(),
        };
        if let Some(resp) = self.call_bridge(&bridge_req)? {
            match resp {
                BridgeResponse::Ok { mut data } => {
                    if data.get("ok").and_then(Value::as_bool) == Some(true) {
                        let normalized = normalize_lf(&args.code);
                        attach_commit_audit(&mut data, &resolved, &normalized);
                    }
                    return CallToolResult::json(&data).map_err(|err| {
                        BackendError::ToolError(format!("serialization error: {err}"))
                    });
                },
                BridgeResponse::Err { ref code, .. } if code == "NOT_ACTIVE_FILE" => {},
                BridgeResponse::Err {
                    code,
                    message,
                    details,
                } => {
                    return Err(bridge_error_to_backend(code, message, details));
                },
            }
        }

        let normalized = normalize_lf(&args.code);
        let existed = std::fs::symlink_metadata(&resolved).is_ok();
        if existed && (args.expected_sha256.is_some() || !args.allow_drop_narration) {
            let before = std::fs::read_to_string(&resolved).map_err(|err| {
                BackendError::ToolError(format!("cannot read existing '{}': {err}", args.path))
            })?;
            check_expected_sha256_headless(&before, args.expected_sha256.as_deref())?;
            if !args.allow_drop_narration
                && let Err(violation) = check_narration_preservation(&before, &normalized)
            {
                return Err(BackendError::ToolErrorJson(json!({
                        "ok": false,
                        "committed": false,
                        "code": "NARRATION_PROTECTED",
                        "error": violation.summary(),
                        "narration_violation": {
                    "removed_anchors": violation.removed_anchors,
                    "broken_paragraph_anchors": violation.broken_paragraph_anchors,
                },
                    })));
            }
        } else if !existed
            && let Some(expected) =
                args.expected_sha256.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            return Err(BackendError::ToolErrorJson(json!({
                "ok": false,
                "committed": false,
                "code": "STALE_SOURCE",
                "error": "target file does not exist yet, so expected_sha256 cannot match",
                "expected_sha256": expected,
                "current_sha256": Value::Null,
            })));
        }
        let report = compile_source(&resolved, &normalized);
        if !report.ok && !args.allow_diagnostics {
            let err_msg = if existed {
                "compile-before-commit rejected scene due to compilation errors (disk untouched)"
            } else {
                "compile-before-commit rejected new file due to compilation errors (file was not created on disk; fix and call replace_scene again, not apply_patch)"
            };
            let mut err_payload = json!({
                "ok": false,
                "committed": false,
                "code": "COMPILE_FAILED",
                "path": self.guard.relative_display(&resolved),
                "error": err_msg,
            });
            insert_bounded_diagnostics(
                &mut err_payload,
                &report.errors,
                &report.warnings,
                Some(&normalized),
            );
            return Err(BackendError::ToolErrorJson(err_payload));
        }

        write_bytes_atomic_preserving_mode(&resolved, normalized.as_bytes())?;
        let mut payload = json!({
            "ok": report.ok,
            "mode": "headless",
            "committed": true,
            "created": !existed,
            "path": self.guard.relative_display(&resolved),
            "source_sha256": sha256_hex(&normalized),
            "duration_sec": report.duration_sec,
            "dimensions": [report.dimensions.0, report.dimensions.1],
            "scenes": report.scenes,
        });
        insert_bounded_diagnostics(
            &mut payload,
            &report.errors,
            &report.warnings,
            Some(&normalized),
        );
        if report.ok {
            attach_commit_audit_prebuilt(&mut payload, &resolved, &normalized, &report);
        }
        CallToolResult::json(&payload)
            .map_err(|err| BackendError::ToolError(format!("serialization error: {err}")))
    }

    fn inspect_visual(&mut self, raw_args: Value) -> Result<CallToolResult, BackendError> {
        let active_override =
            self.fetch_live_active_source()?.map(|(path, src, _dirty)| (path, src));
        self.visual.inspect_with_override(&self.guard, raw_args, active_override)
    }

    fn seek_preview(&mut self, raw_args: Value) -> Result<CallToolResult, BackendError> {
        let args: SeekPreviewArgs = parse_args(raw_args)?;
        if args.time_sec.is_none() && args.scene.is_none() && args.select_actor.is_none() {
            return Err(BackendError::InvalidParams(
                "at least one of `time_sec`, `scene`, or `select_actor` is required".into(),
            ));
        }
        if let Some(t) = args.time_sec
            && (!t.is_finite() || t < 0.0)
        {
            return Err(BackendError::InvalidParams(
                "`time_sec` must be a finite non-negative number".into(),
            ));
        }

        let bridge_req = BridgeRequest::SeekPreview {
            time_sec: args.time_sec,
            scene: args.scene.clone(),
            select_actor: args.select_actor.clone(),
        };
        if let Some(resp) = self.call_bridge(&bridge_req)? {
            return match resp {
                BridgeResponse::Ok { data } => CallToolResult::json(&data)
                    .map_err(|err| BackendError::ToolError(format!("serialization error: {err}"))),
                BridgeResponse::Err {
                    code,
                    message,
                    details,
                } => Err(bridge_error_to_backend(code, message, details)),
            };
        }

        let payload = json!({
            "applied": false,
            "mode": "headless",
            "requested_time_sec": args.time_sec,
            "requested_scene": args.scene,
            "reason": "No Animatix Studio GUI session is attached in headless mode."
        });
        CallToolResult::json(&payload)
            .map_err(|err| BackendError::ToolError(format!("serialization error: {err}")))
    }
}

fn same_canonical_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn require_amx_extension(resolved: &Path, raw: &str) -> Result<(), BackendError> {
    if resolved
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("amx"))
    {
        Ok(())
    } else {
        Err(BackendError::ToolError(format!("path '{raw}' must target an `.amx` file")))
    }
}

fn parse_args<T: for<'de> Deserialize<'de>>(value: Value) -> Result<T, BackendError> {
    serde_json::from_value(value)
        .map_err(|err| BackendError::InvalidParams(format!("invalid arguments: {err}")))
}

#[cfg(test)]
#[path = "backend_tests.rs"]
mod dual_mode_tests;
