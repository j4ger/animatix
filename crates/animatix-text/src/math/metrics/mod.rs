//! OpenType `MATH` font resolution, table constants, and glyph stretching.

mod constants;
mod faces;
mod resolve;
mod stretch;

pub use crate::font_context::DEFAULT_MATH_FONT_FAMILY;

pub(crate) use constants::MathMetrics;
pub(crate) use faces::{GlyphMetrics, MathFaces};
pub(crate) use resolve::{MathFontBundle, accent_glyph_chars};
pub(crate) use stretch::{GlyphPiece, StretchedGlyph};
