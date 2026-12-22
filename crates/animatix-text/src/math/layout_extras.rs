//! Extended math layouters and OpenType GSUB/kern helpers: braces, stacks,
//! aligned rows, wide vector accents, cancel slashes, GSUB feature lookups, and
//! `MATH.kern_info` staircase kerning.

use animatix_core::error::RenderError;
use kurbo::{BezPath, Point, Rect, Vec2};
use ttf_parser::GlyphId;
use ttf_parser::gsub::{SingleSubstitution, SubstitutionSubtable};
use ttf_parser::math::Kern;

use super::ast::{AccentKind, MathClass, MathNode};
use super::emit::{MathBox, PlacedItem};
use super::layout::{LayoutCtx, LayoutState, layout_node, tex_spacing};
use super::layout_nodes::push_stretched_pieces;
use super::metrics::MathFaces;
use crate::TextPath;

/// Corner selector for OpenType `MATH.glyph_info.kern_infos`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MathKernCorner {
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
}

/// Apply an OpenType `GSUB` single or alternate substitution feature (such as
/// `ssty`, `dtls`, or `flac`) on `face`.
pub(super) fn gsub_feature_glyph(
    face: &ttf_parser::Face<'_>,
    tag: [u8; 4],
    gid: GlyphId,
    alt_idx: Option<u16>,
) -> GlyphId {
    let Some(gsub) = face.tables().gsub else {
        return gid;
    };
    let Some(feature) = gsub.features.find(ttf_parser::Tag::from_bytes(&tag)) else {
        return gid;
    };
    for lookup_idx in feature.lookup_indices {
        let Some(lookup) = gsub.lookups.get(lookup_idx) else {
            continue;
        };
        for sub_idx in 0..lookup.subtables.len() {
            let Some(sub) = lookup.subtables.get::<SubstitutionSubtable>(sub_idx) else {
                continue;
            };
            match sub {
                SubstitutionSubtable::Single(SingleSubstitution::Format1 { coverage, delta })
                    if coverage.get(gid).is_some() =>
                {
                    return GlyphId((i32::from(gid.0) + i32::from(delta)) as u16);
                },
                SubstitutionSubtable::Single(SingleSubstitution::Format2 {
                    coverage,
                    substitutes,
                }) => {
                    if let Some(i) = coverage.get(gid)
                        && let Some(sub_gid) = substitutes.get(i)
                    {
                        return sub_gid;
                    }
                },
                SubstitutionSubtable::Alternate(alt) => {
                    if let Some(alt_i) = alt_idx
                        && let Some(i) = alt.coverage.get(gid)
                        && let Some(set) = alt.alternate_sets.get(i)
                        && let Some(sub_gid) =
                            set.alternates.get(alt_i).or_else(|| set.alternates.get(0))
                    {
                        return sub_gid;
                    }
                },
                _ => {}, // Contextual/ligature subtables do not map single feature glyphs.
            }
        }
    }
    gid
}

/// Evaluate a staircase `(heights, kerns)` callback table at `height_du` in design units.
pub(crate) fn eval_staircase_kern(
    count: u16,
    mut height_at: impl FnMut(u16) -> Option<i16>,
    mut kern_at: impl FnMut(u16) -> Option<i16>,
    height_du: f64,
) -> i16 {
    let mut idx = count;
    for i in 0..count {
        if let Some(h) = height_at(i)
            && height_du < f64::from(h)
        {
            idx = i;
            break;
        }
    }
    kern_at(idx).unwrap_or(0)
}

fn eval_math_kern(kern: &Kern<'_>, height_du: f64) -> i16 {
    eval_staircase_kern(
        kern.count(),
        |i| kern.height(i).map(|v| v.value),
        |i| kern.kern(i).map(|v| v.value),
        height_du,
    )
}

