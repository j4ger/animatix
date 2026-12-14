//! Owned, ordered scene operations produced by timeline evaluation.
//!
//! Scene is the renderer boundary: it owns paths, paints, fonts, glyphs,
//! images, and effect-scope inputs without owning a GPU device or a renderer
//! scene. Backends translate Draw values into their own encoding.

mod artwork;
mod draw;
mod flags;
mod glyphs;
mod shading;
mod spatial;

#[cfg(test)]
mod tests;

use std::sync::{Arc, LazyLock};

pub use artwork::VectorArtwork;
pub use draw::{
    BackdropDraw, DashSpec, Draw, DrawBrush, FilterDraw, Glyph, GlyphRun, SampledDraw,
    StrokeRectDraw, StrokeStyle,
};
pub use flags::SceneFlags;
pub use glyphs::DrawGlyphs;
pub use kurbo::Stroke;
use kurbo::{Affine, BezPath, Rect, RoundedRect, Shape};
pub use peniko::{BlendMode, Brush, Color, Fill, FontData, ImageBrush};
pub use spatial::{
    FaceArtwork, SPATIAL_NEAR_W, SpatialLayer, SpatialMaterial, SpatialMesh, SpatialMeshPrefix,
    SpatialPatch, SpatialPattern, SpatialShape, SpatialTexture, SpatialTextureFilter,
};

use crate::timeline::effects::{EffectChain, EffectRegion, PendingBackdrop};

const SHAPE_PATH_TOLERANCE: f64 = 0.1;

static EMPTY_DRAWS: LazyLock<Arc<Vec<Draw>>> = LazyLock::new(|| Arc::new(Vec::new()));

/// A sequence of owned, copy-on-write drawing operations.
#[derive(Clone)]
pub struct Scene {
    draws: Arc<Vec<Draw>>,
    flags: SceneFlags,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            draws: Arc::clone(&EMPTY_DRAWS),
            flags: SceneFlags::EMPTY,
        }
    }
}

impl PartialEq for Scene {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.draws, &other.draws) || *self.draws == *other.draws
    }
}

/// Whether a filter result is drawn at its place in the scene or after the
/// ordinary scene content has been rendered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompositePlacement {
    /// Draw at the Filter's painter-order position.
    Inline,
    /// Draw after the main scene, matching the tail-Filter fast path.
    AfterScene,
}

impl Scene {
    /// Conservative bitmask of special draw categories recorded in this scene.
    #[inline]
    pub fn flags(&self) -> SceneFlags {
        self.flags
    }

    #[inline]
    fn push_draw(&mut self, draw: Draw) {
        self.flags = self.flags.union(SceneFlags::from_draw(&draw));
        Arc::make_mut(&mut self.draws).push(draw);
    }

    /// Create an empty scene.
    pub fn new() -> Self {
        Self::default()
    }

    /// Read the operations in painter order.
    pub fn draws(&self) -> &[Draw] {
        &self.draws
    }

    pub(crate) fn spatial_layer(&mut self, layer: SpatialLayer) {
        self.flags = self.flags.union(SceneFlags::HAS_SPATIAL);
        Arc::make_mut(&mut self.draws).push(Draw::Spatial {
            layer: layer.into(),
            transform: Affine::IDENTITY,
        });
    }

    pub(crate) fn sampled_layer(
        &mut self,
        scene: Self,
        rect: Rect,
        extent: [u32; 2],
        alternative: Option<(Self, f32)>,
    ) {
        if !scene.draws.is_empty() || alternative.is_some() {
            self.flags = self.flags.union(SceneFlags::HAS_SAMPLED);
            Arc::make_mut(&mut self.draws).push(Draw::Sampled(Box::new(SampledDraw {
                scene,
                alternative,
                rect,
                extent,
                transform: Affine::IDENTITY,
            })));
        }
    }

    /// Consume the scene and return its owned operations.
    pub fn into_draws(self) -> Vec<Draw> {
        Arc::unwrap_or_clone(self.draws)
    }

    /// Clear all operations while retaining the allocated buffer when uniquely owned.
    pub fn reset(&mut self) {
        self.flags = SceneFlags::EMPTY;
        if let Some(draws) = Arc::get_mut(&mut self.draws) {
            draws.clear();
        } else {
            self.draws = Arc::clone(&EMPTY_DRAWS);
        }
    }

