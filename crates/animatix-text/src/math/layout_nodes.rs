//! Composite math node layouters: fractions, scripts/limits, roots,
//! delimiters, accents, and matrices.

use animatix_core::error::RenderError;
use kurbo::Rect;
use ttf_parser::GlyphId;

use super::ast::{AccentKind, MathClass, MathNode};
use super::emit::{BoxGlyphRef, MathBox};
use super::layout::{LayoutCtx, LayoutState, MathStyle, layout_node};
use super::layout_extras::{MathKernCorner, layout_cancel, layout_wide_accent_fallback};
use super::metrics::{MathFaces, MathMetrics, StretchedGlyph, accent_glyph_chars};

pub(super) fn layout_frac(
    num: &MathNode,
    den: &MathNode,
    bar: bool,
    ctx: &mut LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    let mut num_box = layout_node(
        num,
        ctx,
        LayoutState {
            style: state.style.numerator(),
            dotless: false,
            ..state
        },
    )?;
    let mut den_box = layout_node(
        den,
        ctx,
        LayoutState {
            style: state.style.denominator(),
            cramped: true,
            dotless: false,
            ..state
        },
    )?;

    let em = state.style.scale(ctx.font_size, ctx.faces);
    let m = &ctx.faces.metrics;
    let disp = state.style == MathStyle::Display;
    let content_w = num_box.width.max(den_box.width);

    if bar {
        let axis = m.axis_height * em;
        let rule_t = m.fraction_rule_thickness * em;
        let (rule_top, rule_bot) = (-axis - rule_t * 0.5, -axis + rule_t * 0.5);
        let shift_up = (if disp {
            m.fraction_num_display_shift_up
        } else {
            m.fraction_num_shift_up
        }) * em;
        let shift_down = (if disp {
            m.fraction_den_display_shift_down
        } else {
            m.fraction_den_shift_down
        }) * em;
        let num_gap = (if disp {
            m.fraction_num_display_gap_min
        } else {
            m.fraction_num_gap_min
        }) * em;
        let den_gap = (if disp {
            m.fraction_den_display_gap_min
        } else {
            m.fraction_den_gap_min
        }) * em;

        let num_y = (-shift_up).min(rule_top - num_gap - num_box.ink_bottom);
        let den_y = shift_down.max(rule_bot + den_gap - den_box.ink_top);
        let side = 0.04 * em;
        let total_w = content_w + 4.0 * side;
        num_box.translate((total_w - num_box.width) * 0.5, num_y);
        den_box.translate((total_w - den_box.width) * 0.5, den_y);

        let mut out = MathBox::empty(MathClass::Ord);
        out.width = total_w;
        out.absorb(num_box);
        out.push_rule(
            Rect::new(side, rule_top, total_w - side, rule_bot),
            state.color,
            state.active_term,
        );
        out.absorb(den_box);
        Ok(out)
    } else {
        let shift_up = (if disp {
            m.stack_top_display_shift_up
        } else {
            m.stack_top_shift_up
        }) * em;
        let shift_down = (if disp {
            m.stack_bottom_display_shift_down
        } else {
            m.stack_bottom_shift_down
        }) * em;
        let gap_min = (if disp {
            m.stack_display_gap_min
        } else {
            m.stack_gap_min
        }) * em;
        let (mut num_y, mut den_y) = (-shift_up, shift_down);
        let gap = (den_y + den_box.ink_top) - (num_y + num_box.ink_bottom);
        if gap < gap_min {
            let half_fix = (gap_min - gap) * 0.5;
            num_y -= half_fix;
            den_y += half_fix;
        }
        num_box.translate((content_w - num_box.width) * 0.5, num_y);
        den_box.translate((content_w - den_box.width) * 0.5, den_y);

        let mut out = MathBox::empty(MathClass::Ord);
        out.width = content_w;
        out.absorb(num_box);
        out.absorb(den_box);
        Ok(out)
    }
}

