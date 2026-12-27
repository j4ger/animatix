//! Source-only inverse viewport gizmos for the Studio preview canvas.
//!
//! Maps drag manipulations on selected actors back to surgical byte-span edits
//! in `.amx` source using a 5-tier safety matrix, UTF-8/string/comment-safe
//! byte masking, and `# Scene` scoping for multi-scene documents.

use std::ops::Range;

/// Safety tier governing whether and how a preview gizmo edit may patch source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GizmoSafetyTier {
    /// Direct numeric/tuple literal on the actor declaration (`pos: (100, 200)`).
    Tier1DirectLiteral,
    /// Relative offset preserving a named anchor (`pos: center + (dx, dy)`).
    Tier2RelativeOffset,
    /// Simple `let name = <lit>` or canonical `config { inputs: { name(..., default: <lit>) } }`.
    Tier3IndirectLiteral,
    /// Read-only: inside a layout container (`Row`/`Col`/`Grid`) or `for` loop.
    Tier4LayoutOrLoopReadOnly,
    /// Read-only: computed expression with no safe single-literal inverse.
    Tier5ComputedReadOnly,
}

/// Handle sets presented in the preview overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GizmoHandleKind {
    Translate2D,
    Resize2D,
    Rotate2D,
    OrbitAzimuth3D,
    OrbitPitch3D,
    DollyDistance3D,
}

/// A resolved source edit target for a single actor property.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GizmoBinding {
    pub(crate) label: String,
    pub(crate) property: String,
    pub(crate) tier: GizmoSafetyTier,
    /// Byte range in the original source string to replace when editable.
    pub(crate) edit_span: Option<Range<usize>>,
    /// Anchor expression prefix retained when `tier == Tier2RelativeOffset`.
    pub(crate) anchor_prefix: Option<String>,
    /// Human-readable badge for read-only tiers.
    pub(crate) read_only_badge: Option<&'static str>,
}

/// Mask string literals, raw strings, and `//` line comments with ASCII spaces
/// while keeping exact 1:1 byte length with `source`.
///
/// Multi-byte UTF-8 sequences outside strings/comments are masked to spaces only
/// when needed for ASCII delimiter scanning so byte indices stay valid UTF-8
/// boundaries in `source`.
pub(crate) fn mask_non_code_ascii(source: &str) -> Vec<u8> {
    let bytes = source.as_bytes();
    let mut masked = vec![b' '; bytes.len()];
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        // Line comment: // ... \n
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            if i < bytes.len() {
                masked[i] = b'\n';
                i += 1;
            }
            continue;
        }
        // Double-quoted string literal (handles backslash escapes).
        if b == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                if bytes[i] == b'\n' {
                    masked[i] = b'\n';
                }
                i += 1;
            }
            continue;
        }
        // Keep ASCII bytes as-is; replace multi-byte UTF-8 lead/continuation bytes with spaces.
        if b.is_ascii() {
            masked[i] = b;
            i += 1;
        } else {
            let ch_len = source[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
        }
    }
    masked
}

