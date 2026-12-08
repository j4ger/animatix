//! OpenType `MATH` box-model layout engine.
//!
//! Coordinates are y-down points (`1 em = font_size`) with `y = 0` at the
//! baseline of each box, `ascent >= 0` above baseline (`-ascent`), and
//! `descent >= 0` below baseline (`+descent`).

use animatix_core::error::RenderError;
use kurbo::Rect;

use super::ast::{MathClass, MathNode, MathStyleOverride, MathVariant};
use super::emit::{BoxGlyphRef, MathBox, MathLayoutResult, PlacedItem};
use super::layout_extras::{layout_aligned, layout_brace, layout_stack};
use super::layout_nodes::{
    layout_accent, layout_frac, layout_matrix, layout_root, layout_scripts, wrap_delimiters,
};
use super::metrics::{MathFaces, MathFontBundle};
use super::symbols::map_math_alphanumeric;
use crate::fast_layout::compile_text_fast;
use crate::font_context::FontContext;
use crate::request::TextCompileRequest;

/// TeX math layout styles controlling scale and limit placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MathStyle {
    Display,
    Text,
    Script,
    ScriptScript,
}

impl MathStyle {
    pub fn scale(self, base_font_size: f64, faces: &MathFaces<'_>) -> f64 {
        match self {
            Self::Display | Self::Text => base_font_size,
            Self::Script => base_font_size * faces.metrics.script_percent_scale_down,
            Self::ScriptScript => base_font_size * faces.metrics.script_script_percent_scale_down,
        }
    }

    pub fn ssty_level(self) -> u8 {
        match self {
            Self::Display | Self::Text => 0,
            Self::Script => 1,
            Self::ScriptScript => 2,
        }
    }

    pub fn is_script(self) -> bool {
        matches!(self, Self::Script | Self::ScriptScript)
    }

    pub fn numerator(self) -> Self {
        match self {
            Self::Display => Self::Text,
            Self::Text => Self::Script,
            Self::Script | Self::ScriptScript => Self::ScriptScript,
        }
    }

    pub fn denominator(self) -> Self {
        self.numerator()
    }

    pub fn script(self) -> Self {
        match self {
            Self::Display | Self::Text => Self::Script,
            Self::Script | Self::ScriptScript => Self::ScriptScript,
        }
    }