fn extract_limits_override(node: &MathNode) -> Option<bool> {
    match node {
        MathNode::StyleOverride {
            limits: Some(b), ..
        } => Some(*b),
        MathNode::StyleOverride {
            limits: None, body, ..
        }
        | MathNode::Term { body, .. }
        | MathNode::Color { body, .. }
        | MathNode::Styled { body, .. } => extract_limits_override(body),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn pair_math_kern(
    faces: &MathFaces<'_>,
    base: BoxGlyphRef,
    script: BoxGlyphRef,
    script_dy: f64,
    y1: f64,
    y2: f64,
    base_corner: MathKernCorner,
    script_corner: MathKernCorner,
) -> f64 {
    let eval_at = |y_probe: f64| {
        faces.math_kern_at(
            base.face_idx,
            GlyphId(base.gid),
            base.y - y_probe,
            base_corner,
            base.size,
        ) + faces.math_kern_at(
            script.face_idx,
            GlyphId(script.gid),
            (script_dy + script.y) - y_probe,
            script_corner,
            script.size,
        )
    };
    eval_at(y1).max(eval_at(y2))
}

pub(super) fn layout_scripts(
    base: &MathNode,
    sub: Option<&MathNode>,
    sup: Option<&MathNode>,
    limits: bool,
    limits_override: Option<bool>,
    ctx: &mut LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    let base_box = layout_node(base, ctx, state)?;
    let script_style = state.style.script();
    let mut sub_box = sub
        .map(|n| {
            layout_node(
                n,
                ctx,
                LayoutState {
                    style: script_style,
                    cramped: true,
                    dotless: false,
                    ..state
                },
            )
        })
        .transpose()?;
    let mut sup_box = sup
        .map(|n| {
            layout_node(
                n,
                ctx,
                LayoutState {
                    style: script_style,
                    dotless: false,
                    ..state
                },
            )
        })
        .transpose()?;

    let em = state.style.scale(ctx.font_size, ctx.faces);
    let m = &ctx.faces.metrics;
    let stack_limits = limits_override
        .or_else(|| extract_limits_override(base))
        .unwrap_or(limits && state.style == MathStyle::Display);
    if stack_limits {
        return Ok(place_stacked_limits(base_box, sub_box, sup_box, em, m));
    }

    let allow_drop = base_box.has_ink && !base_box.is_char_box;
    let mut sup_y = 0.0_f64;
    if let Some(sup_b) = &sup_box {
        let shift_up = (if state.cramped {
            m.superscript_shift_up_cramped
        } else {
            m.superscript_shift_up
        }) * em;
        let bottom_min = -m.superscript_bottom_min * em - sup_b.ink_bottom;
        sup_y = (-shift_up).min(bottom_min);
        if allow_drop {
            sup_y = sup_y.min(base_box.ink_top + m.superscript_baseline_drop_max * em);
        }
    }

    let mut sub_y = 0.0_f64;
    if let Some(sub_b) = &sub_box {
        let top_max = -m.subscript_top_max * em - sub_b.ink_top;
        sub_y = (m.subscript_shift_down * em).max(top_max);
        if allow_drop {
            sub_y = sub_y.max(base_box.ink_bottom + m.subscript_baseline_drop_min * em);
        }
    }

    if let (Some(sub_b), Some(sup_b)) = (&sub_box, &sup_box) {
        let gap_min = m.sub_superscript_gap_min * em;
        let gap = (sub_y + sub_b.ink_top) - (sup_y + sup_b.ink_bottom);
        if gap < gap_min {
            let needed = gap_min - gap;
            let room = ((sup_y + sup_b.ink_bottom)
                - (-m.superscript_bottom_max_with_subscript * em))
                .max(0.0);
            let raise = needed.min(room);
            sup_y -= raise;
            sub_y += needed - raise;
        }
    }

    let (mut sub_x, mut sup_x) = if base_box.is_big_op {
        ((base_box.width - base_box.italic_correction).max(0.0), base_box.width)
    } else {
        (base_box.width, base_box.width + base_box.italic_correction)
    };
    if let (Some(bg), Some(sup_b)) = (base_box.last_glyph, &sup_box)
        && let Some(sg) = sup_b.first_glyph
    {
        sup_x = (sup_x
            + pair_math_kern(
                ctx.faces,
                bg,
                sg,
                sup_y,
                sup_y + sup_b.ink_bottom,
                base_box.ink_top,
                MathKernCorner::TopRight,
                MathKernCorner::BottomLeft,
            ))
        .max(0.0);
    }
    if let (Some(bg), Some(sub_b)) = (base_box.last_glyph, &sub_box)
        && let Some(sg) = sub_b.first_glyph
    {
        sub_x = (sub_x
            + pair_math_kern(
                ctx.faces,
                bg,
                sg,
                sub_y,
                sub_y + sub_b.ink_top,
                base_box.ink_bottom,
                MathKernCorner::BottomRight,
                MathKernCorner::TopLeft,
            ))
        .max(0.0);
    }

    let mut total_w = base_box.width;
    if let Some(sub_b) = &mut sub_box {
        sub_b.translate(sub_x, sub_y);
        total_w = total_w.max(sub_x + sub_b.width);
    }
    if let Some(sup_b) = &mut sup_box {
        sup_b.translate(sup_x, sup_y);
        total_w = total_w.max(sup_x + sup_b.width);
    }
    if sub_box.is_some() || sup_box.is_some() {
        total_w += m.space_after_script * em;
    }

    let mut out = MathBox::empty(base_box.left_class);
    out.left_class = base_box.left_class;
    out.right_class = base_box.right_class;
    out.width = total_w;
    out.absorb(base_box);
    if let Some(sub_b) = sub_box {
        out.absorb(sub_b);
    }
    if let Some(sup_b) = sup_box {
        out.absorb(sup_b);
    }
    Ok(out)
}

fn place_stacked_limits(
    mut base: MathBox,
    sub: Option<MathBox>,
    sup: Option<MathBox>,
    em: f64,
    m: &MathMetrics,
) -> MathBox {
    let ic_half = base.italic_correction * 0.5;
    let sup_w = sup.as_ref().map_or(0.0, |b| b.width);
    let sub_w = sub.as_ref().map_or(0.0, |b| b.width);
    let max_w = base.width.max(sup_w).max(sub_w);

    let base_x = (max_w - base.width) * 0.5;
    let mut sup_x = (max_w - sup_w) * 0.5 + ic_half;
    let mut sub_x = (max_w - sub_w) * 0.5 - ic_half;
    let shift_x = (-base_x.min(sup_x).min(sub_x)).max(0.0);
    sup_x += shift_x;
    sub_x += shift_x;
    base.translate(base_x + shift_x, 0.0);

    let mut out = MathBox::empty(base.left_class);
    out.left_class = base.left_class;
    out.right_class = base.right_class;
    out.width = (base_x + shift_x + base.width)
        .max(sup.as_ref().map_or(0.0, |b| sup_x + b.width))
        .max(sub.as_ref().map_or(0.0, |b| sub_x + b.width));
    let (base_top, base_bot) = (base.ink_top, base.ink_bottom);
    out.absorb(base);

    if let Some(mut sub_b) = sub {
        let sub_y = (base_bot + m.lower_limit_baseline_drop_min * em)
            .max(base_bot + m.lower_limit_gap_min * em - sub_b.ink_top);
        sub_b.translate(sub_x, sub_y);
        out.absorb(sub_b);
    }
    if let Some(mut sup_b) = sup {
        let sup_y = (base_top - m.upper_limit_baseline_rise_min * em)
            .min(base_top - m.upper_limit_gap_min * em - sup_b.ink_bottom);
        sup_b.translate(sup_x, sup_y);
        out.absorb(sup_b);
    }
    out
}

pub(super) fn layout_root(
    index: Option<&MathNode>,
    body: &MathNode,
    ctx: &mut LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    let mut idx_box = index
        .map(|n| {
            layout_node(
                n,
                ctx,
                LayoutState {
                    style: MathStyle::ScriptScript,
                    cramped: false,
                    dotless: false,
                    ..state
                },
            )
        })
        .transpose()?;
    let mut body_box = layout_node(
        body,
        ctx,
        LayoutState {
            cramped: true,
            ..state
        },
    )?;

    let em = state.style.scale(ctx.font_size, ctx.faces);
    let m = &ctx.faces.metrics;
    let rule_t = m.radical_rule_thickness * em;
    let v_gap = (if state.style == MathStyle::Display {
        m.radical_display_vertical_gap
    } else {
        m.radical_vertical_gap
    }) * em;
    let body_top = if body_box.has_ink {
        body_box.ink_top
    } else {
        -0.5 * em
    };
    let body_bot = if body_box.has_ink {
        body_box.ink_bottom
    } else {
        0.0
    };
    let overbar_bot = body_top - v_gap;
    let overbar_top = overbar_bot - rule_t;
    let target_h = (body_bot + v_gap * 0.35 - overbar_top).max(em);

    let (rad_face, rad_gid) = ctx
        .faces
        .resolve_char('\u{221A}')
        .ok_or_else(|| RenderError::TextCompilation("Math font is missing radical sign".into()))?;
    let rad = ctx.faces.stretch_vertical(rad_face, rad_gid, target_h, em);
    let rad_ink_h = rad.ink_bbox.height().max(target_h);
    let rad_dy = overbar_top - rad.ink_bbox.y0;
    let rad_ink_bot = rad.ink_bbox.y1 + rad_dy;

    let mut rad_x = 0.0_f64;
    if let Some(idx_b) = &mut idx_box {
        let kern_before = m.radical_kern_before_degree * em;
        let raw_rad_x = kern_before + idx_b.width + m.radical_kern_after_degree * em;
        rad_x = raw_rad_x.max(kern_before + idx_b.width * 0.35).max(0.0);
        let idx_y = rad_ink_bot
            - m.radical_degree_bottom_raise_percent * rad_ink_h
            - idx_b.ink_bottom.max(0.0);
        idx_b.translate(kern_before.max(0.0), idx_y);
    }

    let rad_right = rad_x + rad.advance.max(rad.ink_bbox.x1);
    let body_pad = 0.06 * em;
    let body_x = rad_right + body_pad;
    let overbar_overlap = (rule_t * 0.6).min(rad.ink_bbox.width().max(0.0) * 0.15);
    let overbar_x0 = (rad_x + rad.ink_bbox.x1 - overbar_overlap).max(rad_x);
    let overbar_x1 = body_x + body_box.width + body_pad;
    body_box.translate(body_x, 0.0);

    let mut out = MathBox::empty(MathClass::Ord);
    out.width = overbar_x1;
    if let Some(idx_b) = idx_box {
        out.absorb(idx_b);
    }
    push_stretched_pieces(&mut out, &rad, rad_x, rad_dy, em, state.color, state.active_term);
    out.ascent = out.ascent.max((-overbar_top + m.radical_extra_ascender * em).max(0.0));
    out.push_rule(
        Rect::new(overbar_x0, overbar_top, overbar_x1, overbar_bot),
        state.color,
        state.active_term,
    );
    out.absorb(body_box);
    Ok(out)
}

pub(super) fn push_stretched_pieces(
    out: &mut MathBox,
    stretched: &StretchedGlyph,
    dx: f64,
    dy: f64,
    size: f64,
    color: [u8; 4],
    term_idx: Option<usize>,
) {
    if stretched.ink_bbox != Rect::ZERO {
        let (top, bot) = (stretched.ink_bbox.y0 + dy, stretched.ink_bbox.y1 + dy);
        out.extend_vertical(top, bot, true, (-top).max(0.0), bot.max(0.0));
    }
    for p in &stretched.pieces {
        out.push_glyph(
            p.face_idx,
            p.gid,
            size,
            p.scale_x,
            p.scale_y,
            dx + p.dx,
            dy + p.dy,
            color,
            term_idx,
        );
    }
}

pub(super) fn wrap_delimiters(
    mut inner: MathBox,
    left: Option<char>,
    right: Option<char>,
    inner_pad: f64,
    ctx: &LayoutCtx<'_>,
    state: LayoutState,
    preserve_bracket_class: bool,
) -> MathBox {
    let em = state.style.scale(ctx.font_size, ctx.faces);
    let axis = ctx.faces.metrics.axis_height * em;
    let above = (-inner.ink_top - axis).max(inner.ascent - axis).max(0.5 * em);
    let below = (inner.ink_bottom + axis).max(inner.descent + axis).max(0.5 * em);
    let target_h = (2.0 * above.max(below)).max(em);

    let stretch_delim = |ch: char| {
        let (fi, gid) = ctx.faces.resolve_char(ch)?;
        Some(ctx.faces.stretch_vertical(fi, gid, target_h, em))
    };
    let left_stretched = left.and_then(stretch_delim);
    let right_stretched = right.and_then(stretch_delim);

    let mut out = MathBox::empty(MathClass::Ord);
    if preserve_bracket_class {
        out.left_class = match left {
            Some('(' | '[' | '{' | '\u{27E8}' | '\u{230A}' | '\u{2308}') => MathClass::Open,
            _ => MathClass::Ord,
        };
        out.right_class = match right {
            Some(')' | ']' | '}' | '\u{27E9}' | '\u{230B}' | '\u{2309}') => MathClass::Close,
            _ => MathClass::Ord,
        };
    }

    let mut x = 0.0_f64;
    if let Some(ls) = &left_stretched {
        let shift_x = (-ls.ink_bbox.x0).max(0.0);
        let dy = -axis - (ls.ink_bbox.y0 + ls.ink_bbox.y1) * 0.5;
        push_stretched_pieces(&mut out, ls, x + shift_x, dy, em, state.color, state.active_term);
        x += shift_x + ls.advance.max(ls.ink_bbox.x1);
    }

    x += inner_pad;
    inner.translate(x, 0.0);
    x += inner.width + inner_pad;
    out.absorb(inner);

    if let Some(rs) = &right_stretched {
        let shift_x = (-rs.ink_bbox.x0).max(0.0);
        let dy = -axis - (rs.ink_bbox.y0 + rs.ink_bbox.y1) * 0.5;
        push_stretched_pieces(&mut out, rs, x + shift_x, dy, em, state.color, state.active_term);
        x += shift_x + rs.advance.max(rs.ink_bbox.x1);
    }
    out.width = x;
    out
}

pub(super) fn layout_accent(
    kind: AccentKind,
    body: &MathNode,
    ctx: &mut LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    let is_top_accent = accent_glyph_chars(kind).is_some();
    let cramped = !matches!(kind, AccentKind::Underline | AccentKind::Cancel);
    let mut body_box = layout_node(
        body,
        ctx,
        LayoutState {
            cramped,
            dotless: is_top_accent,
            ..state
        },
    )?;
    let em = state.style.scale(ctx.font_size, ctx.faces);
    let m = &ctx.faces.metrics;

    if kind == AccentKind::Cancel {
        return Ok(layout_cancel(body_box, em, m.fraction_rule_thickness, state));
    }

    let Some((primary_ch, fallback_ch, is_wide)) = accent_glyph_chars(kind) else {
        body_box.is_char_box = false;
        body_box.is_big_op = false;
        body_box.first_glyph = None;
        body_box.last_glyph = None;
        return Ok(layout_rule_accent(
            body_box,
            matches!(kind, AccentKind::Overline),
            em,
            m,
            state,
        ));
    };

    let use_wide_vec =
        kind == AccentKind::Vec && !body_box.is_char_box && body_box.width > 0.75 * em;
    let body_top = if body_box.has_ink {
        body_box.ink_top
    } else {
        -0.5 * em
    };
    let lift = ((-body_top) - m.accent_base_height * em).max(0.0);

    if is_wide || use_wide_vec {
        if !use_wide_vec
            && let Some((acc_face, acc_gid)) = ctx
                .faces
                .resolve_char(primary_ch)
                .or_else(|| ctx.faces.resolve_char(fallback_ch))
            && let Some(h_str) = ctx.faces.stretch_horizontal(acc_face, acc_gid, body_box.width, em)
            && h_str.ink_bbox.width() >= body_box.width * 0.80
        {
            let acc_x = body_box.width * 0.5 - (h_str.ink_bbox.x0 + h_str.ink_bbox.x1) * 0.5;
            let acc_y = clamp_accent_y(-lift, body_top, h_str.ink_bbox.y1, em);
            push_stretched_pieces(
                &mut body_box,
                &h_str,
                acc_x,
                acc_y,
                em,
                state.color,
                state.active_term,
            );
            body_box.is_char_box = false;
            body_box.is_big_op = false;
            body_box.first_glyph = None;
            body_box.last_glyph = None;
            return Ok(body_box);
        }
        return Ok(layout_wide_accent_fallback(
            body_box,
            kind,
            em,
            m.overbar_rule_thickness,
            state,
        ));
    }

    let Some((acc_face, mut acc_gid)) = ctx
        .faces
        .resolve_char(primary_ch)
        .or_else(|| ctx.faces.resolve_char(fallback_ch))
    else {
        return Ok(body_box);
    };
    if -body_top > m.flattened_accent_base_height * em {
        acc_gid = ctx.faces.flac_glyph(acc_face, acc_gid);
    }

    let acc_gm = ctx.faces.glyph_metrics(acc_face, acc_gid, em);
    let base_anchor = body_box.top_accent_x.unwrap_or(body_box.width * 0.5);
    let acc_anchor = ctx
        .faces
        .top_accent_attachment(acc_face, acc_gid, em)
        .unwrap_or((acc_gm.ink_bbox.x0 + acc_gm.ink_bbox.x1) * 0.5);
    let acc_x = base_anchor - acc_anchor;
    let acc_y = clamp_accent_y(-lift, body_top, acc_gm.ink_bbox.y1, em);
    let (acc_top, acc_bot) = (acc_y + acc_gm.ink_bbox.y0, acc_y + acc_gm.ink_bbox.y1);
    body_box.extend_vertical(
        acc_top,
        acc_bot,
        acc_gm.ink_bbox != Rect::ZERO,
        (-acc_top).max(0.0),
        acc_bot.max(0.0),
    );
    body_box.is_char_box = false;
    body_box.is_big_op = false;
    body_box.first_glyph = None;
    body_box.last_glyph = None;
    body_box.push_glyph(
        acc_face,
        acc_gid.0,
        em,
        1.0,
        1.0,
        acc_x,
        acc_y,
        state.color,
        state.active_term,
    );
    Ok(body_box)
}

fn layout_rule_accent(
    mut body_box: MathBox,
    is_over: bool,
    em: f64,
    m: &MathMetrics,
    state: LayoutState,
) -> MathBox {
    let w = body_box.width.max(0.2 * em);
    body_box.width = w;
    let (top, bot) = if is_over {
        let base = if body_box.has_ink {
            body_box.ink_top
        } else {
            -0.5 * em
        };
        let bot = base - m.overbar_vertical_gap * em;
        let top = bot - m.overbar_rule_thickness * em;
        body_box.ascent = body_box.ascent.max((-top + m.overbar_extra_ascender * em).max(0.0));
        (top, bot)
    } else {
        let base = if body_box.has_ink {
            body_box.ink_bottom
        } else {
            0.0
        };
        let top = base + m.underbar_vertical_gap * em;
        let bot = top + m.underbar_rule_thickness * em;
        body_box.descent = body_box.descent.max((bot + m.underbar_extra_descender * em).max(0.0));
        (top, bot)
    };
    body_box.push_rule(Rect::new(0.0, top, w, bot), state.color, state.active_term);
    body_box
}

fn clamp_accent_y(initial_y: f64, body_top: f64, acc_ink_y1: f64, em: f64) -> f64 {
    let gap = body_top - (initial_y + acc_ink_y1);
    let (min_gap, max_gap) = (0.04 * em, 0.18 * em);
    if gap < min_gap {
        body_top - min_gap - acc_ink_y1
    } else if gap > max_gap {
        body_top - max_gap - acc_ink_y1
    } else {
        initial_y
    }
}

pub(super) fn layout_matrix(
    rows: &[Vec<MathNode>],
    left: Option<char>,
    right: Option<char>,
    ctx: &mut LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    let cell_state = LayoutState {
        style: state.style.matrix_cell(),
        cramped: false,
        dotless: false,
        ..state
    };
    let em = cell_state.style.scale(ctx.font_size, ctx.faces);
    let n_cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut cell_boxes: Vec<Vec<MathBox>> = Vec::with_capacity(rows.len());
    for row in rows {
        let mut row_boxes = Vec::with_capacity(row.len());
        for cell in row {
            row_boxes.push(layout_node(cell, ctx, cell_state)?);
        }
        cell_boxes.push(row_boxes);
    }

    let mut col_widths = vec![0.0_f64; n_cols];
    let mut row_ascents = Vec::with_capacity(cell_boxes.len());
    let mut row_descents = Vec::with_capacity(cell_boxes.len());
    for row in &cell_boxes {
        let (mut r_asc, mut r_desc) = (0.72 * em, 0.22 * em);
        for (c, cell) in row.iter().enumerate() {
            col_widths[c] = col_widths[c].max(cell.width);
            r_asc = r_asc.max(cell.ascent);
            r_desc = r_desc.max(cell.descent);
        }
        row_ascents.push(r_asc);
        row_descents.push(r_desc);
    }

    let (col_gap, row_gap) = (0.65 * em, 0.35 * em);
    let total_w: f64 = col_widths.iter().sum::<f64>() + col_gap * (n_cols.saturating_sub(1)) as f64;
    let total_h: f64 = row_ascents.iter().sum::<f64>()
        + row_descents.iter().sum::<f64>()
        + row_gap * (cell_boxes.len().saturating_sub(1)) as f64;

    let axis = ctx.faces.metrics.axis_height * state.style.scale(ctx.font_size, ctx.faces);
    let left_align_cells = left == Some('{') && right.is_none();
    let mut y_top = -axis - total_h * 0.5;
    let mut grid = MathBox::empty(MathClass::Ord);
    grid.width = total_w;

    for (r, row) in cell_boxes.into_iter().enumerate() {
        let row_y = y_top + row_ascents[r];
        let mut col_x = 0.0_f64;
        for (c, mut cell) in row.into_iter().enumerate() {
            let align_dx = if left_align_cells {
                0.0
            } else {
                (col_widths[c] - cell.width) * 0.5
            };
            cell.translate(col_x + align_dx, row_y);
            grid.absorb(cell);
            col_x += col_widths[c] + col_gap;
        }
        y_top += row_ascents[r] + row_descents[r] + row_gap;
    }

    let inner_pad = if left.is_some() || right.is_some() {
        0.14 * em
    } else {
        0.0
    };
    Ok(wrap_delimiters(grid, left, right, inner_pad, ctx, state, false))
}