    /// Append another scene, optionally applying an outer transform.
    pub fn append(&mut self, other: &Self, transform: Option<Affine>) {
        if other.draws.is_empty() {
            return;
        }
        let Some(transform) = transform else {
            if self.draws.is_empty() {
                self.draws = Arc::clone(&other.draws);
                self.flags = other.flags;
            } else {
                self.flags = self.flags.union(other.flags);
                Arc::make_mut(&mut self.draws).extend(other.draws.iter().cloned());
            }
            return;
        };
        self.flags = self.flags.union(other.flags);
        let dst = Arc::make_mut(&mut self.draws);
        dst.reserve(other.draws.len());
        dst.extend(other.draws.iter().cloned().map(|draw| draw.transformed(transform)));
    }

    /// Fill a shared path with zero geometry cloning.
    pub fn fill_path(
        &mut self,
        rule: Fill,
        transform: Affine,
        brush: impl Into<DrawBrush>,
        brush_transform: Option<Affine>,
        path: Arc<BezPath>,
    ) {
        Arc::make_mut(&mut self.draws).push(Draw::Fill {
            path,
            rule,
            transform,
            brush: brush.into(),
            brush_transform: brush_transform.map(Box::new),
        });
    }

    /// Fill an axis-aligned rectangle without allocating a `BezPath`.
    pub fn fill_rect(
        &mut self,
        rule: Fill,
        transform: Affine,
        brush: impl Into<DrawBrush>,
        brush_transform: Option<Affine>,
        rect: Rect,
    ) {
        Arc::make_mut(&mut self.draws).push(Draw::FillRect {
            rect,
            rule,
            transform,
            brush: brush.into(),
            brush_transform: brush_transform.map(Box::new),
        });
    }

    /// Fill a shape with a solid, gradient, or image brush.
    pub fn fill(
        &mut self,
        rule: Fill,
        transform: Affine,
        brush: impl Into<DrawBrush>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
    ) {
        self.fill_path(rule, transform, brush, brush_transform, Arc::new(shape_to_path(shape)));
    }

    /// Stroke a shared path with zero geometry cloning.
    pub fn stroke_path(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<DrawBrush>,
        brush_transform: Option<Affine>,
        path: Arc<BezPath>,
    ) {
        Arc::make_mut(&mut self.draws).push(Draw::Stroke {
            path,
            style: StrokeStyle::from(style),
            transform,
            brush: brush.into(),
            brush_transform: brush_transform.map(Box::new),
        });
    }

    /// Stroke an axis-aligned rectangle without allocating a `BezPath`.
    pub fn stroke_rect(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<DrawBrush>,
        brush_transform: Option<Affine>,
        rect: Rect,
    ) {
        Arc::make_mut(&mut self.draws).push(Draw::StrokeRect(Box::new(StrokeRectDraw {
            rect,
            style: StrokeStyle::from(style),
            transform,
            brush: brush.into(),
            brush_transform: brush_transform.map(Box::new),
        })));
    }

    /// Stroke a shape.
    pub fn stroke(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<DrawBrush>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
    ) {
        self.stroke_path(style, transform, brush, brush_transform, Arc::new(shape_to_path(shape)));
    }

    /// Paint a rounded rectangle in fill-then-stroke order from one shared contour.
    pub(crate) fn draw_rounded_rect(
        &mut self,
        shape: &RoundedRect,
        transform: Affine,
        fill: Option<Color>,
        stroke: Option<(Stroke, Color)>,
    ) {
        if fill.is_none() && stroke.is_none() {
            return;
        }

        // A single cubic per corner is the usual case. The iterator can add
        // more cubics to meet the same tolerance as the generic shape paths.
        let mut raw = BezPath::with_capacity(10);
        raw.extend(shape.path_elements(SHAPE_PATH_TOLERANCE));
        let path = Arc::new(raw);
        let draws = Arc::make_mut(&mut self.draws);
        if let Some(color) = fill {
            draws.push(Draw::Fill {
                path: Arc::clone(&path),
                rule: Fill::NonZero,
                transform,
                brush: color.into(),
                brush_transform: None,
            });
        }
        if let Some((style, color)) = stroke {
            draws.push(Draw::Stroke {
                path,
                style: StrokeStyle::from(&style),
                transform,
                brush: color.into(),
                brush_transform: None,
            });
        }
    }