/// Return the byte range belonging to `# <scene_name>` in a multi-scene `.amx` file.
///
/// If `scene_name` is `None` or no `# SceneName` header exists, returns `0..source.len()`.
pub(crate) fn active_scene_byte_range(source: &str, scene_name: Option<&str>) -> Range<usize> {
    let Some(target) = scene_name.filter(|s| !s.is_empty()) else {
        return 0..source.len();
    };
    let masked = mask_non_code_ascii(source);
    let mut headers: Vec<(usize, &str)> = Vec::new();
    let mut pos = 0;
    while pos < masked.len() {
        let line_end = masked[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(masked.len(), |off| pos + off);
        let line = std::str::from_utf8(&masked[pos..line_end]).unwrap_or("");
        let trimmed = line.trim_start();
        if let Some(after_hash) = trimmed.strip_prefix('#') {
            let name = after_hash.trim_start();
            // Skip keyframe timestamps (`#0s`, `#+1s`, `#>`), match identifier scene names.
            if !name.is_empty()
                && name.as_bytes().first().is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            {
                let ident_end = name
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(name.len());
                let ident = &name[..ident_end];
                if ident != "step" {
                    headers.push((pos, ident));
                }
            }
        }
        pos = if line_end < masked.len() {
            line_end + 1
        } else {
            masked.len()
        };
    }
    if headers.is_empty() {
        return 0..source.len();
    }
    for (idx, (start, name)) in headers.iter().enumerate() {
        if *name == target {
            let end = headers.get(idx + 1).map_or(source.len(), |(s, _)| *s);
            return *start..end;
        }
    }
    0..source.len()
}

/// Return whether `label` is declared as a `Space3D` actor within `scene_name`.
pub(crate) fn is_space3d_actor_in_scene(
    source: &str,
    scene_name: Option<&str>,
    label: &str,
) -> bool {
    let range = active_scene_byte_range(source, scene_name);
    let masked = mask_non_code_ascii(&source[range.clone()]);
    let text = std::str::from_utf8(&masked).unwrap_or("");
    let needle = format!("{label}: Space3D");
    let compact = format!("{label}:Space3D");
    text.lines().any(|line| {
        let t = line.trim_start();
        t.starts_with(&needle) || t.starts_with(&compact)
    })
}

/// Return the handle set appropriate for a 2D vs `Space3D` actor.
pub(crate) fn gizmo_handles_for_actor(
    source: &str,
    scene_name: Option<&str>,
    label: &str,
) -> &'static [GizmoHandleKind] {
    if is_space3d_actor_in_scene(source, scene_name, label) {
        &[
            GizmoHandleKind::OrbitAzimuth3D,
            GizmoHandleKind::OrbitPitch3D,
            GizmoHandleKind::DollyDistance3D,
        ]
    } else {
        &[
            GizmoHandleKind::Translate2D,
            GizmoHandleKind::Resize2D,
            GizmoHandleKind::Rotate2D,
        ]
    }
}

/// Resolve how a gizmo drag on `(label, property)` maps back to `.amx` source,
/// scoped strictly to the active `# Scene` section.
pub(crate) fn resolve_actor_gizmo_binding_in_scene(
    source: &str,
    scene_name: Option<&str>,
    label: &str,
    property: &str,
) -> GizmoBinding {
    let scene_range = active_scene_byte_range(source, scene_name);
    let masked_all = mask_non_code_ascii(source);
    let scene_masked = &masked_all[scene_range.clone()];
    let scene_text = std::str::from_utf8(scene_masked).unwrap_or("");

    let Some((actor_offset, line_end, inside_container_or_loop)) =
        find_actor_decl_in_masked(scene_text, label)
    else {
        return GizmoBinding {
            label: label.to_string(),
            property: property.to_string(),
            tier: GizmoSafetyTier::Tier5ComputedReadOnly,
            edit_span: None,
            anchor_prefix: None,
            read_only_badge: Some("Computed / missing declaration"),
        };
    };

    if inside_container_or_loop {
        return GizmoBinding {
            label: label.to_string(),
            property: property.to_string(),
            tier: GizmoSafetyTier::Tier4LayoutOrLoopReadOnly,
            edit_span: None,
            anchor_prefix: None,
            read_only_badge: Some("Layout / loop managed"),
        };
    }

    let decl_abs_start = scene_range.start + actor_offset;
    let decl_abs_end = scene_range.start + line_end;
    let decl_slice = &source[decl_abs_start..decl_abs_end];

    let Some(prop_val_rel) = find_property_value_span(decl_slice, property) else {
        return GizmoBinding {
            label: label.to_string(),
            property: property.to_string(),
            tier: GizmoSafetyTier::Tier5ComputedReadOnly,
            edit_span: None,
            anchor_prefix: None,
            read_only_badge: Some("Property not authored"),
        };
    };

    let val_abs_start = decl_abs_start + prop_val_rel.start;
    let val_abs_end = decl_abs_start + prop_val_rel.end;
    let val_text = source[val_abs_start..val_abs_end].trim();

    if is_direct_literal(val_text) {
        return GizmoBinding {
            label: label.to_string(),
            property: property.to_string(),
            tier: GizmoSafetyTier::Tier1DirectLiteral,
            edit_span: Some(val_abs_start..val_abs_end),
            anchor_prefix: None,
            read_only_badge: None,
        };
    }

    if let Some((anchor, offset_rel)) = parse_relative_anchor_offset(val_text) {
        let leading_ws = source[val_abs_start..val_abs_end].len()
            - source[val_abs_start..val_abs_end].trim_start().len();
        let abs_offset_start = val_abs_start + leading_ws + offset_rel.start;
        let abs_offset_end = val_abs_start + leading_ws + offset_rel.end;
        return GizmoBinding {
            label: label.to_string(),
            property: property.to_string(),
            tier: GizmoSafetyTier::Tier2RelativeOffset,
            edit_span: Some(abs_offset_start..abs_offset_end),
            anchor_prefix: Some(anchor),
            read_only_badge: None,
        };
    }

    // Tier 3: bare identifier resolving to `let name = <lit>` or canonical `config { inputs: ... default: <lit> }`.
    if is_simple_ident(val_text) {
        if let Some(span) = find_let_literal_span(source, &scene_range, val_text)
            .or_else(|| find_config_input_default_span(source, val_text))
        {
            return GizmoBinding {
                label: label.to_string(),
                property: property.to_string(),
                tier: GizmoSafetyTier::Tier3IndirectLiteral,
                edit_span: Some(span),
                anchor_prefix: None,
                read_only_badge: None,
            };
        }
    }

    GizmoBinding {
        label: label.to_string(),
        property: property.to_string(),
        tier: GizmoSafetyTier::Tier5ComputedReadOnly,
        edit_span: None,
        anchor_prefix: None,
        read_only_badge: Some("Computed expression"),
    }
}

