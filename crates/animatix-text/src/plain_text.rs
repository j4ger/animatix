//! Plain-text classification and glyph-coverage helpers.

use crate::TextKind;
use crate::font_context::{DEFAULT_CODE_FONT_FAMILY, DEFAULT_MATH_FONT_FAMILY, FontContext};
use crate::math::ast::MathNode;
use crate::math::parser::parse_asciimath;

/// Returns `true` iff the string contains no markup-special characters
/// and no newlines (single-line only).
pub fn is_plain_text(content: &str) -> bool {
    !content.contains('\n')
        && !content.chars().any(|c| {
            matches!(
                c,
                '*' | '_'
                    | '$'
                    | '\\'
                    | '#'
                    | '<'
                    | '>'
                    | '~'
                    | '`'
                    | '['
                    | ']'
                    | '('
                    | ')'
                    | '{'
                    | '}'
                    | '/'
                    | '@'
            )
        })
}

/// Returns `true` iff the character is a CJK ideograph, syllabary, or punctuation mark.
pub fn is_cjk_char(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x2EFF   // CJK Radicals Supplement
        | 0x3000..=0x303F // CJK Symbols and Punctuation
        | 0x3040..=0x309F // Hiragana
        | 0x30A0..=0x30FF // Katakana
        | 0x3100..=0x312F // Bopomofo
        | 0x3200..=0x32FF // Enclosed CJK Letters and Months
        | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0xAC00..=0xD7AF // Hangul Syllables
        | 0xFF00..=0xFFEF // Halfwidth and Fullwidth Forms
        | 0x20000..=0x2FA1F // CJK Unified Ideographs Ext B..F & Compat Supp
    )
}

/// Returns `true` iff the string contains only characters in Latin script ranges
/// (Basic Latin, Latin-1 Supplement, Latin Extended-A) plus common whitespace.
/// This classification is informational; ordinary Text always uses the lightweight shaper.
pub fn is_latin_text(content: &str) -> bool {
    content.chars().all(|c| {
        let cp = c as u32;
        // Basic Latin, Latin-1 Supplement, Latin Extended-A
        cp <= 0x017F
            // Spacing modifier letters / IPA Extensions
            || (0x02B0..=0x02FF).contains(&cp)
            // General punctuation block (spaces, dashes, quotes)
            || (0x2000..=0x206F).contains(&cp)
            // Also accept the replacement character \uFFFD (common in font fallback)
            || cp == 0xFFFD
    })
}

/// Collect visible literal text from a math AST for fallback glyph checking.
fn collect_math_probe_chars(node: &MathNode, prose: &mut String, math_syms: &mut String) {
    match node {
        MathNode::Row(items) => {
            for item in items {
                collect_math_probe_chars(item, prose, math_syms);
            }
        },
        MathNode::Symbol { text, .. } | MathNode::Number(text) => math_syms.push_str(text),
        MathNode::Text(text) => prose.push_str(text),
        MathNode::Frac { num, den, .. } => {
            collect_math_probe_chars(num, prose, math_syms);
            collect_math_probe_chars(den, prose, math_syms);
        },
        MathNode::Root { index, body } => {
            if let Some(index) = index {
                collect_math_probe_chars(index, prose, math_syms);
            }
            collect_math_probe_chars(body, prose, math_syms);
        },
        MathNode::Scripts { base, sub, sup, .. } => {
            collect_math_probe_chars(base, prose, math_syms);
            if let Some(sub) = sub {
                collect_math_probe_chars(sub, prose, math_syms);
            }
            if let Some(sup) = sup {
                collect_math_probe_chars(sup, prose, math_syms);
            }
        },
        MathNode::Delimited { body, .. }
        | MathNode::Accent { body, .. }
        | MathNode::Color { body, .. }
        | MathNode::Styled { body, .. }
        | MathNode::Term { body, .. } => collect_math_probe_chars(body, prose, math_syms),
        MathNode::Matrix { rows, .. } => {
            for row in rows {
                for cell in row {
                    collect_math_probe_chars(cell, prose, math_syms);
                }
            }
        },
        MathNode::Brace { body, label, .. } => {
            collect_math_probe_chars(body, prose, math_syms);
            if let Some(label) = label {
                collect_math_probe_chars(label, prose, math_syms);
            }
        },
        MathNode::Stack { over, base, under } => {
            if let Some(over) = over {
                collect_math_probe_chars(over, prose, math_syms);
            }
            collect_math_probe_chars(base, prose, math_syms);
            if let Some(under) = under {
                collect_math_probe_chars(under, prose, math_syms);
            }
        },
        MathNode::StyleOverride { body, .. } => collect_math_probe_chars(body, prose, math_syms),
        MathNode::Aligned { rows } => {
            for row in rows {
                for cell in row {
                    collect_math_probe_chars(cell, prose, math_syms);
                }
            }
        },
        MathNode::Space(_) => {},
    }
}

fn find_uncovered(
    probe: &str,
    family: &str,
    weight: f32,
    style: &str,
    font_ctx: &FontContext,
    missing: &mut Vec<char>,
) {
    if probe.is_empty() {
        return;
    }
    let Ok(sources) =
        crate::fast_layout::resolve_faces(probe, family, weight, style, font_ctx, "coverage")
    else {
        return;
    };
    let mut iter = sources
        .iter()
        .filter_map(|source| ttf_parser::Face::parse(&source.bytes, source.face_index).ok());
    let Some(primary_face) = iter.next() else {
        return;
    };
    let mut uncovered: Vec<char> = Vec::new();
    for c in probe
        .chars()
        .filter(|c| !c.is_whitespace() && !crate::fast_layout::default_ignorable(*c))
    {
        if primary_face.glyph_index(c).is_none() && !missing.contains(&c) && !uncovered.contains(&c)
        {
            uncovered.push(c);
        }
    }
    if uncovered.is_empty() {
        return;
    }
    for face in iter {
        uncovered.retain(|&c| face.glyph_index(c).is_none());
        if uncovered.is_empty() {
            return;
        }
    }
    missing.extend(uncovered);
}

/// Characters for which the selected text path has no visible glyph.
/// Whitespace and shaping controls never produce missing-glyph diagnostics.
pub fn missing_text_glyphs(
    kind: TextKind,
    content: &str,
    family: &str,
    weight: f32,
    style: &str,
    allow_fast_path: bool,
    font_ctx: &FontContext,
) -> Vec<char> {
    let _ = allow_fast_path;
    let mut missing: Vec<char> = Vec::new();

    match kind {
        TextKind::Text => find_uncovered(content, family, weight, style, font_ctx, &mut missing),
        TextKind::Code => {
            let code_family = if family.is_empty() {
                DEFAULT_CODE_FONT_FAMILY
            } else {
                family
            };
            find_uncovered(content, code_family, weight, style, font_ctx, &mut missing);
        },
        TextKind::Math => {
            // Probe parsed prose & symbols rather than AsciiMath syntax sigils (`@`, `#`).
            if let Ok(ast) = parse_asciimath(content) {
                let mut prose = String::new();
                let mut math_syms = String::new();
                collect_math_probe_chars(&ast, &mut prose, &mut math_syms);
                find_uncovered(&prose, family, weight, style, font_ctx, &mut missing);
                let math_family = if family.is_empty() {
                    DEFAULT_MATH_FONT_FAMILY
                } else {
                    family
                };
                find_uncovered(&math_syms, math_family, 400.0, "normal", font_ctx, &mut missing);
            }
        },
    }

    missing
}