/// Query `MATH.glyph_info.kern_infos` for `gid` at `height_pts` (y-up relative to
/// glyph baseline) in points; returns `0.0` when the table or corner is absent.
pub(crate) fn math_kern_at_glyph(
    faces: &MathFaces<'_>,
    face_idx: usize,
    gid: GlyphId,
    height_pts: f64,
    corner: MathKernCorner,
    font_size: f64,
) -> f64 {
    if face_idx != 0 || font_size <= 0.0 {
        return 0.0;
    }
    let Some(ki) = faces.faces[0]
        .tables()
        .math
        .and_then(|m| m.glyph_info)
        .and_then(|gi| gi.kern_infos)
        .and_then(|kis| kis.get(gid))
    else {
        return 0.0;
    };
    let corner_kern = match corner {
        MathKernCorner::TopRight => ki.top_right,
        MathKernCorner::TopLeft => ki.top_left,
        MathKernCorner::BottomRight => ki.bottom_right,
        MathKernCorner::BottomLeft => ki.bottom_left,
    };
    let Some(kern) = corner_kern else {
        return 0.0;
    };
    let scale = font_size / f64::from(faces.faces[0].units_per_em().max(1));
    f64::from(eval_math_kern(&kern, height_pts / scale)) * scale
}

pub(super) fn push_vector_path(
    out: &mut MathBox,
    path: BezPath,
    color: [u8; 4],
    term_idx: Option<usize>,
) {
    let tp = TextPath::new(path, color, 1.0);
    let b = tp.bounds;
    if b.width().is_finite() && b.height().is_finite() && b != Rect::ZERO {
        out.extend_vertical(b.y0, b.y1, true, (-b.y0).max(0.0), b.y1.max(0.0));
    }
    out.items.push(PlacedItem::Paths {
        paths: vec![tp],
        term_idx,
    });
}

fn body_y_span(body: &MathBox, em: f64) -> (f64, f64) {
    if body.has_ink {
        (body.ink_top, body.ink_bottom)
    } else {
        (-0.5 * em, 0.0)
    }
}

fn ensure_min_width(body: &mut MathBox, min_w: f64) -> f64 {
    if body.width < min_w {
        let dx = (min_w - body.width) * 0.5;
        body.translate(dx, 0.0);
        body.width = min_w;
    }
    body.width
}

/// Lay out `cancel(body)` by drawing a diagonal slash from bottom-left to top-right.
pub(super) fn layout_cancel(
    mut body_box: MathBox,
    em: f64,
    rule_thickness: f64,
    state: LayoutState,
) -> MathBox {
    let pad_x = 0.05 * em;
    let pad_y = 0.08 * em;
    let (body_top, body_bot) = body_y_span(&body_box, em);
    let inner_w = body_box.width.max(0.4 * em);
    body_box.translate(pad_x + (inner_w - body_box.width) * 0.5, 0.0);
    let total_w = inner_w + 2.0 * pad_x;

    let p0 = Point::new(0.0, body_bot + pad_y);
    let p1 = Point::new(total_w, body_top - pad_y);
    let dir = Vec2::new(p1.x - p0.x, p1.y - p0.y);
    let len = dir.hypot().max(1e-6);
    let half_t = (rule_thickness * em * 0.6).max(0.025 * em);
    let normal = Vec2::new(-dir.y / len, dir.x / len) * half_t;

    let mut path = BezPath::new();
    path.move_to(p0 + normal);
    path.line_to(p1 + normal);
    path.line_to(p1 - normal);
    path.line_to(p0 - normal);
    path.close_path();

    body_box.width = total_w;
    body_box.is_char_box = false;
    body_box.is_big_op = false;
    body_box.first_glyph = None;
    body_box.last_glyph = None;
    push_vector_path(&mut body_box, path, state.color, state.active_term);
    body_box
}

