//! Exact `search`/`replace` patch engine for `.amx` source files.
//!
//! Normalizes CRLF line endings to LF before matching, enforces unique matches
//! by default, and returns closest-line hints when a hunk fails to match.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// One exact search/replace edit hunk.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PatchHunk {
    /// Exact text to locate in the source file.
    pub search: String,
    /// Replacement text.
    pub replace: String,
    /// When `true`, replace every occurrence instead of requiring a unique match.
    #[serde(default)]
    pub replace_all: bool,
}

/// Successful patch application result.
#[derive(Debug, Clone)]
pub struct PatchOutcome {
    /// Patched full source content (LF-normalized).
    pub patched: String,
    /// Number of replacements performed across all hunks.
    pub replacements: usize,
    /// Earliest 1-based line number actually modified (if any text changed).
    pub first_changed_line: Option<usize>,
    /// Compact unified-style diff summary for the caller.
    pub diff: String,
}

/// Errors produced while applying one or more patch hunks.
#[derive(Debug, Error)]
pub enum PatchError {
    #[error("patch hunks list cannot be empty")]
    EmptyHunks,
    #[error("hunk #{index}: `search` string cannot be empty")]
    EmptySearch { index: usize },
    #[error("hunk #{index}: `search` text not found.{hint}")]
    NotFound { index: usize, hint: String },
    #[error(
        "hunk #{index}: `search` matched {count} locations; add more surrounding context or set `replace_all: true`"
    )]
    Ambiguous { index: usize, count: usize },
}

/// Normalize CRLF/CR line endings to LF.
pub fn normalize_lf(input: &str) -> String {
    if input.contains('\r') {
        input.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        input.to_string()
    }
}

/// Apply `hunks` sequentially to `source` and return the patched result and diff summary.
pub fn apply_hunks(source: &str, hunks: &[PatchHunk]) -> Result<PatchOutcome, PatchError> {
    if hunks.is_empty() {
        return Err(PatchError::EmptyHunks);
    }

    let original = normalize_lf(source);
    let mut current = original.clone();
    let mut total_replacements = 0usize;

    for (idx, hunk) in hunks.iter().enumerate() {
        let search = normalize_lf(&hunk.search);
        let replace = normalize_lf(&hunk.replace);
        if search.is_empty() {
            return Err(PatchError::EmptySearch { index: idx + 1 });
        }

        let matches: Vec<usize> = current.match_indices(&search).map(|(pos, _)| pos).collect();
        match matches.len() {
            0 => {
                let hint = closest_line_hint(&current, &search);
                return Err(PatchError::NotFound {
                    index: idx + 1,
                    hint,
                });
            },
            n if n > 1 && !hunk.replace_all => {
                return Err(PatchError::Ambiguous {
                    index: idx + 1,
                    count: n,
                });
            },
            n => {
                if search == replace {
                    continue;
                }
                let first_pos = matches[0];
                current = if hunk.replace_all {
                    current.replace(&search, &replace)
                } else {
                    let mut next =
                        String::with_capacity(current.len() - search.len() + replace.len());
                    next.push_str(&current[..first_pos]);
                    next.push_str(&replace);
                    next.push_str(&current[first_pos + search.len()..]);
                    next
                };
                total_replacements += n;
            },
        }
    }

    let (first_changed_line, diff) = build_compact_diff(&original, &current);

    Ok(PatchOutcome {
        patched: current,
        replacements: total_replacements,
        first_changed_line,
        diff,
    })
}

fn closest_line_hint(source: &str, search: &str) -> String {
    let first_needle = search.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    if first_needle.is_empty() {
        return String::new();
    }

    let mut best: Option<(usize, usize, &str)> = None;
    for (idx, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        let score = shared_token_score(trimmed, first_needle);
        if score > 0 && best.is_none_or(|(best_score, _, _)| score > best_score) {
            best = Some((score, idx + 1, line));
        }
    }

    match best {
        Some((_, line_no, line)) => {
            format!(" Closest line is L{line_no}: `{}`", line.trim())
        },
        None => String::new(),
    }
}

