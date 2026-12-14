//! Paint shading helpers for installed 3D model face scenes.

use std::sync::Arc;

use super::{Brush, Color, Draw, DrawBrush, Scene};

impl Scene {
    /// Modulate the paint on an installed model face while retaining coverage,
    /// including antialiased glyphs, transparent image pixels and gradient stops.
    pub(crate) fn shade_paints(&mut self, factor: f32) {
        fn shade(color: &mut Color, factor: f32) {
            for channel in &mut color.components[..3] {
                *channel *= factor;
            }
        }
        fn shade_brush(brush: &mut Brush, factor: f32) {
            match brush {
                Brush::Solid(color) => shade(color, factor),
                Brush::Gradient(g) => {
                    for stop in g.stops.iter_mut() {
                        let mut color: Color = stop.color.to_alpha_color();
                        shade(&mut color, factor);
                        stop.color = peniko::color::DynamicColor::from_alpha_color(color);
                    }
                },
                Brush::Image(b) => {
                    let mut pixels = b.image.data.data().to_vec();
                    for rgba in pixels.as_chunks_mut::<4>().0 {
                        for c in &mut rgba[..3] {
                            *c = (*c as f32 * factor).round() as u8;
                        }
                    }
                    b.image.data = pixels.into();
                },
            }
        }
        fn shade_draw_brush(brush: &mut DrawBrush, factor: f32) {
            match brush {
                DrawBrush::Solid(color) => shade(color, factor),
                DrawBrush::Complex(b) => shade_brush(b, factor),
            }
        }
        if factor >= 1. || self.draws.is_empty() {
            return;
        }
        for draw in Arc::make_mut(&mut self.draws) {
            match draw {
                Draw::Fill { brush, .. }
                | Draw::FillRect { brush, .. }
                | Draw::Stroke { brush, .. } => shade_draw_brush(brush, factor),
                Draw::StrokeRect(stroke_rect) => shade_draw_brush(&mut stroke_rect.brush, factor),
                Draw::BlurredRect { color, .. } => shade(color, factor),
                Draw::Glyphs(run) => shade(&mut run.color, factor),
                Draw::Backdrop(backdrop) => backdrop.children.shade_paints(factor),
                Draw::Filter(filter) => filter.scene.shade_paints(factor),
                Draw::Sampled(sampled) => {
                    sampled.scene.shade_paints(factor);
                    if let Some((scene, _)) = &mut sampled.alternative {
                        scene.shade_paints(factor);
                    }
                },
                Draw::Spatial { layer, .. } => {
                    for patch in &mut Arc::make_mut(layer).patches {
                        for c in &mut patch.color[..3] {
                            *c *= factor;
                        }
                        if let Some(art) = &mut patch.artwork {
                            art.scene.shade_paints(factor);
                        }
                    }
                },
                Draw::Push { .. } | Draw::Pop | Draw::Texture { .. } => {},
            }
        }
    }
}
