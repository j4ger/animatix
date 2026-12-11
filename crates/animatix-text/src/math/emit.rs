//! Laid-out math box IR and `TextPath` / `CachedGroupedText` emitter.

use std::ops::Range;

use animatix_core::error::RenderError;
use kurbo::{Affine, BezPath, Rect, Shape};
use ttf_parser::GlyphId;

use crate::font_context::FontContext;
use crate::geometry::{PathBuilder, center_text_paths, measure_text_paths};
use crate::math::ast::MathClass;
use crate::math::layout::layout_math;
use crate::math::metrics::{MathFaces, MathFontBundle};
use crate::math::parser::parse_asciimath;
use crate::request::TextCompileRequest;
use crate::{CachedGroupedText, CompiledText, TextPath};

/// One laid-out visual primitive inside a [`MathBox`].
#[derive(Debug, Clone)]
pub(crate) enum PlacedItem {
    Glyph {
        face_idx: usize,
        gid: u16,
        size: f64,
        scale_x: f64,
        scale_y: f64,
        x: f64,
        y: f64,
        color: [u8; 4],
        term_idx: Option<usize>,
    },
    Rule {
        rect: Rect,
        color: [u8; 4],
        term_idx: Option<usize>,
    },
    Paths {
        paths: Vec<TextPath>,
        term_idx: Option<usize>,
    },
}

impl PlacedItem {
    pub fn translate(&mut self, dx: f64, dy: f64) {
        match self {
            Self::Glyph { x, y, .. } => {
                *x += dx;
                *y += dy;
            },
            Self::Rule { rect, .. } => *rect = *rect + kurbo::Vec2::new(dx, dy),
            Self::Paths { paths, .. } => {
                for p in paths {
                    p.translate((dx, dy));
                }
            },
        }
    }
}

/// Reference to a single positioned glyph inside a [`MathBox`] for MATH kerning.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BoxGlyphRef {
    pub face_idx: usize,
    pub gid: u16,
    pub size: f64,
    pub y: f64,
}

/// Laid-out mathematical sub-expression box in y-down coordinates.
#[derive(Debug, Clone)]
pub(crate) struct MathBox {
    pub width: f64,
    pub ascent: f64,
    pub descent: f64,
    pub ink_top: f64,
    pub ink_bottom: f64,
    pub has_ink: bool,
    pub italic_correction: f64,
    pub top_accent_x: Option<f64>,
    pub left_class: MathClass,
    pub right_class: MathClass,
    pub is_bin_atom: bool,
    pub is_char_box: bool,
    pub is_big_op: bool,
    pub first_glyph: Option<BoxGlyphRef>,
    pub last_glyph: Option<BoxGlyphRef>,
    pub items: Vec<PlacedItem>,
}

impl MathBox {
    pub fn empty(class: MathClass) -> Self {
        Self {
            width: 0.0,
            ascent: 0.0,
            descent: 0.0,
            ink_top: 0.0,
            ink_bottom: 0.0,
            has_ink: false,
            italic_correction: 0.0,
            top_accent_x: None,
            left_class: class,
            right_class: class,
            is_bin_atom: false,
            is_char_box: false,
            is_big_op: false,
            first_glyph: None,
            last_glyph: None,
            items: Vec::new(),
        }
    }

    pub fn translate(&mut self, dx: f64, dy: f64) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        for item in &mut self.items {
            item.translate(dx, dy);
        }
        if self.has_ink {
            self.ink_top += dy;
            self.ink_bottom += dy;
        }
        self.ascent = (self.ascent - dy).max((-self.ink_top).max(0.0));
        self.descent = (self.descent + dy).max(self.ink_bottom.max(0.0));
        if let Some(x) = &mut self.top_accent_x {
            *x += dx;
        }
        if let Some(g) = &mut self.first_glyph {
            g.y += dy;
        }
        if let Some(g) = &mut self.last_glyph {
            g.y += dy;
        }
    }

    pub fn extend_vertical(
        &mut self,
        ink_top: f64,
        ink_bottom: f64,
        has_ink: bool,
        ascent: f64,
        descent: f64,
    ) {
        if has_ink {
            if self.has_ink {
                self.ink_top = self.ink_top.min(ink_top);
                self.ink_bottom = self.ink_bottom.max(ink_bottom);
            } else {
                self.ink_top = ink_top;
                self.ink_bottom = ink_bottom;
                self.has_ink = true;
            }
        }
        self.ascent = self.ascent.max(ascent);
        self.descent = self.descent.max(descent);
    }

    pub fn absorb(&mut self, child: MathBox) {
        self.extend_vertical(
            child.ink_top,
            child.ink_bottom,
            child.has_ink,
            child.ascent,
            child.descent,
        );
        self.items.extend(child.items);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_glyph(
        &mut self,
        face_idx: usize,
        gid: u16,
        size: f64,
        scale_x: f64,
        scale_y: f64,
        x: f64,
        y: f64,
        color: [u8; 4],
        term_idx: Option<usize>,
    ) {
        self.items.push(PlacedItem::Glyph {
            face_idx,
            gid,
            size,
            scale_x,
            scale_y,
            x,
            y,
            color,
            term_idx,
        });
    }

    pub fn push_rule(&mut self, rect: Rect, color: [u8; 4], term_idx: Option<usize>) {
        self.extend_vertical(rect.y0, rect.y1, true, (-rect.y0).max(0.0), rect.y1.max(0.0));
        self.items.push(PlacedItem::Rule {
            rect,
            color,
            term_idx,
        });
    }
}