/// Draw vector wide accents (`WideHat`, `WideTilde`, `OverRightArrow`, wide `Vec`)
/// spanning the full width of `body_box`.
pub(super) fn layout_wide_accent_fallback(
    mut body_box: MathBox,
    kind: AccentKind,
    em: f64,
    rule_thickness: f64,
    state: LayoutState,
) -> MathBox {
    let (body_top, _) = body_y_span(&body_box, em);
    let min_w = match kind {
        AccentKind::WideHat => 0.42 * em,
        _ => 0.48 * em,
    };
    let w = ensure_min_width(&mut body_box, min_w);
    let path = match kind {
        AccentKind::WideHat => wide_hat_path(w, body_top, em),
        AccentKind::WideTilde => wide_tilde_path(w, body_top, em),
        AccentKind::OverRightArrow | AccentKind::Vec => {
            wide_arrow_path(w, body_top, em, rule_thickness)
        },
        _ => wide_hat_path(w, body_top, em),
    };
    body_box.is_char_box = false;
    body_box.is_big_op = false;
    body_box.first_glyph = None;
    body_box.last_glyph = None;
    push_vector_path(&mut body_box, path, state.color, state.active_term);
    body_box
}

fn wide_hat_path(w: f64, body_top: f64, em: f64) -> BezPath {
    let em = if em.is_finite() { em.max(0.0) } else { 0.0 };
    let cx = w * 0.5;
    let rise = (w * 0.14).clamp(0.14 * em, 0.28 * em);
    let peak_t = 0.055 * em;
    let tip_t = 0.022 * em;
    let y_inner_bot = body_top - 0.07 * em;
    let y_outer_bot = y_inner_bot - tip_t;
    let y_inner_peak = y_outer_bot - rise;
    let y_outer_peak = y_inner_peak - peak_t;

    let mut path = BezPath::new();
    path.move_to((0.0, y_outer_bot));
    path.line_to((cx, y_outer_peak));
    path.line_to((w, y_outer_bot));
    path.line_to((w, y_inner_bot));
    path.line_to((cx, y_inner_peak));
    path.line_to((0.0, y_inner_bot));
    path.close_path();
    path
}

fn wide_tilde_path(w: f64, body_top: f64, em: f64) -> BezPath {
    let em = if em.is_finite() { em.max(0.0) } else { 0.0 };
    let amp = (w * 0.075).clamp(0.06 * em, 0.13 * em);
    let mid_y = body_top - 0.10 * em - 1.1 * amp;
    let mid_half = 0.028 * em;
    let end_half = 0.012 * em;
    let ctrl_y = 1.35 * amp;

    let mut path = BezPath::new();
    path.move_to((0.0, mid_y + 0.25 * amp - end_half));
    path.curve_to(
        (0.18 * w, mid_y - ctrl_y - mid_half),
        (0.35 * w, mid_y - ctrl_y - mid_half),
        (0.50 * w, mid_y - mid_half),
    );
    path.curve_to(
        (0.65 * w, mid_y + ctrl_y - mid_half),
        (0.82 * w, mid_y + ctrl_y - mid_half),
        (w, mid_y - 0.25 * amp - end_half),
    );
    path.line_to((w, mid_y - 0.25 * amp + end_half));
    path.curve_to(
        (0.82 * w, mid_y + ctrl_y + mid_half),
        (0.65 * w, mid_y + ctrl_y + mid_half),
        (0.50 * w, mid_y + mid_half),
    );
    path.curve_to(
        (0.35 * w, mid_y - ctrl_y + mid_half),
        (0.18 * w, mid_y - ctrl_y + mid_half),
        (0.0, mid_y + 0.25 * amp + end_half),
    );
    path.close_path();
    path
}

