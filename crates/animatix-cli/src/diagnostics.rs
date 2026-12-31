use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode};
use clap::ValueEnum;

/// Output format for diagnostic reporting.
#[derive(Clone, Copy, ValueEnum, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    /// Human-readable text output
    Text,
    /// Structured JSON output
    Json,
}

/// Report module-load failures through the same stdout schema as semantic
/// diagnostics. Entry source text turns parse spans into full ranges.
pub fn module_error_diagnostics(
    err: &animatix_syntax::module::ModuleError,
    source: &str,
) -> Vec<Diagnostic> {
    err.to_diagnostics(Some(source), None, DiagnosticCode::ParseError)
}

/// Fold low-priority hints (e.g. an unreferenced actor still renders) from
/// text reports. Keep their count and leave JSON complete.
pub fn fold_hints(
    diagnostics: &[animatix_analyzer::Diagnostic],
) -> (Vec<&animatix_analyzer::Diagnostic>, usize) {
    let shown: Vec<&animatix_analyzer::Diagnostic> = diagnostics
        .iter()
        .filter(|d| d.severity != animatix_analyzer::DiagnosticSeverity::Hint)
        .collect();
    (shown.clone(), diagnostics.len() - shown.len())
}

/// Resolve actor declarations for spanless track-table diagnostics, such as
/// `never-revealed`.
pub fn resolve_build_diagnostic_positions(
    diagnostics: &mut [Diagnostic],
    analyzer: &animatix_analyzer::Analyzer,
) {
    for diagnostic in diagnostics.iter_mut() {
        if diagnostic.location.line.is_some() {
            continue;
        }
        let Some(label) = build_diagnostic_actor(diagnostic) else {
            continue;
        };
        let Some((line, col, end_line, end_col)) = analyzer.declaration_range(label.as_ref())
        else {
            continue;
        };
        // Diagnostics are 1-based on this side; the analyzer reports 0-based.
        diagnostic.location.line = Some(line + 1);
        diagnostic.location.column = Some(col + 1);
        diagnostic.location.end_line = Some(end_line + 1);
        diagnostic.location.end_col = Some(end_col + 1);
    }
}

/// Actor label for build diagnostics. Older producers still encode it
/// in the canonical message.
pub(crate) fn build_diagnostic_actor(diagnostic: &Diagnostic) -> Option<std::borrow::Cow<'_, str>> {
    if diagnostic.presentation.as_ref().is_some_and(|message| message.actor_subject()) {
        return diagnostic.location.subject.as_deref().map(std::borrow::Cow::Borrowed);
    }
    backticked_label(&diagnostic.message).map(std::borrow::Cow::Owned)
}

/// Extract the first `` `label` `` from a diagnostic message.
pub fn backticked_label(message: &str) -> Option<String> {
    let start = message.find('`')? + 1;
    let rest = &message[start..];
    let end = rest.find('`')?;
    let label = &rest[..end];
    (!label.is_empty() && !label.contains(' ')).then(|| label.to_string())
}

/// Shared diagnostic JSON schema; `phase` distinguishes build and analyzer.
pub fn diagnostic_to_json(d: &Diagnostic) -> serde_json::Value {
    let mut value = serde_json::json!({
        "line": d.location.line,
        "col": d.location.column,
        "end_line": d.location.end_line,
        "end_col": d.location.end_col,
        "message": d.message,
        "code": d.code.to_string(),
        "severity": d.severity.to_string(),
        "phase": d.phase.to_string(),
    });
    if let Some(path) = &d.location.path {
        value["file"] = serde_json::json!(path);
    }
    if let Some(scene) = &d.scene {
        value["scene"] = serde_json::json!(scene);
    }
    if let Some(previous) = &d.previous_declaration {
        value["previous_declaration"] = serde_json::json!({
            "file": previous.path,
            "line": previous.line,
            "col": previous.column,
            "end_line": previous.end_line,
            "end_col": previous.end_col,
        });
    }
    value
}

/// Semantic diagnostics use the same 1-based keys as [`diagnostic_to_json`].
pub fn semantic_diagnostic_to_json(d: &animatix_analyzer::Diagnostic) -> serde_json::Value {
    serde_json::json!({
        "line": d.line + 1,
        "col": d.col + 1,
        "end_line": d.end_line + 1,
        "end_col": d.end_col + 1,
        "message": d.message,
        "code": d.code.as_deref(),
        "severity": format!("{:?}", d.severity).to_lowercase(),
        "phase": "build",
    })
}

