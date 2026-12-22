//! OpenType `MATH` font resolution, table constants, and glyph stretching.

use animatix_core::error::RenderError;
use kurbo::{Rect, Vec2};
use ttf_parser::GlyphId;
use ttf_parser::math::{GlyphAssembly, GlyphConstruction, GlyphPart, GlyphVariant};

use crate::fast_layout::default_ignorable;
use crate::font_context::{
    BUNDLED_FONTS, FontContext, FontFaceData, bundled_face, bundled_face_data, resolve_font_family,
};
use crate::math::ast::{AccentKind, MathNode, MathVariant};
use crate::math::layout_extras::{MathKernCorner, gsub_feature_glyph, math_kern_at_glyph};
use crate::math::symbols::map_math_alphanumeric;
use crate::request::TextStyle;

pub use crate::font_context::DEFAULT_MATH_FONT_FAMILY;

/// Normalized OpenType `MATH` table constants in `em` units.
#[derive(Debug, Clone)]
pub(crate) struct MathMetrics {
    pub axis_height: f64,
    pub fraction_rule_thickness: f64,
    pub fraction_num_shift_up: f64,
    pub fraction_num_display_shift_up: f64,
    pub fraction_den_shift_down: f64,
    pub fraction_den_display_shift_down: f64,
    pub fraction_num_gap_min: f64,
    pub fraction_num_display_gap_min: f64,
    pub fraction_den_gap_min: f64,
    pub fraction_den_display_gap_min: f64,
    pub stack_top_shift_up: f64,
    pub stack_top_display_shift_up: f64,
    pub stack_bottom_shift_down: f64,
    pub stack_bottom_display_shift_down: f64,
    pub stack_gap_min: f64,
    pub stack_display_gap_min: f64,
    pub script_percent_scale_down: f64,
    pub script_script_percent_scale_down: f64,
    pub superscript_shift_up: f64,
    pub superscript_shift_up_cramped: f64,
    pub subscript_shift_down: f64,
    pub sub_superscript_gap_min: f64,
    pub superscript_bottom_min: f64,
    pub superscript_bottom_max_with_subscript: f64,
    pub superscript_baseline_drop_max: f64,
    pub subscript_top_max: f64,
    pub subscript_baseline_drop_min: f64,
    pub space_after_script: f64,
    pub upper_limit_gap_min: f64,
    pub upper_limit_baseline_rise_min: f64,
    pub lower_limit_gap_min: f64,
    pub lower_limit_baseline_drop_min: f64,
    pub display_operator_min_height: f64,
    pub radical_rule_thickness: f64,
    pub radical_vertical_gap: f64,
    pub radical_display_vertical_gap: f64,
    pub radical_extra_ascender: f64,
    pub radical_kern_before_degree: f64,
    pub radical_kern_after_degree: f64,
    pub radical_degree_bottom_raise_percent: f64,
    pub overbar_vertical_gap: f64,
    pub overbar_rule_thickness: f64,
    pub overbar_extra_ascender: f64,
    pub underbar_vertical_gap: f64,
    pub underbar_rule_thickness: f64,
    pub underbar_extra_descender: f64,
    pub accent_base_height: f64,
    pub flattened_accent_base_height: f64,
    pub min_connector_overlap: f64,
}