fn wide_arrow_path(w: f64, body_top: f64, em: f64, rule_thickness: f64) -> BezPath {
    let half_t = (rule_thickness * em * 0.5).max(0.021 * em);
    let head_len = (0.22 * em).min(w * 0.35);
    let head_half_h = (0.11 * em).max(half_t * 2.4);
    let cy = body_top - 0.11 * em - head_half_h;
    let stem_x1 = w - head_len * 0.65;
    let barb_x = w - head_len;

    let mut path = BezPath::new();
    path.move_to((0.0, cy - half_t));
    path.line_to((stem_x1, cy - half_t));
    path.line_to((barb_x, cy - head_half_h));
    path.line_to((w, cy));
    path.line_to((barb_x, cy + head_half_h));
    path.line_to((stem_x1, cy + half_t));
    path.line_to((0.0, cy + half_t));
    path.close_path();
    path
}

fn horizontal_brace_path(x0: f64, w: f64, y_end: f64, over: bool, em: f64) -> (BezPath, f64) {
    let dir = if over { -1.0 } else { 1.0 };
    let brace_h = (0.30 * em).min(w * 0.40).max(0.20 * em);
    let arm_t = (0.048 * em).max(0.03 * em);
    let r = (0.16 * em).min(w * 0.24);
    let cx = x0 + w * 0.5;
    let x1 = x0 + w;
    let y_arm = y_end + dir * brace_h * 0.44;
    let y_tip = y_end + dir * brace_h;
    let y_out = y_arm + dir * arm_t * 0.5;
    let y_in = y_arm - dir * arm_t * 0.5;
    let y_tip_in = y_tip - dir * arm_t * 0.90;

    let mut path = BezPath::new();
    path.move_to((x0, y_end));
    path.curve_to((x0, y_arm + dir * arm_t * 0.6), (x0 + 0.45 * r, y_out), (x0 + r, y_out));
    path.line_to((cx - r, y_out));
    path.curve_to(
        (cx - 0.45 * r, y_out),
        (cx - 0.12 * r, y_tip - dir * brace_h * 0.14),
        (cx, y_tip),
    );
    path.curve_to(
        (cx + 0.12 * r, y_tip - dir * brace_h * 0.14),
        (cx + 0.45 * r, y_out),
        (cx + r, y_out),
    );
    path.line_to((x1 - r, y_out));
    path.curve_to((x1 - 0.45 * r, y_out), (x1, y_arm + dir * arm_t * 0.6), (x1, y_end));
    path.curve_to(
        (x1 - 0.15 * r, y_arm - dir * arm_t * 0.45),
        (x1 - 0.5 * r, y_in),
        (x1 - r, y_in),
    );
    path.line_to((cx + r, y_in));
    path.curve_to(
        (cx + 0.45 * r, y_in),
        (cx + 0.14 * r, y_tip_in - dir * brace_h * 0.14),
        (cx, y_tip_in),
    );
    path.curve_to(
        (cx - 0.14 * r, y_tip_in - dir * brace_h * 0.14),
        (cx - 0.45 * r, y_in),
        (cx - r, y_in),
    );
    path.line_to((x0 + r, y_in));
    path.curve_to((x0 + 0.5 * r, y_in), (x0 + 0.15 * r, y_arm - dir * arm_t * 0.45), (x0, y_end));
    path.close_path();
    (path, y_tip)
}