    pub fn matrix_cell(self) -> Self {
        match self {
            Self::Display => Self::Text,
            other => other,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct LayoutState {
    pub style: MathStyle,
    pub cramped: bool,
    pub dotless: bool,
    pub color: [u8; 4],
    pub variant: Option<MathVariant>,
    pub active_term: Option<usize>,
}

pub(super) struct LayoutCtx<'a> {
    pub faces: &'a MathFaces<'a>,
    pub bundle: &'a MathFontBundle,
    pub font_ctx: &'a FontContext,
    pub font_size: f64,
    pub term_names: Vec<String>,
}

/// Lay out `ast` according to OpenType `MATH` rules and TeX spacing.
pub(crate) fn layout_math(
    ast: &MathNode,
    bundle: &MathFontBundle,
    faces: &MathFaces<'_>,
    request: &TextCompileRequest<'_>,
    font_ctx: &FontContext,
) -> Result<MathLayoutResult, RenderError> {
    let mut ctx = LayoutCtx {
        faces,
        bundle,
        font_ctx,
        font_size: f64::from(request.style.font_size.max(1.0)),
        term_names: Vec::new(),
    };
    let state = LayoutState {
        style: MathStyle::Display,
        cramped: false,
        dotless: false,
        color: request.solid_rgba(),
        variant: None,
        active_term: None,
    };
    let root = layout_node(ast, &mut ctx, state)?;
    Ok(MathLayoutResult {
        root,
        term_names: ctx.term_names,
    })
}

pub(super) fn layout_node(
    node: &MathNode,
    ctx: &mut LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    match node {
        MathNode::Row(children) => layout_row(children, ctx, state),
        MathNode::Symbol {
            text,
            class,
            variant,
            is_big_op,
            ..
        } => Ok(layout_symbol(text, *class, *variant, *is_big_op, ctx, state)),
        MathNode::Number(digits) => Ok(layout_number(digits, ctx, state)),
        MathNode::Text(text) => layout_text_run(text, ctx, state),
        MathNode::Frac { num, den, bar } => layout_frac(num, den, *bar, ctx, state),
        MathNode::Root { index, body } => layout_root(index.as_deref(), body, ctx, state),
        MathNode::Scripts {
            base,
            sub,
            sup,
            limits,
        } => layout_scripts(base, sub.as_deref(), sup.as_deref(), *limits, None, ctx, state),
        MathNode::Delimited { left, body, right } => {
            let inner = layout_node(body, ctx, state)?;
            Ok(wrap_delimiters(inner, *left, *right, 0.0, ctx, state, true))
        },
        MathNode::Accent { kind, body } => layout_accent(*kind, body, ctx, state),
        MathNode::Matrix { rows, left, right } => layout_matrix(rows, *left, *right, ctx, state),
        MathNode::Color { rgba, body } => layout_node(
            body,
            ctx,
            LayoutState {
                color: *rgba,
                ..state
            },
        ),
        MathNode::Styled { variant, body } => layout_node(
            body,
            ctx,
            LayoutState {
                variant: Some(*variant),
                ..state
            },
        ),
        MathNode::Term { name, body } => layout_term(name, body, ctx, state),
        MathNode::Brace { over, body, label } => {
            layout_brace(*over, body, label.as_deref(), ctx, state)
        },
        MathNode::Stack { over, base, under } => {
            layout_stack(over.as_deref(), base, under.as_deref(), ctx, state)
        },
        MathNode::StyleOverride {
            style,
            limits,
            body,
        } => {
            let next_style = match style {
                Some(MathStyleOverride::Display) => MathStyle::Display,
                Some(MathStyleOverride::Text) => MathStyle::Text,
                None => state.style,
            };
            let next_state = LayoutState {
                style: next_style,
                ..state
            };
            if limits.is_some()
                && let MathNode::Scripts { base, sub, sup, .. } = body.as_ref()
            {
                return layout_scripts(
                    base,
                    sub.as_deref(),
                    sup.as_deref(),
                    limits.unwrap_or(false),
                    *limits,
                    ctx,
                    next_state,
                );
            }
            layout_node(body, ctx, next_state)
        },
        MathNode::Aligned { rows } => layout_aligned(rows, ctx, state),
        MathNode::Space(mu) => {
            let em = state.style.scale(ctx.font_size, ctx.faces);
            let mut b = MathBox::empty(MathClass::Ord);
            b.width = (f64::from(*mu) / 18.0) * em;
            Ok(b)
        },
    }
}

fn layout_term(
    name: &str,
    body: &MathNode,
    ctx: &mut LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    if name.trim().is_empty() {
        return Err(RenderError::TextCompilation("Equation term names must not be empty".into()));
    }
    if state.active_term.is_some() {
        return Err(RenderError::TextCompilation("nested Equation terms are not supported".into()));
    }
    if ctx.term_names.iter().any(|existing| existing == name) {
        return Err(RenderError::TextCompilation(format!("duplicate Equation term name '{name}'")));
    }
    let idx = ctx.term_names.len();
    ctx.term_names.push(name.to_string());
    layout_node(
        body,
        ctx,
        LayoutState {
            active_term: Some(idx),
            ..state
        },
    )
}

fn layout_row(
    children: &[MathNode],
    ctx: &mut LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    if children.is_empty() {
        return Ok(MathBox::empty(MathClass::Ord));
    }
    if children.len() == 1 {
        return layout_node(&children[0], ctx, state);
    }

    let mut boxes = Vec::with_capacity(children.len());
    for child in children {
        boxes.push(layout_node(child, ctx, state)?);
    }
    let is_space: Vec<bool> = children.iter().map(|c| matches!(c, MathNode::Space(_))).collect();

    // Reclassify binary operators as ordinary when unary (TeXbook Ch. 18).
    let mut prev_right: Option<MathClass> = None;
    for i in 0..boxes.len() {
        if is_space[i] {
            continue;
        }
        let next_left = ((i + 1)..boxes.len()).find(|&j| !is_space[j]).map(|j| boxes[j].left_class);
        if boxes[i].is_bin_atom {
            let prev_ord = prev_right.is_none_or(|c| {
                matches!(
                    c,
                    MathClass::Bin
                        | MathClass::Op
                        | MathClass::Rel
                        | MathClass::Open
                        | MathClass::Punct
                )
            });
            let next_ord = next_left
                .is_none_or(|c| matches!(c, MathClass::Close | MathClass::Punct | MathClass::Rel));
            if prev_ord || next_ord {
                boxes[i].left_class = MathClass::Ord;
                boxes[i].right_class = MathClass::Ord;
                boxes[i].is_bin_atom = false;
            }
        }
        prev_right = Some(boxes[i].right_class);
    }

    let em = state.style.scale(ctx.font_size, ctx.faces);
    let mut out = MathBox::empty(MathClass::Ord);
    out.left_class = is_space
        .iter()
        .position(|&s| !s)
        .map_or(MathClass::Ord, |i| boxes[i].left_class);
    out.right_class = is_space
        .iter()
        .rposition(|&s| !s)
        .map_or(MathClass::Ord, |i| boxes[i].right_class);
    out.italic_correction = if is_space[boxes.len() - 1] {
        0.0
    } else {
        boxes[boxes.len() - 1].italic_correction
    };

    let mut x = 0.0_f64;
    let mut prev_class: Option<MathClass> = None;
    for (idx, mut b) in boxes.into_iter().enumerate() {
        if !is_space[idx] {
            if let Some(prev) = prev_class {
                x += tex_spacing(prev, b.left_class, state.style, em);
            }
            prev_class = Some(b.right_class);
        }
        b.translate(x, 0.0);
        x += b.width;
        if !is_space[idx] {
            if out.first_glyph.is_none() {
                out.first_glyph = b.first_glyph;
            }
            out.last_glyph = b.last_glyph;
        }
        out.absorb(b);
    }
    out.width = x.max(0.0);
    Ok(out)
}

pub(super) fn tex_spacing(left: MathClass, right: MathClass, style: MathStyle, em: f64) -> f64 {
    let (thin, med, thick) = (3.0 / 18.0 * em, 4.0 / 18.0 * em, 5.0 / 18.0 * em);
    let non_script = !style.is_script();
    let slot = |c: MathClass| match c {
        MathClass::Ord => 0,
        MathClass::Op => 1,
        MathClass::Bin => 2,
        MathClass::Rel => 3,
        MathClass::Open => 4,
        MathClass::Close => 5,
        MathClass::Punct => 6,
        MathClass::Inner => 7,
    };
    // TeXbook p. 170 atom spacing table: 0=none, 1=thin(always), 2=thin*, 3=med*, 4=thick*
    const TABLE: [[u8; 8]; 8] = [
        [0, 1, 3, 4, 0, 0, 0, 2],
        [1, 1, 0, 4, 0, 0, 0, 1],
        [3, 3, 0, 0, 3, 0, 0, 3],
        [4, 4, 0, 0, 4, 0, 0, 4],
        [0, 0, 0, 0, 0, 0, 0, 0],
        [0, 1, 3, 4, 0, 0, 0, 2],
        [2, 2, 0, 2, 2, 2, 2, 2],
        [2, 1, 3, 4, 2, 0, 2, 2],
    ];
    match TABLE[slot(left)][slot(right)] {
        1 => thin,
        2 if non_script => thin,
        3 if non_script => med,
        4 if non_script => thick,
        _ => 0.0,
    }
}

fn layout_symbol(
    text: &str,
    class: MathClass,
    variant: MathVariant,
    is_big_op: bool,
    ctx: &LayoutCtx<'_>,
    state: LayoutState,
) -> MathBox {
    let em = state.style.scale(ctx.font_size, ctx.faces);
    let eff_variant = state.variant.unwrap_or(variant);
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return MathBox::empty(class);
    };
    if chars.next().is_none() {
        return layout_single_symbol(first, class, eff_variant, is_big_op, em, ctx, state);
    }
    let mapped: String = text.chars().map(|ch| map_math_alphanumeric(ch, eff_variant)).collect();
    layout_char_sequence(&mapped, text, class, em, ctx, state)
}

fn layout_single_symbol(
    ch: char,
    class: MathClass,
    variant: MathVariant,
    is_big_op: bool,
    em: f64,
    ctx: &LayoutCtx<'_>,
    state: LayoutState,
) -> MathBox {
    let dotless_ch = if state.dotless {
        match (ch, variant) {
            ('i', MathVariant::Italic) => Some('\u{1D6A4}'),
            ('j', MathVariant::Italic) => Some('\u{1D6A5}'),
            ('i', MathVariant::Normal | MathVariant::Upright) => Some('\u{0131}'),
            ('j', MathVariant::Normal | MathVariant::Upright) => Some('\u{0237}'),
            _ => None,
        }
    } else {
        None
    };
    let mapped = map_math_alphanumeric(ch, variant);
    let Some((face_idx, mut gid)) = dotless_ch
        .and_then(|d| ctx.faces.resolve_char(d))
        .or_else(|| ctx.faces.resolve_char(mapped))
        .or_else(|| ctx.faces.resolve_char(ch))
    else {
        return MathBox::empty(class);
    };
    if state.dotless && matches!(ch, 'i' | 'j') {
        gid = ctx.faces.dtls_glyph(face_idx, gid);
    }

    gid = ctx.faces.ssty_glyph(face_idx, gid, state.style.ssty_level());
    let mut glyph_size = em;
    if is_big_op && state.style == MathStyle::Display {
        let (disp_gid, opt_scale) = ctx.faces.display_operator_variant(face_idx, gid, em);
        gid = disp_gid;
        glyph_size = em * opt_scale;
    }

    let gm = ctx.faces.glyph_metrics(face_idx, gid, glyph_size);
    let dy = if is_big_op {
        -(ctx.faces.metrics.axis_height * em) - (gm.ink_bbox.y0 + gm.ink_bbox.y1) * 0.5
    } else {
        0.0
    };
    let has_ink = gm.ink_bbox != Rect::ZERO;
    let (ink_top, ink_bottom) = (gm.ink_bbox.y0 + dy, gm.ink_bbox.y1 + dy);

    let mut b = MathBox::empty(class);
    b.width = if gm.advance > 0.0 {
        gm.advance
    } else if has_ink {
        gm.ink_bbox.width()
    } else {
        0.0
    };
    b.is_bin_atom = class == MathClass::Bin;
    b.is_char_box = !is_big_op;
    b.is_big_op = is_big_op;
    let g_ref = Some(BoxGlyphRef {
        face_idx,
        gid: gid.0,
        size: glyph_size,
        y: dy,
    });
    b.first_glyph = g_ref;
    b.last_glyph = g_ref;
    b.italic_correction = ctx.faces.italic_correction(face_idx, gid, glyph_size);
    b.top_accent_x = ctx.faces.top_accent_attachment(face_idx, gid, glyph_size);
    b.extend_vertical(ink_top, ink_bottom, has_ink, (-ink_top).max(0.0), ink_bottom.max(0.0));
    b.push_glyph(face_idx, gid.0, glyph_size, 1.0, 1.0, 0.0, dy, state.color, state.active_term);
    b
}

fn layout_number(digits: &str, ctx: &LayoutCtx<'_>, state: LayoutState) -> MathBox {
    let em = state.style.scale(ctx.font_size, ctx.faces);
    let mapped: String = match state.variant {
        Some(v) => digits.chars().map(|ch| map_math_alphanumeric(ch, v)).collect(),
        None => digits.to_string(),
    };
    layout_char_sequence(&mapped, digits, MathClass::Ord, em, ctx, state)
}

fn layout_char_sequence(
    mapped: &str,
    raw_fallback: &str,
    class: MathClass,
    em: f64,
    ctx: &LayoutCtx<'_>,
    state: LayoutState,
) -> MathBox {
    let ssty = state.style.ssty_level();
    if ssty == 0
        && let Some(rb) = &ctx.faces.rb_math
        && mapped.chars().all(|ch| ctx.faces.faces[0].glyph_index(ch).is_some())
    {
        return shape_math_word(mapped, class, em, rb, ctx, state);
    }

    let mut b = MathBox::empty(class);
    let mut x = 0.0_f64;
    for (ch, fb) in mapped.chars().zip(raw_fallback.chars()) {
        let Some((face_idx, mut gid)) =
            ctx.faces.resolve_char(ch).or_else(|| ctx.faces.resolve_char(fb))
        else {
            continue;
        };
        gid = ctx.faces.ssty_glyph(face_idx, gid, ssty);
        let gm = ctx.faces.glyph_metrics(face_idx, gid, em);
        let g_ref = BoxGlyphRef {
            face_idx,
            gid: gid.0,
            size: em,
            y: 0.0,
        };
        if b.first_glyph.is_none() {
            b.first_glyph = Some(g_ref);
        }
        b.last_glyph = Some(g_ref);
        b.extend_vertical(
            gm.ink_bbox.y0,
            gm.ink_bbox.y1,
            gm.ink_bbox != Rect::ZERO,
            gm.ascent,
            gm.descent,
        );
        b.push_glyph(face_idx, gid.0, em, 1.0, 1.0, x, 0.0, state.color, state.active_term);
        x += gm.advance;
    }
    b.width = x;
    b
}

fn shape_math_word(
    text: &str,
    class: MathClass,
    em: f64,
    rb: &rustybuzz::Face<'_>,
    ctx: &LayoutCtx<'_>,
    state: LayoutState,
) -> MathBox {
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.set_direction(rustybuzz::Direction::LeftToRight);
    let shaped = rustybuzz::shape(rb, &[], buffer);
    let scale = em / f64::from(ctx.faces.faces[0].units_per_em().max(1));

    let mut b = MathBox::empty(class);
    let mut x = 0.0_f64;
    for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        let gid = ttf_parser::GlyphId(info.glyph_id as u16);
        let gx = x + f64::from(pos.x_offset) * scale;
        let gy = -(f64::from(pos.y_offset) * scale);
        let gm = ctx.faces.glyph_metrics(0, gid, em);
        let g_ref = BoxGlyphRef {
            face_idx: 0,
            gid: gid.0,
            size: em,
            y: gy,
        };
        if b.first_glyph.is_none() {
            b.first_glyph = Some(g_ref);
        }
        b.last_glyph = Some(g_ref);
        b.extend_vertical(
            gm.ink_bbox.y0 + gy,
            gm.ink_bbox.y1 + gy,
            gm.ink_bbox != Rect::ZERO,
            (-gm.ink_bbox.y0 - gy).max(0.0),
            (gm.ink_bbox.y1 + gy).max(0.0),
        );
        b.push_glyph(0, gid.0, em, 1.0, 1.0, gx, gy, state.color, state.active_term);
        x += f64::from(pos.x_advance) * scale;
    }
    b.width = x;
    b
}

