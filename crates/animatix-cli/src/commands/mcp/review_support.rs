//! Shared audit, layout serialization, diagnostic formatting, and bridge-error
//! normalization helpers for the dual-mode MCP backend.

use std::io::Write;
use std::path::Path;

use animatix::composition::BuildTarget;
use animatix_mcp::{BackendError, WorkspacePathGuard};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::review::{
    AuditTier, Detail, FailOn, Policy, PrebuiltReview, ReviewOptions, SampleSpec,
    run_review_with_prebuilt, run_review_with_source,
};

use super::compile::CompileReport;

pub(super) const MAX_MCP_DIAGNOSTICS: usize = 20;

/// Normalize Live Studio Bridge errors onto the exact same top-level JSON envelopes
/// emitted by standalone headless mode (`STALE_SOURCE`, `NARRATION_PROTECTED`,
/// `COMPILE_FAILED`, and `PATCH_FAILED`).
pub(super) fn bridge_error_to_backend(
    code: String,
    message: String,
    details: Option<Value>,
) -> BackendError {
    if code == "INVALID_PARAMS" {
        return BackendError::InvalidParams(message);
    }
    if code == "PATCH_FAILED" {
        return BackendError::ToolErrorJson(json!({
            "ok": false,
            "committed": false,
            "code": "PATCH_FAILED",
            "error": message,
        }));
    }
    if matches!(code.as_str(), "STALE_SOURCE" | "NARRATION_PROTECTED" | "COMPILE_FAILED") {
        let mut payload = Value::Object(serde_json::Map::new());
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("ok".into(), json!(false));
            obj.insert("committed".into(), json!(false));
            obj.insert("code".into(), json!(code.clone()));
            obj.insert("error".into(), json!(message));
        }
        let mut bridge_errors: Option<Vec<Value>> = None;
        let mut bridge_warnings: Option<Vec<Value>> = None;
        let mut bridge_source: Option<String> = None;
        if let Some(Value::Object(extra)) = details {
            for (k, v) in extra {
                match k.as_str() {
                    "ok" | "code" | "error" | "committed" => {},
                    "errors" if code == "COMPILE_FAILED" => {
                        if let Value::Array(arr) = v {
                            bridge_errors = Some(arr);
                        }
                    },
                    "warnings" if code == "COMPILE_FAILED" => {
                        if let Value::Array(arr) = v {
                            bridge_warnings = Some(arr);
                        }
                    },
                    "diagnostics" if code == "COMPILE_FAILED" => {
                        if let Value::Array(arr) = v {
                            let mut errs = Vec::new();
                            let mut warns = Vec::new();
                            for item in arr {
                                if item.get("severity").and_then(Value::as_str) == Some("error") {
                                    errs.push(item);
                                } else {
                                    warns.push(item);
                                }
                            }
                            bridge_errors = Some(errs);
                            bridge_warnings = Some(warns);
                        }
                    },
                    "candidate_source" if code == "COMPILE_FAILED" => {
                        bridge_source = v.as_str().map(str::to_owned);
                    },
                    _ => {
                        if let Some(obj) = payload.as_object_mut() {
                            obj.insert(k, v);
                        }
                    },
                }
            }
        }
        if code == "COMPILE_FAILED" {
            let errs = bridge_errors.unwrap_or_default();
            let warns = bridge_warnings.unwrap_or_default();
            insert_bounded_diagnostics(&mut payload, &errs, &warns, bridge_source.as_deref());
        }
        return BackendError::ToolErrorJson(payload);
    }
    BackendError::ToolErrorJson(json!({
        "ok": false,
        "code": code,
        "error": message,
        "details": details,
    }))
}

pub(super) fn compile_report_json(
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

pub(super) fn insert_bounded_diagnostics<E: serde::Serialize, W: serde::Serialize>(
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
        "UnsupportedAssignmentProperty" | "unsupported-assignment-property" => {
            hint_for_unsupported_assignment(message)
        },
        "ParseError" | "parse-error" => source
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

pub(super) fn parse_audit_policy(raw: Option<&str>) -> Result<Policy, BackendError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None | Some("default") => Ok(Policy::Default),
        Some("site") => Ok(Policy::Site),
        Some("shorts") => Ok(Policy::Shorts),
        Some(other) => Err(BackendError::InvalidParams(format!(
            "unsupported policy '{other}'; expected 'default', 'site', or 'shorts'"
        ))),
    }
}