/// Apply a replacement literal string into `source` using a resolved [`GizmoBinding`].
pub(crate) fn apply_gizmo_edit(
    source: &str,
    binding: &GizmoBinding,
    new_literal: &str,
) -> Option<String> {
    let span = binding.edit_span.as_ref()?;
    if span.end > source.len() || span.start > span.end {
        return None;
    }
    let mut out = String::with_capacity(source.len() + new_literal.len());
    out.push_str(&source[..span.start]);
    out.push_str(new_literal);
    out.push_str(&source[span.end..]);
    Some(out)
}

fn find_actor_decl_in_masked(masked_scene: &str, label: &str) -> Option<(usize, usize, bool)> {
    let mut pos = 0;
    let mut block_stack: Vec<&'static str> = Vec::new();
    while pos < masked_scene.len() {
        let line_end = masked_scene[pos..].find('\n').map_or(masked_scene.len(), |off| pos + off);
        let line = &masked_scene[pos..line_end];
        let trimmed = line.trim_start();

        let is_layout_or_loop =
            block_stack.iter().any(|k| matches!(*k, "Row" | "Col" | "Grid" | "for"));

        if let Some(after_label) = trimmed.strip_prefix(label) {
            let after_ws = after_label.trim_start();
            if after_ws.starts_with(':') {
                return Some((pos, line_end, is_layout_or_loop));
            }
        }

        // Update block stack for `{` and `}`.
        if trimmed.contains('{') {
            let tag = if trimmed.starts_with("for ") {
                "for"
            } else if trimmed.contains(": Row") || trimmed.starts_with("Row") {
                "Row"
            } else if trimmed.contains(": Col") || trimmed.starts_with("Col") {
                "Col"
            } else if trimmed.contains(": Grid") || trimmed.starts_with("Grid") {
                "Grid"
            } else {
                "other"
            };
            for _ in trimmed.bytes().filter(|&b| b == b'{') {
                block_stack.push(tag);
            }
        }
        for _ in trimmed.bytes().filter(|&b| b == b'}') {
            block_stack.pop();
        }

        pos = if line_end < masked_scene.len() {
            line_end + 1
        } else {
            masked_scene.len()
        };
    }
    None
}

fn find_property_value_span(line: &str, property: &str) -> Option<Range<usize>> {
    let masked = mask_non_code_ascii(line);
    let text = std::str::from_utf8(&masked).ok()?;
    let bytes = text.as_bytes();
    let prop_bytes = property.as_bytes();
    let mut i = 0;
    while i + prop_bytes.len() <= bytes.len() {
        let boundary_before =
            i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        if boundary_before && &bytes[i..i + prop_bytes.len()] == prop_bytes {
            let mut j = i + prop_bytes.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b':' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                let start = j;
                let mut depth = 0i32;
                while j < bytes.len() {
                    match bytes[j] {
                        b'(' | b'[' => depth += 1,
                        b')' | b']' => depth = (depth - 1).max(0),
                        b',' | b'}' | b'{' if depth == 0 => break,
                        _ => {},
                    }
                    j += 1;
                }
                let trimmed_end = line[start..j].trim_end().len() + start;
                if trimmed_end > start {
                    return Some(start..trimmed_end);
                }
            }
        }
        i += 1;
    }
    None
}

