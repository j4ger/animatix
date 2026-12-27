//! Text, code, and AsciiMath compilation: direct `rustybuzz` + `ttf-parser`
//! OpenType `MATH` layout as a pure service.
//!
//! Inputs are plain data (content strings, font settings, a font database);
//! outputs are glyph paths and metrics. No engine types, no scene graph, no
//! GPU — the engine calls this during build (text measurement feeds layout)
//! and frame evaluation (glyph runs), and the render layer only ever sees the
//! produced paths.

use kurbo::BezPath;

pub mod code_highlight;
pub mod compiler;
pub mod fast_layout;
pub mod font_context;
pub mod geometry;
pub mod math;
pub mod plain_text;
pub mod request;
pub mod transcript;

pub use code_highlight::{HighlightPalette, HighlightRole};
pub use compiler::*;
pub use fast_layout::*;
pub use font_context::*;
pub use geometry::{center_text_paths, compute_split_mask_clip, measure_text_paths};
pub use math::parser::parse_asciimath;
pub use plain_text::{is_cjk_char, is_latin_text, is_plain_text, missing_text_glyphs};
pub use request::*;

pub use kurbo::Shape;

// Crate-internal re-exports for existing unit tests
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use font_context::{BUNDLED_FONTS, BundledFont, bundled_face, system_fonts_db};

#[cfg(test)]
#[path = "tests/support.rs"]
mod test_support;

/// A glyph path extracted from text, with color and opacity.
#[derive(Debug, Clone)]
pub struct TextPath {
    /// Source row for Code, independent of wrapping and visible line numbers.
    pub source_line: Option<u32>,
    /// Half-open source range in Unicode scalar offsets for literal text.
    pub source_range: Option<[u32; 2]>,
    /// Logical trailing caret X and whether the run is right-to-left.
    pub caret: Option<(f64, bool)>,
    /// The glyph path, shared via `Arc` to avoid deep-cloning BezPath curves across caches and scenes.
    pub path: std::sync::Arc<BezPath>,
    /// Local-space clips inherited from text layout groups.
    pub clips: Vec<BezPath>,
    /// The solid glyph fill as RGBA bytes.
    pub color: [u8; 4],
    /// The opacity of the glyph (0.0–1.0).
    pub opacity: f32,
    /// Line index this glyph belongs to (0-indexed).
    pub line_idx: u16,
    /// Word index this glyph belongs to (0-indexed).
    pub word_idx: u16,
    /// Character index within the text content (0-indexed).
    pub char_idx: u16,
    /// Baseline of the glyph's line, in local coordinates.
    pub baseline_y: f64,
    /// Bounding box center of this glyph in local coordinates.
    pub glyph_center: [f32; 2],
    /// Cached bounding box of this glyph in local coordinates.
    pub bounds: kurbo::Rect,
}

impl TextPath {
    /// Translate glyph geometry and its cached spatial metadata together.
    pub fn translate(&mut self, offset: impl Into<kurbo::Vec2>) {
        let offset = offset.into();
        if offset == kurbo::Vec2::ZERO || self.path.is_empty() {
            return;
        }
        std::sync::Arc::make_mut(&mut self.path).apply_affine(kurbo::Affine::translate(offset));
        for clip in &mut self.clips {
            clip.apply_affine(kurbo::Affine::translate(offset));
        }
        self.bounds = self.bounds + offset;
        self.baseline_y += offset.y;
        if let Some((x, _)) = &mut self.caret {
            *x += offset.x;
        }
        self.glyph_center[0] += offset.x as f32;
        self.glyph_center[1] += offset.y as f32;
    }

    /// Apply an arbitrary affine transform to glyph geometry and cached spatial metadata.
    pub fn transform(&mut self, affine: kurbo::Affine) {
        if affine == kurbo::Affine::IDENTITY || self.path.is_empty() {
            return;
        }
        use kurbo::Shape as _;
        let path_mut = std::sync::Arc::make_mut(&mut self.path);
        path_mut.apply_affine(affine);
        for clip in &mut self.clips {
            clip.apply_affine(affine);
        }
        self.bounds = path_mut.bounding_box();
        let center = affine
            * kurbo::Point::new(f64::from(self.glyph_center[0]), f64::from(self.glyph_center[1]));
        self.glyph_center = [center.x as f32, center.y as f32];
        let base_pt = affine * kurbo::Point::new(0.0, self.baseline_y);
        self.baseline_y = base_pt.y;
        if let Some((x, _)) = &mut self.caret {
            let cp = affine * kurbo::Point::new(*x, self.baseline_y);
            *x = cp.x;
        }
    }