impl Default for MathMetrics {
    fn default() -> Self {
        Self {
            axis_height: 0.25,
            fraction_rule_thickness: 0.05,
            fraction_num_shift_up: 0.45,
            fraction_num_display_shift_up: 0.68,
            fraction_den_shift_down: 0.38,
            fraction_den_display_shift_down: 0.65,
            fraction_num_gap_min: 0.06,
            fraction_num_display_gap_min: 0.15,
            fraction_den_gap_min: 0.06,
            fraction_den_display_gap_min: 0.15,
            stack_top_shift_up: 0.45,
            stack_top_display_shift_up: 0.58,
            stack_bottom_shift_down: 0.48,
            stack_bottom_display_shift_down: 0.70,
            stack_gap_min: 0.20,
            stack_display_gap_min: 0.50,
            script_percent_scale_down: 0.70,
            script_script_percent_scale_down: 0.55,
            superscript_shift_up: 0.40,
            superscript_shift_up_cramped: 0.27,
            subscript_shift_down: 0.35,
            sub_superscript_gap_min: 0.20,
            superscript_bottom_min: 0.13,
            superscript_bottom_max_with_subscript: 0.52,
            superscript_baseline_drop_max: 0.36,
            subscript_top_max: 0.52,
            subscript_baseline_drop_min: 0.25,
            space_after_script: 0.04,
            upper_limit_gap_min: 0.15,
            upper_limit_baseline_rise_min: 0.15,
            lower_limit_gap_min: 0.15,
            lower_limit_baseline_drop_min: 0.60,
            display_operator_min_height: 1.25,
            radical_rule_thickness: 0.05,
            radical_vertical_gap: 0.09,
            radical_display_vertical_gap: 0.14,
            radical_extra_ascender: 0.07,
            radical_kern_before_degree: 0.25,
            radical_kern_after_degree: -0.40,
            radical_degree_bottom_raise_percent: 0.60,
            overbar_vertical_gap: 0.15,
            overbar_rule_thickness: 0.06,
            overbar_extra_ascender: 0.05,
            underbar_vertical_gap: 0.15,
            underbar_rule_thickness: 0.06,
            underbar_extra_descender: 0.05,
            accent_base_height: 0.52,
            flattened_accent_base_height: 0.68,
            min_connector_overlap: 0.02,
        }
    }
}

impl MathMetrics {
    /// Extract OpenType `MATH` constants normalized by `units_per_em`, falling
    /// back to canonical defaults when the table or individual fields are absent.
    pub fn from_face(face: &ttf_parser::Face<'_>) -> Self {
        let mut m = Self::default();
        let Some(math) = face.tables().math else {
            return m;
        };
        let upm = f64::from(face.units_per_em().max(1));
        if let Some(variants) = math.variants {
            let ov = f64::from(variants.min_connector_overlap) / upm;
            if ov > 0.0 {
                m.min_connector_overlap = ov;
            }
        }
        let Some(c) = math.constants else {
            return m;
        };
        macro_rules! load_np {
            ($($dst:ident => $src:ident),* $(,)?) => {
                $(if c.$src().value > 0 { m.$dst = f64::from(c.$src().value) / upm; })*
            };
        }
        macro_rules! load_pct {
            ($($dst:ident => $src:ident),* $(,)?) => {
                $(if c.$src() > 0 { m.$dst = f64::from(c.$src()) / 100.0; })*
            };
        }

        load_np! {
            axis_height => axis_height,
            fraction_rule_thickness => fraction_rule_thickness,
            fraction_num_shift_up => fraction_numerator_shift_up,
            fraction_num_display_shift_up => fraction_numerator_display_style_shift_up,
            fraction_den_shift_down => fraction_denominator_shift_down,
            fraction_den_display_shift_down => fraction_denominator_display_style_shift_down,
            fraction_num_gap_min => fraction_numerator_gap_min,
            fraction_num_display_gap_min => fraction_num_display_style_gap_min,
            fraction_den_gap_min => fraction_denominator_gap_min,
            fraction_den_display_gap_min => fraction_denom_display_style_gap_min,
            stack_top_shift_up => stack_top_shift_up,
            stack_top_display_shift_up => stack_top_display_style_shift_up,
            stack_bottom_shift_down => stack_bottom_shift_down,
            stack_bottom_display_shift_down => stack_bottom_display_style_shift_down,
            stack_gap_min => stack_gap_min,
            stack_display_gap_min => stack_display_style_gap_min,
            superscript_shift_up => superscript_shift_up,
            superscript_shift_up_cramped => superscript_shift_up_cramped,
            subscript_shift_down => subscript_shift_down,
            sub_superscript_gap_min => sub_superscript_gap_min,
            superscript_bottom_min => superscript_bottom_min,
            superscript_bottom_max_with_subscript => superscript_bottom_max_with_subscript,
            superscript_baseline_drop_max => superscript_baseline_drop_max,
            subscript_top_max => subscript_top_max,
            subscript_baseline_drop_min => subscript_baseline_drop_min,
            upper_limit_gap_min => upper_limit_gap_min,
            upper_limit_baseline_rise_min => upper_limit_baseline_rise_min,
            lower_limit_gap_min => lower_limit_gap_min,
            lower_limit_baseline_drop_min => lower_limit_baseline_drop_min,
            radical_rule_thickness => radical_rule_thickness,
            radical_vertical_gap => radical_vertical_gap,
            radical_display_vertical_gap => radical_display_style_vertical_gap,
            radical_extra_ascender => radical_extra_ascender,
            overbar_vertical_gap => overbar_vertical_gap,
            overbar_rule_thickness => overbar_rule_thickness,
            overbar_extra_ascender => overbar_extra_ascender,
            underbar_vertical_gap => underbar_vertical_gap,
            underbar_rule_thickness => underbar_rule_thickness,
            underbar_extra_descender => underbar_extra_descender,
            accent_base_height => accent_base_height,
            flattened_accent_base_height => flattened_accent_base_height,
        }
        load_pct! {
            script_percent_scale_down => script_percent_scale_down,
            script_script_percent_scale_down => script_script_percent_scale_down,
            radical_degree_bottom_raise_percent => radical_degree_bottom_raise_percent,
        }
        m.space_after_script = (f64::from(c.space_after_script().value) / upm).max(0.0);
        if c.display_operator_min_height() > 0 {
            m.display_operator_min_height = f64::from(c.display_operator_min_height()) / upm;
        }
        m.radical_kern_before_degree = f64::from(c.radical_kern_before_degree().value) / upm;
        m.radical_kern_after_degree = f64::from(c.radical_kern_after_degree().value) / upm;
        m
    }
}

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
    let mut remaining = std::mem::take(uncovered);
    while let Some(&ch) = remaining.first() {
        if let Some(fb) = font_ctx.fallback_face_for_char(ch) {
            let before = remaining.len();
            try_push(fb, &mut remaining);
            if remaining.len() == before {
                remaining.retain(|&c| c != ch);
            }
        } else {
            remaining.retain(|&c| c != ch);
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
fn math_char_fallback(ch: char) -> Option<char> {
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

/// Metrics for a single positioned glyph in y-down points relative to baseline.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GlyphMetrics {
    pub advance: f64,
    pub ink_bbox: Rect,
    pub ascent: f64,
    pub descent: f64,
}

/// One glyph component of a stretched or assembled glyph.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GlyphPiece {
    pub face_idx: usize,
    pub gid: u16,
    pub dx: f64,
    pub dy: f64,
    pub scale_x: f64,
    pub scale_y: f64,
}

/// Result of stretching a delimiter, radical, or extensible accent.
#[derive(Debug, Clone)]
pub(crate) struct StretchedGlyph {
    pub pieces: Vec<GlyphPiece>,
    pub advance: f64,
    pub ink_bbox: Rect,
}

/// Borrowed parsed faces and MATH queries for one layout pass.
pub(crate) struct MathFaces<'a> {
    pub faces: Vec<ttf_parser::Face<'a>>,
    pub rb_math: Option<rustybuzz::Face<'a>>,
    pub metrics: MathMetrics,
}

