//! OpenType `MATH` glyph variant selection, assembly, and fallback stretching.

use kurbo::{Rect, Vec2};
use ttf_parser::GlyphId;
use ttf_parser::math::{GlyphAssembly, GlyphConstruction, GlyphPart, GlyphVariant};

use super::MathFaces;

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

impl MathFaces<'_> {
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