    /// Intersect the glyph with a local-space clip and update its visible bounds.
    pub fn apply_clip(&mut self, clip: &BezPath, bounds: kurbo::Rect) {
        self.bounds = self.bounds.intersect(bounds);
        if self.bounds.area() <= 0.0 {
            self.opacity = 0.0;
        } else {
            self.clips.push(clip.clone());
        }
    }

    /// Compare two outlines under a mapping, allowing small layout quantization.
    pub fn outline_matches(&self, other: &Self, transform: kurbo::Affine, tolerance: f64) -> bool {
        use kurbo::PathEl;
        let a = self.path.elements();
        let b = other.path.elements();
        let close = |a: kurbo::Point, b: kurbo::Point| ((transform * a) - b).hypot() <= tolerance;
        a.len() == b.len()
            && a.iter().zip(b).all(|(&a, &b)| match (a, b) {
                (PathEl::MoveTo(a), PathEl::MoveTo(b)) | (PathEl::LineTo(a), PathEl::LineTo(b)) => {
                    close(a, b)
                },
                (PathEl::QuadTo(a, c), PathEl::QuadTo(b, d)) => close(a, b) && close(c, d),
                (PathEl::CurveTo(a, c, e), PathEl::CurveTo(b, d, f)) => {
                    close(a, b) && close(c, d) && close(e, f)
                },
                (PathEl::ClosePath, PathEl::ClosePath) => true,
                // Distinct outline commands have no point correspondence.
                _ => false,
            })
    }

    /// Create a new TextPath with basic fields and default layout indices.
    pub fn new(path: BezPath, color: [u8; 4], opacity: f32) -> Self {
        use kurbo::Shape as _;
        let b = path.bounding_box();
        let center = if b.width().is_finite() && b.height().is_finite() {
            [((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32]
        } else {
            [0.0, 0.0]
        };
        Self {
            path: std::sync::Arc::new(path),
            clips: Vec::new(),
            color,
            opacity,
            line_idx: 0,
            source_line: None,
            source_range: None,
            caret: None,
            word_idx: 0,
            char_idx: 0,
            baseline_y: 0.0,
            glyph_center: center,
            bounds: b,
        }
    }
}

/// Convert an f32 RGBA color (0.0–1.0 components) to RGBA bytes.
pub fn f32_color_to_rgba8(color: &[f32; 4]) -> [u8; 4] {
    [
        (color[0] * 255.0) as u8,
        (color[1] * 255.0) as u8,
        (color[2] * 255.0) as u8,
        (color[3] * 255.0) as u8,
    ]
}

/// Compiled text output containing glyph paths and font metrics.
///
/// The glyph paths are centered around (0, 0) for layout positioning.
/// The metrics provide baseline information for vertical alignment.
#[derive(Clone)]
pub struct CompiledText {
    /// Glyph paths, centered around the origin.
    pub glyphs: Vec<TextPath>,
    /// Font ascent in scene units (points), i.e. distance from baseline to top of em.
    pub ascent: f32,
    /// Font descent in scene units (points), i.e. distance from baseline to bottom of em
    /// (negative).
    pub descent: f32,
    /// Offset of the baseline from the text's center (0, 0) after centering.
    /// A positive value means the baseline is above the center.
    pub baseline_offset: f32,
    /// Optional hardware glyph layout for direct Vello draw_glyphs execution.
    pub hardware_layout: Option<fast_layout::HardwareTextLayout>,
    pub layout_metrics: Option<TextLayoutMetrics>,
}

/// Untruncated line measurements before clipping and ellipsis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextLayoutMetrics {
    pub width: f32,
    pub height: f32,
    pub lines: usize,
}

#[path = "tests/text_tests.rs"]
#[cfg(all(test, feature = "bundled-fonts"))]
mod tests;

#[path = "tests/external_fonts.rs"]
#[cfg(all(test, not(feature = "bundled-fonts")))]
mod external_font_tests;

/// Conservative bounds for glyph ink in a non-variable run, in y-down em units.
pub fn font_ink_extent(data: &[u8], index: u32) -> Option<[f64; 4]> {
    let face = ttf_parser::Face::parse(data, index).ok()?;
    let b = face.global_bounding_box();
    let units = f64::from(face.units_per_em());
    Some(
        [
            f64::from(b.x_min),
            -f64::from(b.y_max),
            f64::from(b.x_max),
            -f64::from(b.y_min),
        ]
        .map(|v| v / units),
    )
}