fn is_direct_literal(val: &str) -> bool {
    if val.is_empty() {
        return false;
    }
    if val.parse::<f64>().is_ok() {
        return true;
    }
    if let Some(inner) = val.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        return inner.split(',').all(|part| part.trim().parse::<f64>().is_ok());
    }
    false
}

fn parse_relative_anchor_offset(val: &str) -> Option<(String, Range<usize>)> {
    let plus = val.find('+')?;
    let anchor = val[..plus].trim();
    if !is_simple_ident(anchor) {
        return None;
    }
    let rhs_raw = &val[plus + 1..];
    let ws = rhs_raw.len() - rhs_raw.trim_start().len();
    let rhs = rhs_raw.trim();
    if is_direct_literal(rhs) {
        let start = plus + 1 + ws;
        Some((anchor.to_string(), start..start + rhs.len()))
    } else {
        None
    }
}

fn is_simple_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn find_let_literal_span(
    source: &str,
    scene_range: &Range<usize>,
    ident: &str,
) -> Option<Range<usize>> {
    let prefix = format!("let {ident}");
    for range in [scene_range.clone(), 0..source.len()] {
        let masked = mask_non_code_ascii(&source[range.clone()]);
        let text = std::str::from_utf8(&masked).ok()?;
        let mut pos = 0;
        while pos < text.len() {
            let line_end = text[pos..].find('\n').map_or(text.len(), |off| pos + off);
            let line = &text[pos..line_end];
            let trimmed = line.trim_start();
            let indent = line.len() - trimmed.len();
            if let Some(after) = trimmed.strip_prefix(&prefix) {
                let after_ws = after.trim_start();
                if let Some(eq_rhs) = after_ws.strip_prefix('=') {
                    let rhs_raw =
                        &source[range.start + pos + indent + (trimmed.len() - eq_rhs.len())
                            ..range.start + line_end];
                    let ws = rhs_raw.len() - rhs_raw.trim_start().len();
                    let rhs_trimmed = rhs_raw.trim();
                    if is_direct_literal(rhs_trimmed) {
                        let start =
                            range.start + pos + indent + (trimmed.len() - eq_rhs.len()) + ws;
                        return Some(start..start + rhs_trimmed.len());
                    }
                }
            }
            pos = if line_end < text.len() {
                line_end + 1
            } else {
                text.len()
            };
        }
    }
    None
}

