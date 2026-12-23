//! Headless MCP backend backed directly by Animatix's in-process compiler,
//! analyzer, audit engine, and offscreen renderer.

use std::io::Write;
use std::path::Path;

use animatix_mcp::{
    BackendError, CallToolResult, McpBackend, PatchHunk, WorkspacePathGuard, apply_hunks,
    normalize_lf,
};
use serde::Deserialize;
use serde_json::{Value, json};
use walkdir::WalkDir;

use crate::review::{AuditTier, Detail, FailOn, Policy, ReviewOptions, SampleSpec, run_review};

use super::compile::{CompileReport, compile_source};
use super::narration_guard::check_narration_preservation;
use super::visual::VisualEngine;

const MAX_DISCOVERED_FILES: usize = 200;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckSceneArgs {
    path: String,
    #[serde(default)]
    include_audit: bool,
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
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SeekPreviewArgs {
    time_sec: f64,
}

/// Phase 1 headless MCP backend operating directly on a workspace directory.
pub struct HeadlessBackend {
    guard: WorkspacePathGuard,
    visual: VisualEngine,
    version: String,
}

impl HeadlessBackend {
    pub fn new(workspace: &Path, version: impl Into<String>) -> Result<Self, String> {
        let guard = WorkspacePathGuard::new(workspace).map_err(|err| err.to_string())?;
        Ok(Self {
            guard,
            visual: VisualEngine::default(),
            version: version.into(),
        })
    }

    fn discover_amx_files(&self) -> (Vec<String>, bool) {
        let mut files = Vec::new();
        for entry in WalkDir::new(self.guard.root())
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| !is_ignored_dir(e.file_name().to_str().unwrap_or("")))
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            if entry.path().extension().is_some_and(|ext| ext == "amx") {
                if files.len() >= MAX_DISCOVERED_FILES {
                    return (files, true);
                }
                files.push(self.guard.relative_display(entry.path()));
            }
        }
        (files, false)
    }
}

impl McpBackend for HeadlessBackend {
    fn server_version(&self) -> &str {
        &self.version
    }

    fn get_studio_state(&mut self) -> Result<Value, BackendError> {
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

    fn check_scene(&mut self, raw_args: Value) -> Result<CallToolResult, BackendError> {
        let args: CheckSceneArgs = parse_args(raw_args)?;
        let resolved = self
            .guard
            .resolve_existing(&args.path)
            .map_err(|err| BackendError::ToolError(err.to_string()))?;
        require_amx_extension(&resolved, &args.path)?;
        let source = std::fs::read_to_string(&resolved).map_err(|err| {
            BackendError::ToolError(format!("cannot read '{}': {err}", args.path))
        })?;

        let report = compile_source(&resolved, &source);
        let audit_json = if args.include_audit {
            if report.ok {
                Some(run_fast_audit(&resolved)?)
            } else {
                Some(json!({
                    "skipped": true,
                    "reason": "static audit skipped because scene compilation reported errors"
                }))
            }
        } else {
            None
        };

        let payload = compile_report_json(&self.guard, &resolved, &report, audit_json);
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
        let before = std::fs::read_to_string(&resolved).map_err(|err| {
            BackendError::ToolError(format!("cannot read '{}': {err}", args.path))
        })?;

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
            return Err(BackendError::ToolErrorJson(json!({
                "ok": false,
                "committed": false,
                "path": self.guard.relative_display(&resolved),
                "error": "compile-before-commit rejected patch due to compilation errors (disk untouched)",
                "errors": report.errors,
                "warnings": report.warnings,
            })));
        }

        write_bytes_atomic_preserving_mode(&resolved, patch_outcome.patched.as_bytes())?;
        let payload = json!({
            "ok": report.ok,
            "committed": true,
            "path": self.guard.relative_display(&resolved),
            "replacements": patch_outcome.replacements,
            "first_changed_line": patch_outcome.first_changed_line,
            "diff": patch_outcome.diff,
            "duration_sec": report.duration_sec,
            "dimensions": [report.dimensions.0, report.dimensions.1],
            "scenes": report.scenes,
            "errors": report.errors,
            "warnings": report.warnings,
        });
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

        let existed = std::fs::symlink_metadata(&resolved).is_ok();
        if existed && !args.allow_drop_narration {
            let before = std::fs::read_to_string(&resolved).map_err(|err| {
                BackendError::ToolError(format!("cannot read existing '{}': {err}", args.path))
            })?;
            if let Err(violation) = check_narration_preservation(&before, &args.code) {
                return Err(BackendError::ToolErrorJson(json!({
                    "ok": false,
                    "committed": false,
                    "error": violation.summary(),
                    "narration_violation": violation,
                })));
            }
        }

        let normalized = normalize_lf(&args.code);
        let report = compile_source(&resolved, &normalized);
        if !report.ok && !args.allow_diagnostics {
            return Err(BackendError::ToolErrorJson(json!({
                "ok": false,
                "committed": false,
                "path": self.guard.relative_display(&resolved),
                "error": "compile-before-commit rejected scene due to compilation errors (disk untouched)",
                "errors": report.errors,
                "warnings": report.warnings,
            })));
        }

        write_bytes_atomic_preserving_mode(&resolved, normalized.as_bytes())?;
        let payload = json!({
            "ok": report.ok,
            "committed": true,
            "created": !existed,
            "path": self.guard.relative_display(&resolved),
            "duration_sec": report.duration_sec,
            "dimensions": [report.dimensions.0, report.dimensions.1],
            "scenes": report.scenes,
            "errors": report.errors,
            "warnings": report.warnings,
        });
        CallToolResult::json(&payload)
            .map_err(|err| BackendError::ToolError(format!("serialization error: {err}")))
    }

