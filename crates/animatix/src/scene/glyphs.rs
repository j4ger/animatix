//! Builder for recording glyph runs on a [`super::Scene`].

use std::sync::Arc;

use kurbo::Affine;

use super::{Brush, Color, Draw, Fill, FontData, Glyph, GlyphRun, Scene};

impl Scene {
    /// Create a builder for recording one glyph run.
    pub fn draw_glyphs(&mut self, font: &FontData) -> DrawGlyphs<'_> {
        DrawGlyphs {
            scene: self,
            font: font.clone(),
            size: 16.0,
            transform: Affine::IDENTITY,
            glyph_transform: None,
            coords: Vec::new(),
            hint: false,
            color: Color::BLACK,
            alpha: 1.0,
        }
    }
}

/// Builder for a glyph run.
pub struct DrawGlyphs<'a> {
    scene: &'a mut Scene,
    font: FontData,
    size: f32,
    transform: Affine,
    glyph_transform: Option<Affine>,
    coords: Vec<i16>,
    hint: bool,
    color: Color,
    alpha: f32,
}

impl DrawGlyphs<'_> {
    /// Set the run transform.
    pub fn transform(mut self, transform: Affine) -> Self {
        self.transform = transform;
        self
    }

    /// Set an optional per-glyph transform.
    pub fn glyph_transform(mut self, transform: Option<Affine>) -> Self {
        self.glyph_transform = transform;
        self
    }

    /// Set the run's font size.
    pub fn font_size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// Set the variable-font coordinates.
    pub fn normalized_coords(mut self, coords: &[i16]) -> Self {
        self.coords.clear();
        self.coords.extend_from_slice(coords);
        self
    }

    /// Set the run's foreground paint.
    pub fn brush(mut self, brush: &Brush) -> Self {
        self.color = match brush {
            Brush::Solid(color) => *color,
            _ => Color::WHITE,
        };
        self
    }

    /// Set an additional alpha multiplier for the foreground paint.
    pub fn brush_alpha(mut self, alpha: f32) -> Self {
        self.alpha = alpha;
        self
    }

    /// Enable or disable glyph hinting.
    pub fn hint(mut self, hint: bool) -> Self {
        self.hint = hint;
        self
    }

    /// Finish the run and record its glyphs.
    pub fn draw(self, _fill: Fill, glyphs: impl IntoIterator<Item = Glyph>) {
        let color = self.color.with_alpha(self.color.components[3] * self.alpha);
        Arc::make_mut(&mut self.scene.draws).push(Draw::Glyphs(Box::new(GlyphRun {
            font: self.font,
            size: self.size,
            transform: self.transform,
            glyph_transform: self.glyph_transform,
            coords: self.coords,
            glyphs: glyphs.into_iter().collect(),
            hint: self.hint,
            color,
        })));
    }
}