/// Complete laid-out math expression plus ordered `@term` fragment names.
pub(crate) struct MathLayoutResult {
    pub root: MathBox,
    pub term_names: Vec<String>,
}

struct TaggedPath {
    path: TextPath,
    term_idx: Option<usize>,
    x_hint: f64,
}

/// Compile an AsciiMath expression into centered [`CompiledText`] glyph paths.
pub fn compile_math(
    request: &TextCompileRequest<'_>,
    font_ctx: &FontContext,
) -> Result<CompiledText, RenderError> {
    let (compiled, _) = compile_math_internal(request, font_ctx)?;
    Ok(compiled)
}

/// Compile an AsciiMath expression into [`CachedGroupedText`] with contiguous
/// ranges for every `@name{...}` term group.
pub fn compile_math_grouped(
    request: &TextCompileRequest<'_>,
    font_ctx: &FontContext,
) -> Result<CachedGroupedText, RenderError> {
    let (_, grouped) = compile_math_internal(request, font_ctx)?;
    Ok(grouped)
}

fn compile_math_internal(
    request: &TextCompileRequest<'_>,
    font_ctx: &FontContext,
) -> Result<(CompiledText, CachedGroupedText), RenderError> {
    if request.content.trim().is_empty() {
        let empty = CompiledText {
            glyphs: Vec::new(),
            ascent: 0.0,
            descent: 0.0,
            baseline_offset: 0.0,
            hardware_layout: None,
            layout_metrics: None,
        };
        let grouped = CachedGroupedText {
            glyphs: Vec::new().into(),
            ranges: Vec::new().into(),
            names: Vec::new().into(),
            ascent: 0.0,
            descent: 0.0,
            baseline_offset: 0.0,
            half_size: [0.0, 0.0],
        };
        return Ok((empty, grouped));
    }

    let ast = parse_asciimath(request.content)?;
    let bundle = MathFontBundle::resolve(&request.style, font_ctx, &ast)?;
    let faces = bundle.parse()?;
    let layout = layout_math(&ast, &bundle, &faces, request, font_ctx)?;
    emit_layout(layout, &faces, request)
}

fn emit_layout(
    layout: MathLayoutResult,
    faces: &MathFaces<'_>,
    request: &TextCompileRequest<'_>,
) -> Result<(CompiledText, CachedGroupedText), RenderError> {
    let MathLayoutResult { root, term_names } = layout;
    let mut tagged = emit_box_items(&root, faces);

    let mut word_idx = 0_u16;
    let mut prev_term: Option<usize> = None;
    let mut prev_left: Option<f64> = None;
    let mut prev_right: Option<f64> = None;
    let gap_threshold = f64::from(request.style.font_size.max(1.0)) * 0.10;

    for (idx, item) in tagged.iter_mut().enumerate() {
        let gap_break = prev_right.is_some_and(|r| item.x_hint - r > gap_threshold);
        let backtrack = prev_left.is_some_and(|l| item.x_hint + gap_threshold < l);
        let term_break = idx > 0 && item.term_idx != prev_term;
        if gap_break || backtrack || term_break {
            word_idx = word_idx.saturating_add(1);
        }
        item.path.line_idx = 0;
        item.path.word_idx = word_idx;
        item.path.char_idx = idx.min(u16::MAX as usize) as u16;
        prev_term = item.term_idx;
        prev_left = Some(item.x_hint);
        prev_right = Some(item.path.bounds.x1);
    }

    let ranges = build_term_ranges(&tagged, term_names.len());
    let mut paths: Vec<TextPath> = tagged.into_iter().map(|t| t.path).collect();

    let mut ascent = root.ascent as f32;
    let mut descent = -(root.descent as f32);

    if request.max_width > 0.0 {
        let half = measure_text_paths(&paths);
        let width = f64::from(half[0]) * 2.0;
        let max_w = f64::from(request.max_width);
        if width > max_w && width > 0.0 {
            let scale = max_w / width;
            scale_paths(&mut paths, scale);
            ascent *= scale as f32;
            descent *= scale as f32;
        }
    }

    let baseline_offset = center_text_paths(&mut paths);
    let half_size = measure_text_paths(&paths);
    let grouped = CachedGroupedText {
        glyphs: paths.clone().into(),
        ranges: ranges.into(),
        names: term_names.into(),
        ascent,
        descent,
        baseline_offset,
        half_size,
    };
    let compiled = CompiledText {
        glyphs: paths,
        ascent,
        descent,
        baseline_offset,
        hardware_layout: None,
        layout_metrics: None,
    };
    Ok((compiled, grouped))
}