impl<'a> MathFaces<'a> {
    /// Resolve `ch` to `(face_idx, gid)`, preferring the primary math face.
    pub fn resolve_char(&self, ch: char) -> Option<(usize, GlyphId)> {
        if let Some(gid) = self.faces[0].glyph_index(ch) {
            return Some((0, gid));
        }
        if let Some(fb) = math_char_fallback(ch)
            && let Some(gid) = self.faces[0].glyph_index(fb)
        {
            return Some((0, gid));
        }
        for (idx, face) in self.faces.iter().enumerate().skip(1) {
            if let Some(gid) = face.glyph_index(ch) {
                return Some((idx, gid));
            }
        }
        None
    }

    /// Apply OpenType `GSUB` `ssty` optical script substitution (`level` 1 =
    /// `Script`, 2 = `ScriptScript`) on the primary math face.
    pub fn ssty_glyph(&self, face_idx: usize, gid: GlyphId, level: u8) -> GlyphId {
        if face_idx != 0 || level == 0 {
            return gid;
        }
        gsub_feature_glyph(&self.faces[0], *b"ssty", gid, Some((level - 1) as u16))
    }

    /// Apply OpenType `GSUB` `dtls` (dotless forms) on the primary math face.
    pub fn dtls_glyph(&self, face_idx: usize, gid: GlyphId) -> GlyphId {
        if face_idx != 0 {
            return gid;
        }
        gsub_feature_glyph(&self.faces[0], *b"dtls", gid, None)
    }

    /// Apply OpenType `GSUB` `flac` (flattened accent forms) on the primary math face.
    pub fn flac_glyph(&self, face_idx: usize, gid: GlyphId) -> GlyphId {
        if face_idx != 0 {
            return gid;
        }
        gsub_feature_glyph(&self.faces[0], *b"flac", gid, None)
    }