fn layout_text_run(
    text: &str,
    ctx: &LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    let em = state.style.scale(ctx.font_size, ctx.faces);
    let space_w = 0.28 * em;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        let mut b = MathBox::empty(MathClass::Ord);
        b.width = text.chars().count() as f64 * space_w;
        return Ok(b);
    }

    let leading = text.chars().take_while(|c| c.is_whitespace()).count();
    let trailing = text.chars().rev().take_while(|c| c.is_whitespace()).count();
    let color_f32 = state.color.map(|c| f32::from(c) / 255.0);
    let compiled = compile_text_fast(
        trimmed,
        &ctx.bundle.body_family,
        ctx.bundle.body_weight,
        &ctx.bundle.body_style,
        em as f32,
        color_f32,
        0.0,
        0.0,
        ctx.font_ctx,
    )?;

    let mut paths = compiled.glyphs;
    let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
    for g in &paths {
        if g.opacity > 0.0 && g.bounds.width().is_finite() {
            min_x = min_x.min(g.bounds.x0);
            max_x = max_x.max(g.bounds.x1);
        }
    }
    if !min_x.is_finite() {
        (min_x, max_x) = (0.0, 0.0);
    }

    let dx = leading as f64 * space_w - min_x;
    let dy = -f64::from(compiled.baseline_offset);
    let mut b = MathBox::empty(MathClass::Ord);
    for g in &mut paths {
        g.translate((dx, dy));
        if g.opacity > 0.0 && g.bounds.height().is_finite() {
            b.extend_vertical(
                g.bounds.y0,
                g.bounds.y1,
                true,
                (-g.bounds.y0).max(0.0),
                g.bounds.y1.max(0.0),
            );
        }
    }
    b.ascent = b.ascent.max(f64::from(compiled.ascent));
    b.descent = b.descent.max((-f64::from(compiled.descent)).max(0.0));
    b.width = leading as f64 * space_w + (max_x - min_x).max(0.0) + trailing as f64 * space_w;
    b.items.push(PlacedItem::Paths {
        paths,
        term_idx: state.active_term,
    });
    Ok(b)
}