fn emit_box_items(root: &MathBox, faces: &MathFaces<'_>) -> Vec<TaggedPath> {
    let mut out = Vec::with_capacity(root.items.len());
    for item in &root.items {
        match item {
            PlacedItem::Glyph {
                face_idx,
                gid,
                size,
                scale_x,
                scale_y,
                x,
                y,
                color,
                term_idx,
            } => {
                let face = &faces.faces[*face_idx];
                let mut builder = PathBuilder(BezPath::new());
                if face.outline_glyph(GlyphId(*gid), &mut builder).is_some()
                    && !builder.0.is_empty()
                {
                    let base_scale = size / f64::from(face.units_per_em().max(1));
                    let affine = Affine::translate((*x, *y))
                        * Affine::scale_non_uniform(base_scale * scale_x, -base_scale * scale_y);
                    let mut bez = builder.0;
                    bez.apply_affine(affine);
                    let mut tp = TextPath::new(bez, *color, 1.0);
                    tp.baseline_y = *y;
                    let x_hint = tp.bounds.x0;
                    out.push(TaggedPath {
                        path: tp,
                        term_idx: *term_idx,
                        x_hint,
                    });
                }
            },
            PlacedItem::Rule {
                rect,
                color,
                term_idx,
            } => {
                let mut tp = TextPath::new(rect.to_path(0.01), *color, 1.0);
                tp.baseline_y = rect.y1;
                out.push(TaggedPath {
                    path: tp,
                    term_idx: *term_idx,
                    x_hint: rect.x0,
                });
            },
            PlacedItem::Paths { paths, term_idx } => {
                for p in paths {
                    let mut tp = p.clone();
                    let x_hint = tp.bounds.x0;
                    tp.line_idx = 0;
                    out.push(TaggedPath {
                        path: tp,
                        term_idx: *term_idx,
                        x_hint,
                    });
                }
            },
        }
    }
    out
}

fn build_term_ranges(tagged: &[TaggedPath], term_count: usize) -> Vec<Range<usize>> {
    let mut ranges = Vec::with_capacity(term_count);
    let mut cursor = 0usize;
    for term_idx in 0..term_count {
        if let Some(rel_start) =
            tagged[cursor..].iter().position(|item| item.term_idx == Some(term_idx))
        {
            let start = cursor + rel_start;
            let len = tagged[start..]
                .iter()
                .take_while(|item| item.term_idx == Some(term_idx))
                .count();
            let end = start + len;
            ranges.push(start..end);
            cursor = end;
        } else {
            ranges.push(cursor..cursor);
        }
    }
    ranges
}

fn scale_paths(paths: &mut [TextPath], scale: f64) {
    let affine = Affine::scale(scale);
    for tp in paths {
        std::sync::Arc::make_mut(&mut tp.path).apply_affine(affine);
        for clip in &mut tp.clips {
            clip.apply_affine(affine);
        }
        let b = tp.path.bounding_box();
        tp.bounds = if b.width().is_finite() && b.height().is_finite() {
            b
        } else {
            Rect::ZERO
        };
        tp.baseline_y *= scale;
        tp.glyph_center = [
            ((tp.bounds.x0 + tp.bounds.x1) * 0.5) as f32,
            ((tp.bounds.y0 + tp.bounds.y1) * 0.5) as f32,
        ];
    }
}