    fn inspect_visual(&mut self, raw_args: Value) -> Result<CallToolResult, BackendError> {
        self.visual.inspect(&self.guard, raw_args)
    }

    fn seek_preview(&mut self, raw_args: Value) -> Result<CallToolResult, BackendError> {
        let args: SeekPreviewArgs = parse_args(raw_args)?;
        if !args.time_sec.is_finite() || args.time_sec < 0.0 {
            return Err(BackendError::InvalidParams(
                "`time_sec` must be a finite non-negative number".into(),
            ));
        }
        let payload = json!({
            "applied": false,
            "mode": "headless",
            "requested_time_sec": args.time_sec,
            "reason": "No Animatix Studio GUI session is attached in headless mode."
        });
        CallToolResult::json(&payload)
            .map_err(|err| BackendError::ToolError(format!("serialization error: {err}")))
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
) -> Value {
    let mut obj = json!({
        "ok": report.ok,
        "path": guard.relative_display(resolved),
        "duration_sec": report.duration_sec,
        "dimensions": [report.dimensions.0, report.dimensions.1],
        "scenes": report.scenes,
        "errors": report.errors,
        "warnings": report.warnings,
    });
    if let Some(audit_val) = audit {
        obj["audit"] = audit_val;
    }
    obj
}

fn run_fast_audit(resolved: &Path) -> Result<Value, BackendError> {
    let options = ReviewOptions {
        scene: None,
        policy: Policy::Default,
        samples: SampleSpec::Auto,
        max_frames: 8,
        tier: AuditTier::Fast,
        facts_only: false,
        detail: Detail::Summary,
        fail_on: FailOn::Never,
        times: None,
        display_width: None,
        min_text_height: None,
        anchors: 0,
        candidates: false,
        delta: None,
        budget: None,
        update_budget: false,
        storyboard: None,
        run_dir: None,
        verify_frames: None,
    };
    let report = run_review(resolved, &[], &options, "audit", None)
        .map_err(|err| BackendError::ToolError(format!("fast audit failed: {err}")))?;
    Ok(report.to_json(Detail::Summary))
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

fn is_ignored_dir(name: &str) -> bool {
    matches!(name, ".git" | "target" | "node_modules" | ".animatix-runs" | "dist" | "build")
}
