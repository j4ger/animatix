//! Math font resolution, fallback discovery, and AST character collection.

use animatix_core::error::RenderError;

use super::{DEFAULT_MATH_FONT_FAMILY, MathFaces, MathMetrics};
use crate::fast_layout::default_ignorable;
use crate::font_context::{
    BUNDLED_FONTS, FontContext, FontFaceData, bundled_face, bundled_face_data, resolve_font_family,
};
use crate::math::ast::{AccentKind, MathNode, MathVariant};
use crate::math::symbols::map_math_alphanumeric;
use crate::request::TextStyle;

/// Owned math + fallback font sources resolved for one math compilation.
pub(crate) struct MathFontBundle {
    pub faces: Vec<FontFaceData>,
    pub body_family: String,
    pub body_weight: f32,
    pub body_style: String,
}

impl MathFontBundle {
    /// Resolve the math font (preferring `style.font_family` if it has an OpenType
    /// `MATH` table, otherwise `"Fira Math"`) plus fallback faces for any glyphs
    /// absent from the primary math face.
    pub fn resolve(
        style: &TextStyle<'_>,
        font_ctx: &FontContext,
        ast: &MathNode,
    ) -> Result<Self, RenderError> {
        let math_face = resolve_math_face(style, font_ctx)?;
        let body_family = resolve_font_family(style.font_family, font_ctx);
        let mut faces = vec![math_face];
        let primary_ttf =
            ttf_parser::Face::parse(&faces[0].bytes, faces[0].face_index).map_err(|_| {
                RenderError::TextCompilation("Failed to parse primary math font".into())
            })?;

        let mut needed = Vec::new();
        collect_ast_chars(ast, None, false, &mut needed);
        let mut uncovered: Vec<char> = needed
            .into_iter()
            .filter(|&ch| {
                !ch.is_whitespace()
                    && !default_ignorable(ch)
                    && primary_ttf.glyph_index(ch).is_none()
                    && math_char_fallback(ch).is_none_or(|fb| primary_ttf.glyph_index(fb).is_none())
            })
            .collect();

        if !uncovered.is_empty() {
            append_fallback_faces(
                &mut faces,
                &mut uncovered,
                &body_family,
                style.font_weight,
                style.font_style,
                font_ctx,
            );
        }
        Ok(Self {
            faces,
            body_family,
            body_weight: style.font_weight,
            body_style: style.font_style.to_string(),
        })
    }

    pub fn parse(&self) -> Result<MathFaces<'_>, RenderError> {
        let mut parsed = Vec::with_capacity(self.faces.len());
        for source in &self.faces {
            let face = ttf_parser::Face::parse(&source.bytes, source.face_index).map_err(|_| {
                RenderError::TextCompilation(format!(
                    "Failed to parse math font '{}'",
                    source.family
                ))
            })?;
            parsed.push(face);
        }
        let metrics = MathMetrics::from_face(&parsed[0]);
        let rb_math = rustybuzz::Face::from_slice(&self.faces[0].bytes, self.faces[0].face_index);
        Ok(MathFaces {
            faces: parsed,
            rb_math,
            metrics,
        })
    }
}

fn lookup_family_face(
    family: &str,
    weight: f32,
    style: &str,
    font_ctx: &FontContext,
) -> Option<FontFaceData> {
    if let Some(face) = font_ctx.registered_face_data(family, weight, style) {
        return Some(face);
    }
    if font_ctx.include_bundled
        && let Some(bf) = bundled_face(family, weight, style)
    {
        return Some(bundled_face_data(bf));
    }
    font_ctx.load_face_data(family, weight, style)
}

fn resolve_math_face(
    style: &TextStyle<'_>,
    font_ctx: &FontContext,
) -> Result<FontFaceData, RenderError> {
    if !style.font_family.is_empty()
        && let Some(candidate) =
            lookup_family_face(style.font_family, style.font_weight, style.font_style, font_ctx)
        && ttf_parser::Face::parse(&candidate.bytes, candidate.face_index)
            .is_ok_and(|face| face.tables().math.is_some())
    {
        return Ok(candidate);
    }
    if let Some(face) = lookup_family_face(DEFAULT_MATH_FONT_FAMILY, 400.0, "normal", font_ctx)
        && ttf_parser::Face::parse(&face.bytes, face.face_index).is_ok()
    {
        return Ok(face);
    }
    Err(RenderError::TextCompilation(format!(
        "Failed to load math font '{}' for Math layout",
        DEFAULT_MATH_FONT_FAMILY
    )))
}

fn append_fallback_faces(
    faces: &mut Vec<FontFaceData>,
    uncovered: &mut Vec<char>,
    body_family: &str,
    weight: f32,
    style: &str,
    font_ctx: &FontContext,
) {
    let mut try_push = |candidate: FontFaceData, uncovered: &mut Vec<char>| {
        if let Ok(parsed) = ttf_parser::Face::parse(&candidate.bytes, candidate.face_index) {
            let before = uncovered.len();
            uncovered.retain(|&ch| parsed.glyph_index(ch).is_none());
            if uncovered.len() < before {
                faces.push(candidate);
            }
        }
    };
    if let Some(body) = lookup_family_face(body_family, weight, style, font_ctx) {
        try_push(body, uncovered);
    }
    for loaded in font_ctx.loaded_faces() {
        if uncovered.is_empty() {
            return;
        }
        try_push(loaded, uncovered);
    }
    if font_ctx.include_bundled {
        for bf in BUNDLED_FONTS {
            if uncovered.is_empty() {
                return;
            }
            try_push(bundled_face_data(bf), uncovered);
        }
    }
    for ch in std::mem::take(uncovered) {
        if let Some(fb) = font_ctx.fallback_face_for_char(ch) {
            try_push(fb, &mut vec![ch]);
        }
    }
}