/// Lay out `overbrace(body, label)` / `underbrace(body, label)`.
pub(super) fn layout_brace(
    over: bool,
    body: &MathNode,
    label: Option<&MathNode>,
    ctx: &mut LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    let mut body_box = layout_node(
        body,
        ctx,
        LayoutState {
            dotless: false,
            ..state
        },
    )?;
    let mut label_box = label
        .map(|lbl| {
            layout_node(
                lbl,
                ctx,
                LayoutState {
                    style: state.style.script(),
                    cramped: !over,
                    dotless: false,
                    limits_override: None,
                    ..state
                },
            )
        })
        .transpose()?;

    let em = state.style.scale(ctx.font_size, ctx.faces);
    let body_w = body_box.width.max(0.5 * em);
    let label_w = label_box.as_ref().map_or(0.0, |b| b.width.max(0.0));
    let total_w = body_w.max(label_w);
    let (body_top, body_bot) = body_y_span(&body_box, em);
    let y_end = if over {
        body_top - 0.10 * em
    } else {
        body_bot + 0.10 * em
    };

    let brace_x0 = (total_w - body_w) * 0.5;
    body_box.translate((total_w - body_box.width) * 0.5, 0.0);

    let mut out = MathBox::empty(MathClass::Ord);
    out.width = total_w;
    out.absorb(body_box);

    let brace_ch = if over { '\u{23DE}' } else { '\u{23DF}' };
    let y_tip = if let Some((fi, gid)) = ctx.faces.resolve_char(brace_ch)
        && let Some(h_str) = ctx.faces.stretch_horizontal(fi, gid, body_w, em)
        && h_str.ink_bbox.width() >= body_w * 0.85
    {
        let dx = brace_x0 + (body_w - h_str.ink_bbox.width()) * 0.5 - h_str.ink_bbox.x0;
        let (dy, tip) = if over {
            let dy = y_end - h_str.ink_bbox.y1;
            (dy, h_str.ink_bbox.y0 + dy)
        } else {
            let dy = y_end - h_str.ink_bbox.y0;
            (dy, h_str.ink_bbox.y1 + dy)
        };
        push_stretched_pieces(&mut out, &h_str, dx, dy, em, state.color, state.active_term);
        tip
    } else {
        let (brace_path, y_tip) = horizontal_brace_path(brace_x0, body_w, y_end, over, em);
        push_vector_path(&mut out, brace_path, state.color, state.active_term);
        y_tip
    };

    if let Some(lbl) = &mut label_box {
        let lbl_dx = (total_w - lbl.width) * 0.5;
        let lbl_dy = if over {
            let bot = if lbl.has_ink { lbl.ink_bottom } else { 0.0 };
            y_tip - 0.14 * em - bot
        } else {
            let top = if lbl.has_ink {
                lbl.ink_top
            } else {
                -0.5 * state.style.script().scale(ctx.font_size, ctx.faces)
            };
            y_tip + 0.14 * em - top
        };
        lbl.translate(lbl_dx, lbl_dy);
        out.absorb(label_box.expect("some label"));
    }
    Ok(out)
}

/// Lay out `overset(over, base)` / `underset(under, base)`, preserving `base`'s
/// outer math spacing classes.
pub(super) fn layout_stack(
    over: Option<&MathNode>,
    base: &MathNode,
    under: Option<&MathNode>,
    ctx: &mut LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    let script_style = state.style.script();
    let mut over_box = over
        .map(|n| {
            layout_node(
                n,
                ctx,
                LayoutState {
                    style: script_style,
                    cramped: false,
                    dotless: false,
                    limits_override: None,
                    ..state
                },
            )
        })
        .transpose()?;
    let mut base_box = layout_node(base, ctx, state)?;
    let mut under_box = under
        .map(|n| {
            layout_node(
                n,
                ctx,
                LayoutState {
                    style: script_style,
                    cramped: true,
                    dotless: false,
                    limits_override: None,
                    ..state
                },
            )
        })
        .transpose()?;

    let em = state.style.scale(ctx.font_size, ctx.faces);
    let gap = 0.14 * em;
    let over_w = over_box.as_ref().map_or(0.0, |b| b.width.max(0.0));
    let under_w = under_box.as_ref().map_or(0.0, |b| b.width.max(0.0));
    let max_w = base_box.width.max(over_w).max(under_w);
    let (base_top, base_bot) = body_y_span(&base_box, em);

    let mut out = MathBox::empty(base_box.left_class);
    out.left_class = base_box.left_class;
    out.right_class = base_box.right_class;
    out.width = max_w;

    if let Some(ob) = &mut over_box {
        let ob_bot = if ob.has_ink { ob.ink_bottom } else { 0.0 };
        ob.translate((max_w - ob.width) * 0.5, base_top - gap - ob_bot);
        out.absorb(over_box.expect("some over"));
    }
    base_box.translate((max_w - base_box.width) * 0.5, 0.0);
    out.absorb(base_box);
    if let Some(ub) = &mut under_box {
        let ub_top = if ub.has_ink { ub.ink_top } else { -0.4 * em };
        ub.translate((max_w - ub.width) * 0.5, base_bot + gap - ub_top);
        out.absorb(under_box.expect("some under"));
    }
    Ok(out)
}