    /// Query `MATH.glyph_info.kern_infos` staircase kerning in points.
    pub fn math_kern_at(
        &self,
        face_idx: usize,
        gid: GlyphId,
        height_pts: f64,
        corner: MathKernCorner,
        font_size: f64,
    ) -> f64 {
        math_kern_at_glyph(self, face_idx, gid, height_pts, corner, font_size)
    }

    /// Measure glyph advance and y-down ink bounds at `font_size` points.
    pub fn glyph_metrics(&self, face_idx: usize, gid: GlyphId, font_size: f64) -> GlyphMetrics {
        let face = &self.faces[face_idx];
        let scale = font_size / f64::from(face.units_per_em().max(1));
        let advance = f64::from(face.glyph_hor_advance(gid).unwrap_or(0)) * scale;
        let (ink_bbox, ascent, descent) = match face.glyph_bounding_box(gid) {
            Some(b) => {
                let r = Rect::new(
                    f64::from(b.x_min) * scale,
                    -f64::from(b.y_max) * scale,
                    f64::from(b.x_max) * scale,
                    -f64::from(b.y_min) * scale,
                );
                (r, (-r.y0).max(0.0), r.y1.max(0.0))
            },
            None => (Rect::ZERO, 0.0, 0.0),
        };
        GlyphMetrics {
            advance,
            ink_bbox,
            ascent,
            descent,
        }
    }