fn collect_ast_chars(
    node: &MathNode,
    active_variant: Option<MathVariant>,
    in_accent: bool,
    out: &mut Vec<char>,
) {
    match node {
        MathNode::Row(items) => {
            for item in items {
                collect_ast_chars(item, active_variant, in_accent, out);
            }
        },
        MathNode::Symbol { text, variant, .. } => {
            let eff = active_variant.unwrap_or(*variant);
            for ch in text.chars() {
                out.push(map_math_alphanumeric(ch, eff));
                out.push(ch);
                if in_accent {
                    if ch == 'i' {
                        out.extend(['\u{0131}', '\u{1D6A4}']);
                    } else if ch == 'j' {
                        out.extend(['\u{0237}', '\u{1D6A5}']);
                    }
                }
            }
        },
        MathNode::Number(s) => {
            for ch in s.chars() {
                if let Some(v) = active_variant {
                    out.push(map_math_alphanumeric(ch, v));
                }
                out.push(ch);
            }
        },
        MathNode::Text(_) => {}, // Shaped via fast_layout with body font.
        MathNode::Frac { num, den, .. } => {
            collect_ast_chars(num, active_variant, false, out);
            collect_ast_chars(den, active_variant, false, out);
        },
        MathNode::Root { index, body } => {
            out.push('\u{221A}');
            if let Some(idx) = index {
                collect_ast_chars(idx, active_variant, false, out);
            }
            collect_ast_chars(body, active_variant, false, out);
        },
        MathNode::Scripts { base, sub, sup, .. } => {
            collect_ast_chars(base, active_variant, in_accent, out);
            if let Some(s) = sub {
                collect_ast_chars(s, active_variant, false, out);
            }
            if let Some(s) = sup {
                collect_ast_chars(s, active_variant, false, out);
            }
        },
        MathNode::Delimited { left, body, right } => {
            out.extend(left.iter().copied());
            collect_ast_chars(body, active_variant, false, out);
            out.extend(right.iter().copied());
        },
        MathNode::Accent { kind, body } => {
            if let Some((primary, _, _)) = accent_glyph_chars(*kind) {
                out.push(primary);
            }
            let top_accent = accent_glyph_chars(*kind).is_some();
            collect_ast_chars(body, active_variant, top_accent, out);
        },
        MathNode::Color { body, .. }
        | MathNode::Term { body, .. }
        | MathNode::StyleOverride { body, .. } => {
            collect_ast_chars(body, active_variant, in_accent, out);
        },
        MathNode::Styled { variant, body } => {
            collect_ast_chars(body, Some(*variant), in_accent, out);
        },
        MathNode::Matrix { rows, left, right } => {
            out.extend(left.iter().copied());
            for row in rows {
                for cell in row {
                    collect_ast_chars(cell, active_variant, false, out);
                }
            }
            out.extend(right.iter().copied());
        },
        MathNode::Brace { body, label, .. } => {
            collect_ast_chars(body, active_variant, false, out);
            if let Some(lbl) = label {
                collect_ast_chars(lbl, active_variant, false, out);
            }
        },
        MathNode::Stack { over, base, under } => {
            if let Some(o) = over {
                collect_ast_chars(o, active_variant, false, out);
            }
            collect_ast_chars(base, active_variant, false, out);
            if let Some(u) = under {
                collect_ast_chars(u, active_variant, false, out);
            }
        },
        MathNode::Aligned { rows } => {
            for row in rows {
                for cell in row {
                    collect_ast_chars(cell, active_variant, false, out);
                }
            }
        },
        MathNode::Space(_) => {},
    }
}

/// Primary Unicode combining mark, fallback char, and wide flag for glyph accents.
/// Returns `None` for rule-based `Overline`, `Underline`, and `Cancel`.
pub(crate) fn accent_glyph_chars(kind: AccentKind) -> Option<(char, char, bool)> {
    Some(match kind {
        AccentKind::Hat => ('\u{0302}', '^', false),
        AccentKind::WideHat => ('\u{0302}', '^', true),
        AccentKind::Bar => ('\u{0304}', '\u{00AF}', false),
        AccentKind::Vec => ('\u{20D7}', '\u{2192}', false),
        AccentKind::Dot => ('\u{0307}', '.', false),
        AccentKind::DDot => ('\u{0308}', '\u{00A8}', false),
        AccentKind::Tilde => ('\u{0303}', '~', false),
        AccentKind::WideTilde => ('\u{0303}', '~', true),
        AccentKind::OverRightArrow => ('\u{20D7}', '\u{2192}', true),
        AccentKind::Overline | AccentKind::Underline | AccentKind::Cancel => return None,
    })
}

/// Map missing math Unicode codepoints (e.g. `ℎ` or n-ary set ops) to
/// equivalent glyphs present in `Fira Math`.
pub(super) fn math_char_fallback(ch: char) -> Option<char> {
    match ch {
        '\u{1D455}' => Some('\u{210E}'),
        '\u{210E}' => Some('\u{1D455}'),
        '\u{22C3}' => Some('\u{222A}'),
        '\u{22C2}' => Some('\u{2229}'),
        '\u{22C1}' => Some('\u{2228}'),
        '\u{22C0}' => Some('\u{2227}'),
        '\u{2212}' => Some('-'),
        _ => None,
    }
}