fn shared_token_score(a: &str, b: &str) -> usize {
    if a == b {
        return 1000;
    }
    if a.contains(b) || b.contains(a) {
        return 500;
    }
    let a_tokens: Vec<&str> = a.split(|c: char| !c.is_alphanumeric() && c != '_').collect();
    let b_tokens: Vec<&str> = b.split(|c: char| !c.is_alphanumeric() && c != '_').collect();
    b_tokens.iter().filter(|tok| !tok.is_empty() && a_tokens.contains(tok)).count()
}

fn build_compact_diff(before: &str, after: &str) -> (Option<usize>, String) {
    let before_lines: Vec<&str> = before.lines().collect();
    let after_lines: Vec<&str> = after.lines().collect();

    let mut prefix = 0usize;
    let min_len = before_lines.len().min(after_lines.len());
    while prefix < min_len && before_lines[prefix] == after_lines[prefix] {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix + prefix < min_len
        && before_lines[before_lines.len() - 1 - suffix]
            == after_lines[after_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let before_end = before_lines.len() - suffix;
    let after_end = after_lines.len() - suffix;
    if prefix == before_end && prefix == after_end {
        return (None, String::from("(no changes)"));
    }

    let mut out = format!(
        "@@ -{},{} +{},{} @@\n",
        prefix + 1,
        before_end - prefix,
        prefix + 1,
        after_end - prefix
    );
    for line in &before_lines[prefix..before_end] {
        out.push('-');
        out.push_str(line);
        out.push('\n');
    }
    for line in &after_lines[prefix..after_end] {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    (Some(prefix + 1), out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_unique_hunk_and_normalizes_crlf() {
        let src = "title: Text { text: \"Old\" }\r\n#0.0s\r\ntitle { opacity: 1 }\r\n";
        let outcome = apply_hunks(
            src,
            &[PatchHunk {
                search: "text: \"Old\"".into(),
                replace: "text: \"New\"".into(),
                replace_all: false,
            }],
        )
        .unwrap();
        assert!(outcome.patched.contains("text: \"New\""));
        assert!(!outcome.patched.contains('\r'));
        assert_eq!(outcome.replacements, 1);
        assert_eq!(outcome.first_changed_line, Some(1));
        assert!(outcome.diff.contains("-title: Text { text: \"Old\" }"));
        assert!(outcome.diff.contains("+title: Text { text: \"New\" }"));
    }

    #[test]
    fn no_op_hunk_reports_zero_replacements_and_none_changed_line() {
        let src = "line1\nline2\n";
        let outcome = apply_hunks(
            src,
            &[PatchHunk {
                search: "line2".into(),
                replace: "line2".into(),
                replace_all: false,
            }],
        )
        .unwrap();
        assert_eq!(outcome.replacements, 0);
        assert_eq!(outcome.first_changed_line, None);
    }

    #[test]
    fn rejects_ambiguous_match_unless_replace_all() {
        let src = "a: Rect { fill: red }\nb: Rect { fill: red }\n";
        let err = apply_hunks(
            src,
            &[PatchHunk {
                search: "fill: red".into(),
                replace: "fill: blue".into(),
                replace_all: false,
            }],
        )
        .unwrap_err();
        assert!(matches!(err, PatchError::Ambiguous { index: 1, count: 2 }));

        let ok = apply_hunks(
            src,
            &[PatchHunk {
                search: "fill: red".into(),
                replace: "fill: blue".into(),
                replace_all: true,
            }],
        )
        .unwrap();
        assert_eq!(ok.replacements, 2);
        assert!(!ok.patched.contains("red"));
    }

    #[test]
    fn returns_closest_line_hint_on_miss() {
        let src = "title: Text { text: \"Hello\", size: 48 }\n";
        let err = apply_hunks(
            src,
            &[PatchHunk {
                search: "title: Text { text: \"World\", size: 48 }".into(),
                replace: "title: Text { text: \"New\", size: 48 }".into(),
                replace_all: false,
            }],
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Closest line is L1"), "unexpected error: {msg}");
    }
}
