//! Dual-mode MCP backend: transparently bridges to a running `animatix-gui`
//! Live Studio instance when available, or executes directly via Animatix's
//! in-process headless compiler, audit engine, and offscreen renderer.

use std::io::Write;
use std::path::{Path, PathBuf};

use animatix_mcp::{
    BackendError, BridgeRequest, BridgeResponse, CallToolResult, McpBackend, PatchHunk, SavePolicy,
    SelectActorTarget, WorkspacePathGuard, apply_hunks, normalize_lf,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::review::{
    AuditTier, Detail, FailOn, Policy, ReviewOptions, SampleSpec, run_review_with_source,
};

use super::bridge_client::{BridgeClient, BridgeClientError};
use super::compile::{CompileReport, compile_source};
use super::narration_guard::check_narration_preservation;
use super::visual::VisualEngine;

const MAX_DISCOVERED_FILES: usize = 200;
const MAX_MCP_DIAGNOSTICS: usize = 20;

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
                // Failed before transmitting request bytes; safe to rediscover/retry or degrade.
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

        let mut dirty_submodule_warning: Option<String> = None;
        if let (Some(raw_path), Some(_)) = (args.path.as_deref(), args.entry_path.as_deref()) {
            let target_path = self
                .guard
                .resolve_existing(raw_path)
                .map_err(|err| BackendError::ToolError(err.to_string()))?;
            require_amx_extension(&target_path, raw_path)?;
            if let Some((active_path, _, true)) = active_source.as_ref()
                && same_canonical_path(&target_path, active_path)
            {
                dirty_submodule_warning = Some(format!(
                    "`{raw_path}` has unsaved edits in Live Studio; `entry_path` reads imported modules from disk, so save `{raw_path}` first to validate those edits in entry context"
                ));
            }
        }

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
                let audit_report = run_fast_audit_report(
                    &resolved,
                    Some(&source),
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
            if let Some(note) = dirty_submodule_warning
                && !from_live_buffer
            {
                obj.insert("note".into(), json!(note));
            }
        }
        CallToolResult::json(&payload)
            .map_err(|err| BackendError::ToolError(format!("serialization error: {err}")))
    }

    fn apply_patch(&mut self, raw_args: Value) -> Result<CallToolResult, BackendError> {
        let args: ApplyPatchArgs = parse_args(raw_args)?;
        let resolved = self
            .guard
            .resolve_existing(&args.path)
            .map_err(|err| BackendError::ToolError(err.to_string()))?;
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
                BridgeResponse::Err { ref code, .. } if code == "NOT_ACTIVE_FILE" => {
                    // Non-active workspace file: fall through to atomic disk write so
                    // Studio's `build_source_watch` picks up the change automatically.
                },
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

        let patch_outcome = apply_hunks(&before, &args.hunks)
            .map_err(|err| BackendError::ToolError(err.to_string()))?;

        if !args.allow_drop_narration
            && let Err(violation) = check_narration_preservation(&before, &patch_outcome.patched)
        {
            return Err(BackendError::ToolErrorJson(json!({
                "ok": false,
                "committed": false,
                "error": violation.summary(),
                "narration_violation": violation,
            })));
        }

        let report = compile_source(&resolved, &patch_outcome.patched);
        if !report.ok && !args.allow_diagnostics {
            let mut err_payload = json!({
                "ok": false,
                "committed": false,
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
            attach_commit_audit(&mut payload, &resolved, &patch_outcome.patched);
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
                    "error": violation.summary(),
                    "narration_violation": violation,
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
            let mut err_payload = json!({
                "ok": false,
                "committed": false,
                "path": self.guard.relative_display(&resolved),
                "error": "compile-before-commit rejected scene due to compilation errors (disk untouched)",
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
            attach_commit_audit(&mut payload, &resolved, &normalized);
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

fn bridge_error_to_backend(code: String, message: String, details: Option<Value>) -> BackendError {
    if code == "INVALID_PARAMS" {
        return BackendError::InvalidParams(message);
    }
    if code == "STALE_SOURCE" {
        let mut obj = serde_json::Map::new();
        obj.insert("ok".into(), json!(false));
        obj.insert("committed".into(), json!(false));
        obj.insert("code".into(), json!(code));
        obj.insert("error".into(), json!(message));
        if let Some(Value::Object(extra)) = details {
            for (k, v) in extra {
                if k != "ok" && k != "code" && k != "error" {
                    obj.insert(k, v);
                }
            }
        }
        return BackendError::ToolErrorJson(Value::Object(obj));
    }
    BackendError::ToolErrorJson(json!({
        "ok": false,
        "code": code,
        "error": message,
        "details": details,
    }))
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

fn compile_report_json(
    guard: &WorkspacePathGuard,
    resolved: &Path,
    report: &CompileReport,
    audit: Option<Value>,
    source: Option<&str>,
) -> Value {
    let mut obj = json!({
        "ok": report.ok,
        "path": guard.relative_display(resolved),
        "duration_sec": report.duration_sec,
        "dimensions": [report.dimensions.0, report.dimensions.1],
        "scenes": report.scenes,
        "cues": report.cues,
    });
    insert_bounded_diagnostics(&mut obj, &report.errors, &report.warnings, source);
    if let Some(audit_val) = audit {
        obj["audit"] = audit_val;
    }
    obj
}

fn insert_bounded_diagnostics<E: serde::Serialize, W: serde::Serialize>(
    payload: &mut Value,
    errors: &[E],
    warnings: &[W],
    source: Option<&str>,
) {
    let Some(obj) = payload.as_object_mut() else {
        return;
    };
    let capped_errors: Vec<Value> = errors
        .iter()
        .take(MAX_MCP_DIAGNOSTICS)
        .map(|entry| {
            let mut val = json!(entry);
            attach_diagnostic_hint(&mut val, source);
            val
        })
        .collect();
    let omitted_errors = errors.len().saturating_sub(MAX_MCP_DIAGNOSTICS);
    obj.insert("errors".into(), Value::Array(capped_errors));
    if omitted_errors > 0 {
        obj.insert("omitted_errors".into(), json!(omitted_errors));
    }

    let capped_warnings = &warnings[..warnings.len().min(MAX_MCP_DIAGNOSTICS)];
    let omitted_warnings = warnings.len().saturating_sub(MAX_MCP_DIAGNOSTICS);
    obj.insert("warnings".into(), json!(capped_warnings));
    if omitted_warnings > 0 {
        obj.insert("omitted_warnings".into(), json!(omitted_warnings));
    }
}

fn attach_diagnostic_hint(entry: &mut Value, source: Option<&str>) {
    let Some(obj) = entry.as_object_mut() else {
        return;
    };
    if obj.contains_key("hint") {
        return;
    }
    let code = obj.get("code").and_then(Value::as_str).unwrap_or("");
    let message = obj.get("message").and_then(Value::as_str).unwrap_or("");
    let line_num = obj.get("line").and_then(Value::as_u64).map(|n| n as usize);

    let hint = match code {
        "UnsupportedAssignmentProperty" => hint_for_unsupported_assignment(message),
        "ParseError" => source
            .and_then(|src| {
                line_num.and_then(|ln| ln.checked_sub(1).and_then(|i| src.lines().nth(i)))
            })
            .and_then(hint_for_parse_error_line),
        _ => None,
    };

    if let Some(hint_text) = hint {
        obj.insert("hint".into(), json!(hint_text));
    }
}

fn hint_for_unsupported_assignment(message: &str) -> Option<&'static str> {
    // Message format: "Assignment property '<prop>' on '<actor>' is not part of..."
    let rest = message.strip_prefix("Assignment property '")?;
    let prop = rest.split('\'').next()?;
    match prop {
        "width" | "height" => Some(
            "Animate `size = (w, h)` (or `scale`) instead of separate `width`/`height` properties.",
        ),
        "x" | "y" | "pos" | "position" => Some(
            "Animate `at = (x, y)` (or `at += (dx, dy)`) instead of separate coordinate properties.",
        ),
        "fill" | "background" | "bg" | "text_color" => {
            Some("Use `color` instead of `fill`/`background`/`text_color`.")
        },
        "alpha" => Some("Use `opacity` instead of `alpha`."),
        "rotation" | "angle" | "rotate_deg" => {
            Some("Use `rotate` (in radians, e.g. `pi / 4`) instead of `rotation`/`angle`.")
        },
        _ => None,
    }
}

fn hint_for_parse_error_line(line: &str) -> Option<&'static str> {
    // Detect `TypeName(prop: value, ...)` where named properties were placed inside parentheses.
    let bytes = line.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'(' {
            let after = line[idx + 1..].trim_start();
            let ident_len =
                after.bytes().take_while(|c| c.is_ascii_alphanumeric() || *c == b'_').count();
            if ident_len > 0 && after[ident_len..].trim_start().starts_with(':') {
                return Some(
                    "Named properties go outside parentheses with commas, e.g. `label: Arrow, from: (x1, y1), to: (x2, y2), stroke: ...` (or positional `Arrow((x1, y1), (x2, y2)), stroke: ...`).",
                );
            }
        }
    }
    None
}

fn parse_audit_policy(raw: Option<&str>) -> Result<Policy, BackendError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None | Some("default") => Ok(Policy::Default),
        Some("site") => Ok(Policy::Site),
        Some("shorts") => Ok(Policy::Shorts),
        Some(other) => Err(BackendError::InvalidParams(format!(
            "unsupported policy '{other}'; expected 'default', 'site', or 'shorts'"
        ))),
    }
}

fn validate_audit_times(raw: Option<&[f64]>) -> Result<Option<Vec<f64>>, BackendError> {
    let Some(times) = raw else {
        return Ok(None);
    };
    if times.is_empty() {
        return Ok(None);
    }
    if times.len() > 16 {
        return Err(BackendError::InvalidParams("`times` accepts at most 16 timestamps".into()));
    }
    for &t in times {
        if !t.is_finite() || t < 0.0 {
            return Err(BackendError::InvalidParams(
                "`times` entries must be finite non-negative numbers".into(),
            ));
        }
    }
    Ok(Some(times.to_vec()))
}

fn validate_display_width(raw: Option<u32>) -> Result<Option<u32>, BackendError> {
    let Some(w) = raw else {
        return Ok(None);
    };
    if !(128..=3840).contains(&w) {
        return Err(BackendError::InvalidParams(
            "`display_width` must be between 128 and 3840 pixels".into(),
        ));
    }
    Ok(Some(w))
}

fn check_expected_sha256_headless(
    current_source: &str,
    expected_sha256: Option<&str>,
) -> Result<(), BackendError> {
    let Some(expected) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let current = sha256_hex(current_source);
    if !current.eq_ignore_ascii_case(expected) {
        return Err(BackendError::ToolErrorJson(json!({
            "ok": false,
            "committed": false,
            "code": "STALE_SOURCE",
            "error": "file contents changed since expected_sha256 was captured (disk untouched)",
            "expected_sha256": expected,
            "current_sha256": current,
        })));
    }
    Ok(())
}

pub(super) fn run_fast_audit_report(
    resolved: &Path,
    source_override: Option<&str>,
    scene: Option<&str>,
    candidates: bool,
    policy: Policy,
    times: Option<Vec<f64>>,
    display_width: Option<u32>,
) -> Result<crate::review::report::AuditReport, BackendError> {
    const BRIEF_ANCHORS_LIMIT: usize = 10;
    let options = ReviewOptions {
        scene: scene.map(str::to_string),
        policy,
        samples: SampleSpec::Auto,
        max_frames: 8,
        tier: AuditTier::Fast,
        facts_only: false,
        detail: Detail::Summary,
        fail_on: FailOn::Never,
        times,
        display_width,
        min_text_height: None,
        anchors: BRIEF_ANCHORS_LIMIT,
        candidates,
        delta: None,
        budget: None,
        update_budget: false,
        storyboard: None,
        run_dir: None,
        verify_frames: None,
    };
    run_review_with_source(
        resolved,
        source_override,
        &crate::build::BuildOverrides::default(),
        &options,
        "audit",
        None,
    )
    .map_err(|err| BackendError::ToolError(format!("fast audit failed: {err}")))
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub(super) fn serialize_layout_frames(
    report: &crate::review::report::AuditReport,
    target: Option<&animatix::composition::BuildTarget>,
) -> Vec<Value> {
    let mut line_by_actor: std::collections::HashMap<(String, String), usize> =
        std::collections::HashMap::new();
    if let Some(target) = target {
        match target {
            animatix::composition::BuildTarget::SingleScene(timeline) => {
                let world = timeline.world();
                for label in timeline.actor_labels() {
                    if let Some(id) = world.get_id(label)
                        && let Some(span) = world.decl_span(id)
                        && span.start_line > 0
                    {
                        line_by_actor
                            .insert(("main".to_string(), label.to_string()), span.start_line);
                    }
                }
            },
            animatix::composition::BuildTarget::MultiScene(comp) => {
                for (scene_name, scene) in &comp.scenes {
                    let world = scene.timeline.world();
                    for label in scene.timeline.actor_labels() {
                        if let Some(id) = world.get_id(label)
                            && let Some(span) = world.decl_span(id)
                            && span.start_line > 0
                        {
                            line_by_actor
                                .insert((scene_name.clone(), label.to_string()), span.start_line);
                        }
                    }
                }
            },
        }
    }
    report
        .frames
        .iter()
        .map(|frame| {
            let actors: Vec<Value> = frame
                .actors
                .iter()
                .filter_map(|actor| {
                    let bounds = actor.bounds?;
                    let opacity = actor.opacity.unwrap_or(1.0);
                    if opacity <= 0.0 {
                        return None;
                    }
                    let w = (bounds.x1 - bounds.x0).max(0.0);
                    let h = (bounds.y1 - bounds.y0).max(0.0);
                    let cx = 0.5 * (bounds.x0 + bounds.x1);
                    let cy = 0.5 * (bounds.y0 + bounds.y1);
                    let mut entry = serde_json::Map::new();
                    entry.insert("label".into(), json!(actor.label));
                    entry.insert("actor_type".into(), json!(actor.actor_type));
                    if let Some(&line) =
                        line_by_actor.get(&(actor.scene.clone(), actor.label.clone()))
                    {
                        entry.insert("source_line".into(), json!(line));
                    }
                    entry.insert(
                        "bounds".into(),
                        json!([
                            round1(bounds.x0),
                            round1(bounds.y0),
                            round1(bounds.x1),
                            round1(bounds.y1)
                        ]),
                    );
                    entry.insert("center".into(), json!([round1(cx), round1(cy)]));
                    entry.insert("size".into(), json!([round1(w), round1(h)]));
                    entry.insert(
                        "opacity".into(),
                        json!(((opacity as f64) * 1000.0).round() / 1000.0),
                    );
                    entry.insert(
                        "on_frame_fraction".into(),
                        json!((actor.on_frame_fraction * 1000.0).round() / 1000.0),
                    );
                    Some(Value::Object(entry))
                })
                .collect();
            json!({
                "time_sec": (frame.time_s * 1000.0).round() / 1000.0,
                "scene": frame.scene,
                "actors": actors,
            })
        })
        .collect()
}

fn run_fast_audit(
    resolved: &Path,
    source_override: Option<&str>,
    scene: Option<&str>,
    candidates: bool,
) -> Result<Value, BackendError> {
    const BRIEF_ANCHORS_LIMIT: usize = 10;
    let report = run_fast_audit_report(
        resolved,
        source_override,
        scene,
        candidates,
        Policy::Default,
        None,
        None,
    )?;
    Ok(report.to_brief_json(BRIEF_ANCHORS_LIMIT, candidates))
}

/// Atomically write `bytes` to `dest`, preserving existing file permissions when overwriting.
pub(super) fn write_bytes_atomic_preserving_mode(
    dest: &Path,
    bytes: &[u8],
) -> Result<(), BackendError> {
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|err| {
            BackendError::ToolError(format!(
                "cannot create directory '{}': {err}",
                parent.display()
            ))
        })?;
    }
    let existing_perms = std::fs::metadata(dest).ok().map(|m| m.permissions());
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|err| {
        BackendError::ToolError(format!("cannot create temp file in '{}': {err}", parent.display()))
    })?;
    tmp.write_all(bytes).map_err(|err| {
        BackendError::ToolError(format!("failed writing '{}': {err}", dest.display()))
    })?;
    if let Some(perms) = existing_perms {
        let _ = tmp.as_file().set_permissions(perms);
    }
    tmp.persist(dest).map_err(|err| {
        BackendError::ToolError(format!("failed persisting '{}': {err}", dest.display()))
    })?;
    Ok(())
}