fn find_config_input_default_span(source: &str, ident: &str) -> Option<Range<usize>> {
    let masked = mask_non_code_ascii(source);
    let text = std::str::from_utf8(&masked).ok()?;
    let inputs_idx = text.find("inputs:")?;
    let after_inputs = &text[inputs_idx..];
    let mut search = 0;
    let needle = format!("{ident}(");
    while let Some(found) = after_inputs[search..].find(&needle) {
        let abs = inputs_idx + search + found;
        let line_end = text[abs..].find(')').map(|o| abs + o + 1)?;
        let entry = &source[abs..line_end];
        if let Some(def_idx) = entry.find("default:") {
            let after_def = &entry[def_idx + "default:".len()..];
            let ws = after_def.len() - after_def.trim_start().len();
            let val = after_def.trim_start();
            let end_rel = val.find([',', ')']).map_or(val.len(), |i| i);
            let lit = val[..end_rel].trim();
            if is_direct_literal(lit) {
                let start = abs + def_idx + "default:".len() + ws;
                return Some(start..start + lit.len());
            }
        }
        search += found + needle.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier1_direct_literal_utf8_safe() {
        let src = r#"title: Text("héllo — 世界")
card: Rect, size: (120, 80), pos: (100, 200)
"#;
        let binding = resolve_actor_gizmo_binding_in_scene(src, None, "card", "pos");
        assert_eq!(binding.tier, GizmoSafetyTier::Tier1DirectLiteral);
        let edited = apply_gizmo_edit(src, &binding, "(250, 300)").expect("edit succeeds");
        assert!(edited.contains("pos: (250, 300)"));
        assert!(edited.contains(r#"Text("héllo — 世界")"#));
    }

    #[test]
    fn tier2_relative_offset_preserves_center_anchor() {
        let src = "card: Rect, size: (100, 60), pos: center + (20, -10)\n";
        let binding = resolve_actor_gizmo_binding_in_scene(src, None, "card", "pos");
        assert_eq!(binding.tier, GizmoSafetyTier::Tier2RelativeOffset);
        assert_eq!(binding.anchor_prefix.as_deref(), Some("center"));
        let edited = apply_gizmo_edit(src, &binding, "(50, 15)").expect("edit succeeds");
        assert_eq!(edited, "card: Rect, size: (100, 60), pos: center + (50, 15)\n");
    }

    #[test]
    fn tier3_let_and_config_inputs_default_patching() {
        let src_let = "let base_x = 120\ncard: Rect, x: base_x\n";
        let b_let = resolve_actor_gizmo_binding_in_scene(src_let, None, "card", "x");
        assert_eq!(b_let.tier, GizmoSafetyTier::Tier3IndirectLiteral);
        assert_eq!(
            apply_gizmo_edit(src_let, &b_let, "320").unwrap(),
            "let base_x = 320\ncard: Rect, x: base_x\n"
        );

        let src_cfg = r#"config {
    inputs: {
        gap(type: Number, default: 24)
    }
}
card: Rect, x: gap
"#;
        let b_cfg = resolve_actor_gizmo_binding_in_scene(src_cfg, None, "card", "x");
        assert_eq!(b_cfg.tier, GizmoSafetyTier::Tier3IndirectLiteral);
        let edited = apply_gizmo_edit(src_cfg, &b_cfg, "48").unwrap();
        assert!(edited.contains("default: 48)"));
    }

    #[test]
    fn tier4_layout_and_computed_expressions_are_read_only() {
        let src_layout = "grid: Row {\n    item: Rect, pos: (10, 20)\n}\n";
        let b_layout = resolve_actor_gizmo_binding_in_scene(src_layout, None, "item", "pos");
        assert_eq!(b_layout.tier, GizmoSafetyTier::Tier4LayoutOrLoopReadOnly);
        assert!(b_layout.edit_span.is_none());

        let src_expr = "card: Rect, x: sin(t) * 100\n";
        let b_expr = resolve_actor_gizmo_binding_in_scene(src_expr, None, "card", "x");
        assert_eq!(b_expr.tier, GizmoSafetyTier::Tier5ComputedReadOnly);
        assert!(b_expr.edit_span.is_none());
    }

    #[test]
    fn handles_differ_between_2d_and_space3d() {
        let src = "flat: Rect, size: (100, 100)\nstage: Space3D, size: (400, 400)\n";
        assert_eq!(
            gizmo_handles_for_actor(src, None, "flat"),
            &[
                GizmoHandleKind::Translate2D,
                GizmoHandleKind::Resize2D,
                GizmoHandleKind::Rotate2D
            ]
        );
        assert_eq!(
            gizmo_handles_for_actor(src, None, "stage"),
            &[
                GizmoHandleKind::OrbitAzimuth3D,
                GizmoHandleKind::OrbitPitch3D,
                GizmoHandleKind::DollyDistance3D
            ]
        );
    }

    #[test]
    fn multi_scene_scoping_patches_active_scene_only() {
        let src = "\
# Intro
card: Rect, pos: (10, 20)

# Outro
card: Rect, pos: (10, 20)
";
        let binding = resolve_actor_gizmo_binding_in_scene(src, Some("Outro"), "card", "pos");
        assert_eq!(binding.tier, GizmoSafetyTier::Tier1DirectLiteral);
        let edited = apply_gizmo_edit(src, &binding, "(500, 600)").unwrap();
        assert_eq!(
            edited,
            "\
# Intro
card: Rect, pos: (10, 20)

# Outro
card: Rect, pos: (500, 600)
"
        );
    }
}