/// Attach an actionable `hint` field to a serialized diagnostic JSON object when
/// a common authoring mistake is detected.
pub fn attach_diagnostic_hint(entry: &mut serde_json::Value, source: Option<&str>) {
    let Some(obj) = entry.as_object_mut() else {
        return;
    };
    if obj.contains_key("hint") {
        return;
    }
    let code = obj.get("code").and_then(serde_json::Value::as_str).unwrap_or("");
    let message = obj.get("message").and_then(serde_json::Value::as_str).unwrap_or("");
    let line_num = obj.get("line").and_then(serde_json::Value::as_u64).map(|n| n as usize);
    if let Some(hint_text) = diagnostic_hint(code, message, line_num, source) {
        obj.insert("hint".into(), serde_json::json!(hint_text));
    }
}

/// Compute a targeted authoring hint for a diagnostic, shared by CLI `check` and MCP.
pub fn diagnostic_hint(
    code: &str,
    message: &str,
    line_num: Option<usize>,
    source: Option<&str>,
) -> Option<String> {
    match code {
        "UnsupportedAssignmentProperty" | "unsupported-assignment-property" => {
            hint_for_unsupported_assignment(message).map(str::to_string)
        },
        "ParseError" | "parse-error" => source.and_then(|src| {
            if let Some(ternary_line) = find_ternary_operator_line(src) {
                return Some(format!(
                    "Line {ternary_line} uses '?' — Animatix does not have ternary 'cond ? a : b'; use 'if cond {{ a }} else {{ b }}' instead."
                ));
            }
            line_num
                .and_then(|ln| ln.checked_sub(1).and_then(|i| src.lines().nth(i)))
                .and_then(hint_for_parse_error_line)
                .map(str::to_string)
        }),
        _ => None,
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
        "angle" | "rotation" | "rotate_deg" => Some(
            "Use `rotate` (in radians, e.g. `45deg` or `pi / 4`) or the `rotate(target, by: ...)` action instead of `angle`/`rotation`/`rotate_deg`.",
        ),
        _ => None,
    }
}

/// Scan full source outside comments and string literals for C/JS-style `cond ? a : b`
/// ternary expressions, returning the 1-based line number of the first match.
fn find_ternary_operator_line(source: &str) -> Option<usize> {
    let mut in_string = false;
    let mut escaped = false;
    for (idx, line) in source.lines().enumerate() {
        let bytes = line.as_bytes();
        let mut i = 0;
        let mut saw_question = false;
        while i < bytes.len() {
            let b = bytes[i];
            if in_string {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_string = false;
                }
                i += 1;
                continue;
            }
            if b == b'"' {
                in_string = true;
                i += 1;
                continue;
            }
            if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                break;
            }
            if b == b'?' {
                saw_question = true;
            } else if b == b':' && saw_question {
                return Some(idx + 1);
            }
            i += 1;
        }
    }
    None
}

fn hint_for_parse_error_line(line: &str) -> Option<&'static str> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("pub ")
        || trimmed.starts_with("component ")
        || trimmed.starts_with("fn ")
        || trimmed.starts_with("type ")
        || trimmed.starts_with("export ")
        || trimmed.starts_with("inputs")
    {
        return None;
    }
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

#[cfg(test)]
mod hint_tests {
    use super::*;

    #[test]
    fn parse_error_detects_ternary_operator_anywhere_in_source() {
        let src =
            "pub component Foo(title: Str) {\n  let c = active ? 1 : 0\n  t: Text(title)\n}\n";
        let hint = diagnostic_hint("ParseError", "expected ... found 'pub'", Some(1), Some(src))
            .expect("ternary hint");
        assert!(hint.contains("Line 2"), "expected line 2 in hint: {hint}");
        assert!(hint.contains("if cond { a } else { b }"), "expected if/else guidance: {hint}");
    }

    #[test]
    fn parse_error_ignores_question_mark_in_strings_and_comments_and_skips_component_header() {
        let src = "pub component Card(title: Str = \"why? : ok\") {\n  // maybe ? a : b\n  t: Text(title)\n}\n";
        let hint = diagnostic_hint("ParseError", "expected ... found 'pub'", Some(1), Some(src));
        assert!(
            hint.is_none(),
            "component signature must not trigger false-positive Arrow or ternary hint, got: {hint:?}"
        );
    }
}