    fn math_table(&self) -> Option<ttf_parser::math::Table<'a>> {
        self.faces[0].tables().math
    }

    fn upm0(&self) -> f64 {
        f64::from(self.faces[0].units_per_em().max(1))
    }

    /// Query `MATH.glyph_info.italic_corrections` in points.
    pub fn italic_correction(&self, face_idx: usize, gid: GlyphId, font_size: f64) -> f64 {
        if face_idx != 0 {
            return 0.0;
        }
        self.math_table()
            .and_then(|m| m.glyph_info)
            .and_then(|gi| gi.italic_corrections)
            .and_then(|ic| ic.get(gid))
            .map_or(0.0, |ic| f64::from(ic.value) * (font_size / self.upm0()))
    }

    /// Query `MATH.glyph_info.top_accent_attachments` in points.
    pub fn top_accent_attachment(
        &self,
        face_idx: usize,
        gid: GlyphId,
        font_size: f64,
    ) -> Option<f64> {
        if face_idx != 0 {
            return None;
        }
        let val = self
            .math_table()
            .and_then(|m| m.glyph_info)
            .and_then(|gi| gi.top_accent_attachments)
            .and_then(|ta| ta.get(gid))?;
        Some(f64::from(val.value) * (font_size / self.upm0()))
    }

    /// Pick display-mode variant for a big operator, returning `(gid, optical_scale)`.
    pub fn display_operator_variant(
        &self,
        face_idx: usize,
        gid: GlyphId,
        font_size: f64,
    ) -> (GlyphId, f64) {
        if face_idx != 0 {
            return (gid, 1.35);
        }
        let min_h_du = self.metrics.display_operator_min_height * self.upm0();
        if let Some(constr) = self
            .math_table()
            .and_then(|m| m.variants)
            .and_then(|v| v.vertical_constructions.get(gid))
        {
            let mut best: Option<(GlyphId, u16)> = None;
            for var in constr.variants {
                if f64::from(var.advance_measurement) >= min_h_du {
                    return (var.variant_glyph, 1.0);
                }
                if best.is_none_or(|(_, adv)| var.advance_measurement > adv) {
                    best = Some((var.variant_glyph, var.advance_measurement));
                }
            }
            if let Some((best_gid, adv)) = best
                && best_gid != gid
                && adv > 0
            {
                return (best_gid, 1.0);
            }
        }
        let h = self.glyph_metrics(face_idx, gid, font_size).ink_bbox.height();
        let target = self.metrics.display_operator_min_height * font_size;
        let opt = if h > 0.0 && h < target {
            (target / h).clamp(1.0, 1.45)
        } else {
            1.0
        };
        (gid, opt)
    }

    /// Stretch a glyph vertically to at least `target_height` points.
    pub fn stretch_vertical(
        &self,
        face_idx: usize,
        gid: GlyphId,
        target_height: f64,
        font_size: f64,
    ) -> StretchedGlyph {
        if face_idx == 0
            && let Some(constr) = self
                .math_table()
                .and_then(|m| m.variants)
                .and_then(|v| v.vertical_constructions.get(gid))
            && let Some(stretched) =
                self.stretch_from_construction(constr, target_height, font_size, true)
        {
            return stretched;
        }
        self.stretch_fallback(face_idx, gid, target_height, font_size, true)
    }

    /// Stretch a glyph horizontally when `MATH.variants` provides a construction.
    pub fn stretch_horizontal(
        &self,
        face_idx: usize,
        gid: GlyphId,
        target_width: f64,
        font_size: f64,
    ) -> Option<StretchedGlyph> {
        if face_idx != 0 {
            return None;
        }
        let constr = self
            .math_table()
            .and_then(|m| m.variants)
            .and_then(|v| v.horizontal_constructions.get(gid))?;
        self.stretch_from_construction(constr, target_width, font_size, false)
    }

    fn stretch_from_construction(
        &self,
        constr: GlyphConstruction<'_>,
        target_px: f64,
        font_size: f64,
        vertical: bool,
    ) -> Option<StretchedGlyph> {
        let target_du = target_px / (font_size / self.upm0());
        let mut smallest_ok: Option<GlyphVariant> = None;
        let mut largest: Option<GlyphVariant> = None;
        for var in constr.variants {
            if f64::from(var.advance_measurement) >= target_du
                && smallest_ok.is_none_or(|b| var.advance_measurement < b.advance_measurement)
            {
                smallest_ok = Some(var);
            }
            if largest.is_none_or(|b| var.advance_measurement > b.advance_measurement) {
                largest = Some(var);
            }
        }
        if let Some(var) = smallest_ok {
            let gm = self.glyph_metrics(0, var.variant_glyph, font_size);
            return Some(StretchedGlyph {
                pieces: vec![GlyphPiece {
                    face_idx: 0,
                    gid: var.variant_glyph.0,
                    dx: 0.0,
                    dy: 0.0,
                    scale_x: 1.0,
                    scale_y: 1.0,
                }],
                advance: gm.advance,
                ink_bbox: gm.ink_bbox,
            });
        }
        if let Some(asm) = constr.assembly {
            return Some(self.assemble_glyph(asm, target_du, font_size, vertical));
        }
        largest.map(|v| self.stretch_fallback(0, v.variant_glyph, target_px, font_size, vertical))
    }

    fn assemble_glyph(
        &self,
        asm: GlyphAssembly<'_>,
        target_du: f64,
        font_size: f64,
        vertical: bool,
    ) -> StretchedGlyph {
        let upm = self.upm0();
        let scale = font_size / upm;
        let placements =
            solve_assembly_offsets(&asm, self.metrics.min_connector_overlap * upm, target_du);

        let mut pieces = Vec::with_capacity(placements.len());
        let mut union_bbox: Option<Rect> = None;
        let mut max_adv = 0.0_f64;

        for (gid, pos_du) in placements {
            let (dx, dy) = if vertical {
                (0.0, -(pos_du * scale))
            } else {
                (pos_du * scale, 0.0)
            };
            let gm = self.glyph_metrics(0, gid, font_size);
            max_adv = max_adv.max(gm.advance + dx);
            if gm.ink_bbox != Rect::ZERO {
                let shifted = gm.ink_bbox + Vec2::new(dx, dy);
                union_bbox = Some(union_bbox.map_or(shifted, |acc| acc.union(shifted)));
            }
            pieces.push(GlyphPiece {
                face_idx: 0,
                gid: gid.0,
                dx,
                dy,
                scale_x: 1.0,
                scale_y: 1.0,
            });
        }
        let ink_bbox = union_bbox.unwrap_or(Rect::ZERO);
        StretchedGlyph {
            pieces,
            advance: max_adv.max(ink_bbox.x1),
            ink_bbox,
        }
    }

    fn stretch_fallback(
        &self,
        face_idx: usize,
        gid: GlyphId,
        target_px: f64,
        font_size: f64,
        vertical: bool,
    ) -> StretchedGlyph {
        let gm = self.glyph_metrics(face_idx, gid, font_size);
        let (scale_x, scale_y) = if vertical {
            let h = gm.ink_bbox.height();
            if h > 0.0 && target_px > h * 1.15 {
                let sy = (target_px / h).clamp(1.0, 6.0);
                (1.0 + (sy - 1.0) * 0.12, sy)
            } else {
                (1.0, 1.0)
            }
        } else {
            let w = gm.ink_bbox.width();
            if w > 0.0 && target_px > w * 1.15 {
                ((target_px / w).clamp(1.0, 6.0), 1.0)
            } else {
                (1.0, 1.0)
            }
        };
        let ink_bbox = Rect::new(
            gm.ink_bbox.x0 * scale_x,
            gm.ink_bbox.y0 * scale_y,
            gm.ink_bbox.x1 * scale_x,
            gm.ink_bbox.y1 * scale_y,
        );
        StretchedGlyph {
            pieces: vec![GlyphPiece {
                face_idx,
                gid: gid.0,
                dx: 0.0,
                dy: 0.0,
                scale_x,
                scale_y,
            }],
            advance: gm.advance * scale_x,
            ink_bbox,
        }
    }
}