    /// Push a shared path clip with no blend mode.
    pub fn push_clip_path(&mut self, fill: Fill, transform: Affine, clip: Arc<BezPath>) {
        Arc::make_mut(&mut self.draws).push(Draw::Push {
            clip,
            fill,
            transform,
            blend: None,
            alpha: 1.0,
        });
    }

    /// Push a path clip with no blend mode.
    pub fn push_clip(&mut self, fill: Fill, transform: Affine, clip: &impl Shape) {
        self.push_clip_path(fill, transform, Arc::new(shape_to_path(clip)));
    }

    /// Push a shared path clip with a blend mode and opacity.
    pub fn push_layer_path(
        &mut self,
        fill: Fill,
        blend: BlendMode,
        alpha: f32,
        transform: Affine,
        clip: Arc<BezPath>,
    ) {
        if blend != BlendMode::default() {
            self.flags = self.flags.union(SceneFlags::HAS_BACKDROP_BLEND);
        }
        Arc::make_mut(&mut self.draws).push(Draw::Push {
            clip,
            fill,
            transform,
            blend: Some(blend),
            alpha,
        });
    }

    /// Push a path clip with a blend mode and opacity.
    pub fn push_layer(
        &mut self,
        fill: Fill,
        blend: BlendMode,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
    ) {
        self.push_layer_path(fill, blend, alpha, transform, Arc::new(shape_to_path(clip)));
    }

    /// Pop the most recently pushed clip or blend layer.
    pub fn pop_layer(&mut self) {
        Arc::make_mut(&mut self.draws).push(Draw::Pop);
    }

    /// Draw a blurred rounded rectangle clipped to shape.
    pub fn draw_blurred_rounded_rect_in(
        &mut self,
        shape: &impl Shape,
        transform: Affine,
        rect: Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
    ) {
        Arc::make_mut(&mut self.draws).push(Draw::BlurredRect {
            clip: Arc::new(shape_to_path(shape)),
            transform,
            rect,
            color,
            corner: radius as f32,
            std_dev: std_dev as f32,
        });
    }

    /// Draw an unbounded blurred rounded rectangle.
    pub fn draw_blurred_rounded_rect(
        &mut self,
        transform: Affine,
        rect: Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
    ) {
        let pad = 2.5 * std_dev;
        let clip = rect.inflate(pad, pad);
        self.draw_blurred_rounded_rect_in(&clip, transform, rect, color, radius, std_dev);
    }

    /// Draw an image brush at its natural pixel dimensions.
    pub fn draw_image(&mut self, image: &ImageBrush, transform: Affine) {
        let rect = Rect::new(0.0, 0.0, f64::from(image.image.width), f64::from(image.image.height));
        self.fill_rect(Fill::NonZero, transform, Brush::Image(image.clone()), None, rect);
    }

    /// Record a symbolic external-texture draw.
    pub fn draw_texture(&mut self, id: u64, rect: Rect, opacity: f32, transform: Affine) {
        self.flags = self.flags.union(SceneFlags::HAS_TEXTURE);
        Arc::make_mut(&mut self.draws).push(Draw::Texture {
            id,
            rect,
            opacity,
            transform,
        });
    }

    /// Record a Filter scope operation.
    pub fn push_filter(
        &mut self,
        scene: Scene,
        region: Option<EffectRegion>,
        chain: EffectChain,
        opacity: f32,
        placement: CompositePlacement,
    ) {
        self.flags = self.flags.union(SceneFlags::HAS_EFFECTS).union(SceneFlags::HAS_FILTER);
        Arc::make_mut(&mut self.draws).push(Draw::Filter(Box::new(FilterDraw {
            scene,
            region,
            chain,
            opacity,
            placement,
        })));
    }

    /// Record one deferred backdrop filter and its child scene.
    pub fn push_backdrop(&mut self, backdrop: PendingBackdrop, children: Scene) {
        self.flags = self.flags.union(SceneFlags::HAS_EFFECTS);
        Arc::make_mut(&mut self.draws)
            .push(Draw::Backdrop(Box::new(BackdropDraw { backdrop, children })));
    }
}

fn shape_to_path(shape: &impl Shape) -> BezPath {
    let mut path = BezPath::new();
    path.extend(shape.path_elements(SHAPE_PATH_TOLERANCE));
    path
}
