//! Scene-scoped narration anchor preservation guard for MCP source mutations.
//!
//! Protects authored `///` narration paragraphs and `#narration@__narration_v2_*`
//! anchors from accidental deletion, count drops, or fingerprint-breaking edits
//! unless the caller explicitly sets `allow_drop_narration: true`.

use std::collections::BTreeMap;

use super::{AnchorKey, NarrationParagraph, decode_anchor, paragraphs};

/// Details of narration anchors damaged by a proposed edit.
#[derive(Debug, Clone)]
pub struct NarrationViolation {
    /// Encoded `#narration@__narration_v2_*` anchor names whose count dropped in the proposed edit.
    pub removed_anchors: Vec<String>,
    /// Encoded anchors whose referenced `///` paragraph fingerprint no longer resolves.
    pub broken_paragraph_anchors: Vec<String>,
}

impl NarrationViolation {
    /// Human-readable explanation of the narration anchors damaged by the proposed edit.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.removed_anchors.is_empty() {
            parts.push(format!("{} narration anchor(s) removed", self.removed_anchors.len()));
        }
        if !self.broken_paragraph_anchors.is_empty() {
            parts.push(format!(
                "{} narration anchor(s) invalidated by `///` prose edit",
                self.broken_paragraph_anchors.len()
            ));
        }
        format!(
            "Narration protection rejected this edit: {}. Preserve `#narration@__narration_v2_*` anchors and `///` prose verbatim, or pass `allow_drop_narration: true` if intentional.",
            parts.join("; ")
        )
    }
}

/// Verify that all narration anchors in `before` remain intact (including multiplicity)
/// and bound to a matching `///` paragraph within the same scene in `after`.
pub fn check_narration_preservation(before: &str, after: &str) -> Result<(), NarrationViolation> {
    let before_anchors = extract_scene_scoped_anchors(before);
    if before_anchors.is_empty() {
        return Ok(());
    }

    let after_anchors = extract_scene_scoped_anchors(after);
    let mut removed_anchors = Vec::new();
    for ((scene, token), &before_count) in &before_anchors {
        let after_count = after_anchors.get(&(scene.clone(), token.clone())).copied().unwrap_or(0);
        if after_count < before_count {
            removed_anchors.push(format_scoped(scene.as_deref(), token));
        }
    }

    let before_paragraphs = paragraphs(before);
    let after_paragraphs = paragraphs(after);
    let mut broken_paragraph_anchors = Vec::new();

    for (scene, token) in before_anchors.keys() {
        if !after_anchors.contains_key(&(scene.clone(), token.clone())) {
            continue;
        }
        let Some(key) = decode_anchor(token) else {
            continue;
        };
        let matched_before = matches_in_scene(&key, scene.as_deref(), &before_paragraphs);
        if matched_before && !matches_in_scene(&key, scene.as_deref(), &after_paragraphs) {
            broken_paragraph_anchors.push(format_scoped(scene.as_deref(), token));
        }
    }

    if removed_anchors.is_empty() && broken_paragraph_anchors.is_empty() {
        Ok(())
    } else {
        Err(NarrationViolation {
            removed_anchors,
            broken_paragraph_anchors,
        })
    }
}

fn format_scoped(scene: Option<&str>, token: &str) -> String {
    match scene {
        Some(name) => format!("{name}:{token}"),
        None => token.to_string(),
    }
}

fn matches_in_scene(key: &AnchorKey, scene: Option<&str>, list: &[NarrationParagraph]) -> bool {
    list.iter().any(|p| p.scene.as_deref() == scene && key.matches_paragraph(p))
}

/// Extract `#narration@__narration_v2_*` markers with scene scope and multiplicity,
/// ignoring raw substrings inside comments (`//`, `///`).
fn extract_scene_scoped_anchors(source: &str) -> BTreeMap<(Option<String>, String), usize> {
    const PREFIX: &str = "#narration@__narration_v2_";
    let mut counts: BTreeMap<(Option<String>, String), usize> = BTreeMap::new();
    let mut current_scene: Option<String> = None;

    for raw_line in source.lines() {
        let trimmed = raw_line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        // Detect top-level `# SceneName` declarations (not `#0s`, `#+`, `#>`, `#narration@...`).
        if let Some(scene_name) = parse_scene_header_line(trimmed) {
            current_scene = Some(scene_name);
        }
        let code_part = strip_inline_comment(trimmed);
        let mut rest = code_part;
        while let Some(pos) = rest.find(PREFIX) {
            let after_at = &rest[pos + "#narration@".len()..];
            let end = after_at
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(after_at.len());
            let token = &after_at[..end];
            if decode_anchor(token).is_some() {
                *counts.entry((current_scene.clone(), token.to_string())).or_insert(0) += 1;
            }
            rest = &after_at[end..];
        }
    }
    counts
}

fn parse_scene_header_line(trimmed: &str) -> Option<String> {
    let after_hash = trimmed.strip_prefix('#')?;
    if !after_hash.starts_with(' ') && !after_hash.starts_with('\t') {
        return None;
    }
    let name = after_hash.trim();
    if name.is_empty() || !name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
    {
        return None;
    }
    let ident: String =
        name.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    (!ident.is_empty()).then_some(ident)
}

fn strip_inline_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    let bytes = line.as_bytes();
    for i in 0..bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        if b == b'"' {
            in_string = true;
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            return &line[..i];
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::narration::{AnchorEdge, NarrationAnchor, encode_anchor};

    fn sample_anchor(paragraph: &str) -> String {
        encode_anchor(&NarrationAnchor {
            paragraph: paragraph.to_string(),
            paragraph_occurrence: 1,
            phrase: None,
            phrase_occurrence: 1,
            edge: AnchorEdge::Start,
        })
        .expect("valid anchor")
    }

    #[test]
    fn allows_unrelated_edit_when_narration_intact() {
        let anchor = sample_anchor("Welcome to Animatix.");
        let before = format!(
            "/// Welcome to Animatix.\ntitle: Text(\"Old\")\n#narration@{anchor}\ntitle.opacity = 1\n"
        );
        let after = before.replace("Old", "New");
        assert!(check_narration_preservation(&before, &after).is_ok());
    }

    #[test]
    fn rejects_deleted_duplicate_anchor_and_comment_spoofing() {
        let anchor = sample_anchor("Welcome to Animatix.");
        let before = format!(
            "/// Welcome to Animatix.\n#narration@{anchor}\na.opacity = 1\n#narration@{anchor}\nb.opacity = 1\n"
        );
        let after = format!(
            "/// Welcome to Animatix.\n#narration@{anchor}\na.opacity = 1\n// #narration@{anchor}\nb.opacity = 1\n"
        );
        let err = check_narration_preservation(&before, &after).unwrap_err();
        assert_eq!(err.removed_anchors, vec![anchor]);
    }

    #[test]
    fn rejects_scene_scoped_prose_edit_even_when_other_scene_matches() {
        let anchor = sample_anchor("Welcome.");
        let before = format!(
            "# SceneA\n/// Welcome.\n#narration@{anchor}\na.opacity = 1\n\n# SceneB\n/// Welcome.\n"
        );
        let after = format!(
            "# SceneA\n/// Edited.\n#narration@{anchor}\na.opacity = 1\n\n# SceneB\n/// Welcome.\n"
        );
        let err = check_narration_preservation(&before, &after).unwrap_err();
        assert_eq!(err.broken_paragraph_anchors, vec![format!("SceneA:{anchor}")]);
    }
}