/// Lay out `aligned(...)` or top-level `&` / `\\` multi-line math using TeX
/// right-left column pairs and vertical row stacking around the math axis.
pub(super) fn layout_aligned(
    rows: &[Vec<MathNode>],
    ctx: &mut LayoutCtx<'_>,
    state: LayoutState,
) -> Result<MathBox, RenderError> {
    let cell_state = LayoutState {
        cramped: false,
        dotless: false,
        limits_override: None,
        ..state
    };
    let em = cell_state.style.scale(ctx.font_size, ctx.faces);
    let n_cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if n_cols == 0 {
        return Ok(MathBox::empty(MathClass::Ord));
    }

    let mut cell_boxes: Vec<Vec<MathBox>> = Vec::with_capacity(rows.len());
    for row in rows {
        let mut row_boxes = Vec::with_capacity(row.len());
        for cell in row {
            row_boxes.push(layout_node(cell, ctx, cell_state)?);
        }
        cell_boxes.push(row_boxes);
    }

    let mut col_widths = vec![0.0_f64; n_cols];
    let mut pair_gaps = vec![0.0_f64; n_cols.saturating_sub(1)];
    let mut row_ascents = Vec::with_capacity(cell_boxes.len());
    let mut row_descents = Vec::with_capacity(cell_boxes.len());

    for row in &cell_boxes {
        let (mut r_asc, mut r_desc) = (0.75 * em, 0.25 * em);
        for (c, cell) in row.iter().enumerate() {
            col_widths[c] = col_widths[c].max(cell.width.max(0.0));
            r_asc = r_asc.max(cell.ascent);
            r_desc = r_desc.max(cell.descent);
            if c > 0 && (cell.has_ink || cell.width > 0.0) {
                let gap = if (c - 1) % 2 == 0 {
                    tex_spacing(MathClass::Ord, cell.left_class, cell_state.style, em)
                } else {
                    1.5 * em
                };
                pair_gaps[c - 1] = pair_gaps[c - 1].max(gap);
            }
        }
        row_ascents.push(r_asc);
        row_descents.push(r_desc);
    }

    let mut col_x = vec![0.0_f64; n_cols];
    for c in 1..n_cols {
        col_x[c] = col_x[c - 1] + col_widths[c - 1] + pair_gaps[c - 1];
    }
    let total_w = col_x[n_cols - 1] + col_widths[n_cols - 1];

    let row_gap = 0.35 * em;
    let total_h: f64 = row_ascents.iter().sum::<f64>()
        + row_descents.iter().sum::<f64>()
        + row_gap * (cell_boxes.len().saturating_sub(1)) as f64;
    let axis = ctx.faces.metrics.axis_height * em;
    let mut y_top = -axis - total_h * 0.5;

    let mut out = MathBox::empty(MathClass::Ord);
    out.width = total_w;
    for (r, row) in cell_boxes.into_iter().enumerate() {
        let row_y = y_top + row_ascents[r];
        for (c, mut cell) in row.into_iter().enumerate() {
            let align_dx = if n_cols > 1 && c % 2 == 0 {
                col_widths[c] - cell.width.max(0.0)
            } else {
                0.0
            };
            cell.translate(col_x[c] + align_dx, row_y);
            out.absorb(cell);
        }
        y_top += row_ascents[r] + row_descents[r] + row_gap;
    }
    Ok(out)
}