/// Solve extender repetition count and connector overlaps per the OpenType `MATH`
/// `GlyphAssembly` algorithm.
fn solve_assembly_offsets(
    asm: &GlyphAssembly<'_>,
    min_ov_du: f64,
    target_du: f64,
) -> Vec<(GlyphId, f64)> {
    let base_parts: Vec<_> = asm.parts.into_iter().collect();
    if base_parts.is_empty() {
        return Vec::new();
    }
    let has_extenders = base_parts.iter().any(|p| p.part_flags.extender());
    let mut repeats = 0usize;
    let expanded = loop {
        let seq = expand_assembly_parts(&base_parts, repeats);
        if assembly_span_bounds(&seq, min_ov_du).1 >= target_du || !has_extenders || repeats >= 200
        {
            break seq;
        }
        repeats += 1;
    };

    let n = expanded.len();
    let mut ov_mins = Vec::with_capacity(n.saturating_sub(1));
    let mut ov_maxs = Vec::with_capacity(n.saturating_sub(1));
    let sum_adv: f64 = expanded.iter().map(|p| f64::from(p.full_advance)).sum();
    for pair in expanded.windows(2) {
        let ov_max = connector_overlap_max(&pair[0], &pair[1]);
        ov_mins.push(min_ov_du.min(ov_max));
        ov_maxs.push(ov_max);
    }
    let sum_ov_min: f64 = ov_mins.iter().sum();
    let sum_ov_max: f64 = ov_maxs.iter().sum();
    let wanted_ov = (sum_adv - target_du).clamp(sum_ov_min, sum_ov_max);
    let t = if sum_ov_max > sum_ov_min {
        (wanted_ov - sum_ov_min) / (sum_ov_max - sum_ov_min)
    } else {
        0.0
    };

    let mut out = Vec::with_capacity(n);
    let mut pos = 0.0_f64;
    for (i, part) in expanded.iter().enumerate() {
        out.push((part.glyph_id, pos));
        if i < ov_mins.len() {
            pos += f64::from(part.full_advance) - (ov_mins[i] + t * (ov_maxs[i] - ov_mins[i]));
        }
    }
    out
}

fn expand_assembly_parts(parts: &[GlyphPart], repeats: usize) -> Vec<GlyphPart> {
    let mut seq = Vec::with_capacity(parts.len() + repeats);
    for &part in parts {
        if part.part_flags.extender() {
            seq.extend(std::iter::repeat_n(part, repeats));
        } else {
            seq.push(part);
        }
    }
    seq
}

fn connector_overlap_max(part: &GlyphPart, next: &GlyphPart) -> f64 {
    f64::from(
        part.end_connector_length
            .min(next.start_connector_length)
            .min(part.full_advance)
            .min(next.full_advance),
    )
}

fn assembly_span_bounds(parts: &[GlyphPart], min_ov_du: f64) -> (f64, f64) {
    let sum_adv: f64 = parts.iter().map(|p| f64::from(p.full_advance)).sum();
    let (mut sum_ov_min, mut sum_ov_max) = (0.0_f64, 0.0_f64);
    for pair in parts.windows(2) {
        let ov_max = connector_overlap_max(&pair[0], &pair[1]);
        sum_ov_max += ov_max;
        sum_ov_min += min_ov_du.min(ov_max);
    }
    (sum_adv - sum_ov_max, sum_adv - sum_ov_min)
}