fn sha256_hex(source: &str) -> String {
    let digest = Sha256::digest(source.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn attach_commit_audit(payload: &mut Value, resolved: &Path, source: &str) {
    let Some(obj) = payload.as_object_mut() else {
        return;
    };
    obj.entry("source_sha256".to_string())
        .or_insert_with(|| json!(sha256_hex(source)));
    if !obj.contains_key("audit")
        && let Ok(audit) = run_fast_audit(resolved, Some(source), None, false)
    {
        obj.insert("audit".into(), compact_commit_audit(audit));
    }
}

/// Trim boilerplate metadata from auto-attached write-tool audit summaries so small-model
/// contexts stay compact while preserving all actionable fields (`passed`, `next_action`,
/// `summary`, `anchors`, `omitted`). `check_scene` retains the full `audit.brief` schema.
fn compact_commit_audit(audit: Value) -> Value {
    let Some(obj) = audit.as_object() else {
        return audit;
    };
    let mut compact = serde_json::Map::new();
    for key in ["passed", "next_action", "summary", "anchors", "omitted"] {
        if let Some(val) = obj.get(key) {
            compact.insert(key.to_string(), val.clone());
        }
    }
    if let Some(suppressed) = obj.get("suppressed_count").and_then(Value::as_u64)
        && suppressed > 0
    {
        compact.insert("suppressed_count".to_string(), json!(suppressed));
    }
    Value::Object(compact)
}

#[cfg(test)]
#[path = "backend_tests.rs"]
mod dual_mode_tests;
