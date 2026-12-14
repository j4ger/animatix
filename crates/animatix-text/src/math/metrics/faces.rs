//! Parsed math font faces, glyph measurements, and OpenType `MATH`/`GSUB` queries.

use kurbo::Rect;
use ttf_parser::GlyphId;

use super::MathMetrics;
use super::resolve::math_char_fallback;
use crate::math::layout_extras::{MathKernCorner, gsub_feature_glyph, math_kern_at_glyph};

/// Metrics for a single positioned glyph in y-down points relative to baseline.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GlyphMetrics {
    pub advance: f64,
    pub ink_bbox: Rect,
    pub ascent: f64,
    pub descent: f64,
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

    pub(super) fn math_table(&self) -> Option<ttf_parser::math::Table<'a>> {
        self.faces[0].tables().math
    }

    pub(super) fn upm0(&self) -> f64 {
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
}