pub(super) fn validate_audit_times(raw: Option<&[f64]>) -> Result<Option<Vec<f64>>, BackendError> {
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

pub(super) fn validate_display_width(raw: Option<u32>) -> Result<Option<u32>, BackendError> {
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

pub(super) fn check_expected_sha256_headless(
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

fn build_fast_review_options(
    scene: Option<&str>,
    candidates: bool,
    policy: Policy,
    times: Option<Vec<f64>>,
    display_width: Option<u32>,
) -> ReviewOptions {
    const BRIEF_ANCHORS_LIMIT: usize = 10;
    ReviewOptions {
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
    }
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
    let options = build_fast_review_options(scene, candidates, policy, times, display_width);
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

/// Single-pass fast audit reusing the `BuildTarget`, raw `build_diagnostics`,
/// `loaded_paths`, and `Analyzer` already produced by `compile_source`.
pub(super) fn run_fast_audit_report_prebuilt(
    resolved: &Path,
    entry_source: &str,
    compiled: &CompileReport,
    scene: Option<&str>,
    candidates: bool,
    policy: Policy,
    times: Option<Vec<f64>>,
    display_width: Option<u32>,
) -> Result<crate::review::report::AuditReport, BackendError> {
    let Some(target) = compiled.target.as_ref() else {
        return run_fast_audit_report(
            resolved,
            Some(entry_source),
            scene,
            candidates,
            policy,
            times,
            display_width,
        );
    };
    let options = build_fast_review_options(scene, candidates, policy, times, display_width);
    let prebuilt = PrebuiltReview {
        target,
        diagnostics: &compiled.build_diagnostics,
        loaded_paths: compiled.loaded_paths.clone(),
        analyzer: compiled.analyzer.as_ref(),
    };
    run_review_with_prebuilt(resolved, entry_source, prebuilt, &options, "audit", None)
        .map_err(|err| BackendError::ToolError(format!("fast audit failed: {err}")))
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub(super) fn serialize_layout_frames(
    report: &crate::review::report::AuditReport,
    target: Option<&BuildTarget>,
) -> Vec<Value> {
    serialize_layout_frame_facts(&report.frames, target)
}

pub(super) fn serialize_layout_frame_facts(
    frames: &[crate::review::facts::FrameFact],
    target: Option<&BuildTarget>,
) -> Vec<Value> {
    let mut line_by_actor: std::collections::HashMap<(String, String), usize> =
        std::collections::HashMap::new();
    if let Some(target) = target {
        match target {
            BuildTarget::SingleScene(timeline) => {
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
            BuildTarget::MultiScene(comp) => {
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
    frames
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

pub(super) fn sha256_hex(source: &str) -> String {
    let digest = Sha256::digest(source.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub(super) fn attach_commit_audit(payload: &mut Value, resolved: &Path, source: &str) {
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

pub(super) fn attach_commit_audit_prebuilt(
    payload: &mut Value,
    resolved: &Path,
    source: &str,
    compiled: &CompileReport,
) {
    const BRIEF_ANCHORS_LIMIT: usize = 10;
    let Some(obj) = payload.as_object_mut() else {
        return;
    };
    obj.entry("source_sha256".to_string())
        .or_insert_with(|| json!(sha256_hex(source)));
    if !obj.contains_key("audit")
        && let Ok(report) = run_fast_audit_report_prebuilt(
            resolved,
            source,
            compiled,
            None,
            false,
            Policy::Default,
            None,
            None,
        )
    {
        let brief = report.to_brief_json(BRIEF_ANCHORS_LIMIT, false);
        obj.insert("audit".into(), compact_commit_audit(brief));
    }
}

/// Trim boilerplate metadata from auto-attached write-tool audit summaries so small-model
/// contexts stay compact while preserving all actionable fields (`passed`, `next_action`,
/// `summary`, `anchors`, `omitted`). `check_scene` retains the full `audit.brief` schema.
pub(super) fn compact_commit_audit(audit: Value) -> Value {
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
