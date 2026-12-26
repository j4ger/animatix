//! Compact draw command types shared inside [`super::Scene`].

use std::sync::Arc;

use kurbo::{Affine, BezPath, Cap, Dashes, Join, Rect, Stroke};
use peniko::{BlendMode, Brush, Color, Fill, FontData, ImageBrush};

use super::spatial::SpatialLayer;
use super::{CompositePlacement, Scene};
use crate::timeline::effects::{EffectChain, EffectRegion, PendingBackdrop};

/// Compact brush payload: solid colors avoid allocating or inflating [`Draw`].
#[derive(Clone, Debug, PartialEq)]
pub enum DrawBrush {
    /// Solid sRGB/linear color.
    Solid(Color),
    /// Boxed gradient or image brush.
    Complex(Box<Brush>),
}

impl DrawBrush {
    /// Return the solid color if this brush is a solid color.
    pub fn as_solid(&self) -> Option<Color> {
        match self {
            Self::Solid(color) => Some(*color),
            Self::Complex(brush) => match &**brush {
                Brush::Solid(color) => Some(*color),
                _ => None,
            },
        }
    }

    /// Return the image brush if this brush paints an image.
    pub fn as_image(&self) -> Option<&ImageBrush> {
        match self {
            Self::Complex(brush) => match &**brush {
                Brush::Image(image) => Some(image),
                _ => None,
            },
            Self::Solid(_) => None,
        }
    }

    /// Return the gradient if this brush paints a gradient.
    pub fn as_gradient(&self) -> Option<&peniko::Gradient> {
        match self {
            Self::Complex(brush) => match &**brush {
                Brush::Gradient(gradient) => Some(gradient),
                _ => None,
            },
            Self::Solid(_) => None,
        }
    }
}

impl From<Color> for DrawBrush {
    fn from(color: Color) -> Self {
        Self::Solid(color)
    }
}

impl From<Brush> for DrawBrush {
    fn from(brush: Brush) -> Self {
        match brush {
            Brush::Solid(color) => Self::Solid(color),
            other => Self::Complex(Box::new(other)),
        }
    }
}

impl From<&Brush> for DrawBrush {
    fn from(brush: &Brush) -> Self {
        match brush {
            Brush::Solid(color) => Self::Solid(*color),
            other => Self::Complex(Box::new(other.clone())),
        }
    }
}

impl From<peniko::Gradient> for DrawBrush {
    fn from(gradient: peniko::Gradient) -> Self {
        Self::Complex(Box::new(Brush::Gradient(gradient)))
    }
}

impl From<ImageBrush> for DrawBrush {
    fn from(image: ImageBrush) -> Self {
        Self::Complex(Box::new(Brush::Image(image)))
    }
}

/// Optional dash pattern and offset boxed off [`StrokeStyle`].
#[derive(Clone, Debug, PartialEq)]
pub struct DashSpec {
    /// Dash pattern lengths.
    pub pattern: Dashes,
    /// Dash phase offset.
    pub offset: f64,
}

/// Compact stroke parameters keeping non-dashed strokes heap-free.
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeStyle {
    /// Stroke width in scene units.
    pub width: f64,
    /// Miter limit multiplier.
    pub miter_limit: f64,
    /// Corner join style.
    pub join: Join,
    /// Start cap style.
    pub start_cap: Cap,
    /// End cap style.
    pub end_cap: Cap,
    /// Boxed dash configuration when dashed.
    pub dash: Option<Box<DashSpec>>,
}

impl StrokeStyle {
    /// Convert back to a full `kurbo::Stroke`.
    pub fn to_kurbo(&self) -> Stroke {
        let mut stroke = Stroke::new(self.width)
            .with_miter_limit(self.miter_limit)
            .with_join(self.join)
            .with_start_cap(self.start_cap)
            .with_end_cap(self.end_cap);
        if let Some(dash) = &self.dash {
            stroke.dash_pattern = dash.pattern.clone();
            stroke.dash_offset = dash.offset;
        }
        stroke
    }
}

impl From<&Stroke> for StrokeStyle {
    fn from(stroke: &Stroke) -> Self {
        let dash = if stroke.dash_pattern.is_empty() && stroke.dash_offset == 0.0 {
            None
        } else {
            Some(Box::new(DashSpec {
                pattern: stroke.dash_pattern.clone(),
                offset: stroke.dash_offset,
            }))
        };
        Self {
            width: stroke.width,
            miter_limit: stroke.miter_limit,
            join: stroke.join,
            start_cap: stroke.start_cap,
            end_cap: stroke.end_cap,
            dash,
        }
    }
}

impl From<Stroke> for StrokeStyle {
    fn from(stroke: Stroke) -> Self {
        Self::from(&stroke)
    }
}

/// Positioned glyph run payload shared inside [`Draw::Glyphs`].
#[derive(Clone, PartialEq)]
pub struct GlyphRun {
    /// Font bytes and collection index.
    pub font: FontData,
    /// Font size in scene units.
    pub size: f32,
    /// Run-to-scene transform.
    pub transform: Affine,
    /// Optional transform applied to each glyph outline.
    pub glyph_transform: Option<Affine>,
    /// Normalized variable-font coordinates.
    pub coords: Vec<i16>,
    /// Glyph ids and positions in local scene units.
    pub glyphs: Vec<Glyph>,
    /// Whether glyph hinting is enabled.
    pub hint: bool,
    /// Foreground paint.
    pub color: Color,
}

/// Sampled scene payload boxed inside [`Draw::Sampled`].
#[derive(Clone, PartialEq)]
pub struct SampledDraw {
    /// Paints expressed in the coordinate system of `rect`.
    pub scene: Scene,
    /// Paints to blend with the primary result and their coverage weight.
    pub alternative: Option<(Scene, f32)>,
    /// Area represented by the sample grid.
    pub rect: Rect,
    /// Sample grid dimensions.
    pub extent: [u32; 2],
    /// Additional placement applied when the containing scene is appended.
    pub transform: Affine,
}

/// Filter scope payload boxed inside [`Draw::Filter`].
#[derive(Clone, PartialEq)]
pub struct FilterDraw {
    /// Child scene content.
    pub scene: Scene,
    /// Optional region of interest in scene pixels.
    pub region: Option<EffectRegion>,
    /// Sampled effect chain.
    pub chain: EffectChain,
    /// Composite opacity.
    pub opacity: f32,
    /// Whether to composite in painter order or after the base scene.
    pub placement: CompositePlacement,
}

/// Deferred backdrop payload boxed inside [`Draw::Backdrop`].
#[derive(Clone, PartialEq)]
pub struct BackdropDraw {
    /// Backdrop blur and panel clip.
    pub backdrop: PendingBackdrop,
    /// Panel children composited above the blurred backdrop.
    pub children: Scene,
}

/// Compositing channel used to evaluate a [`MaskSpec`] matte texture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaskMode {
    /// Vector clip silhouette (`matte.a` of filled clip geometry).
    #[default]
    Clip,
    /// Coverage from the rendered matte child's alpha channel (`matte.a`).
    Alpha,
    /// Coverage from the rendered matte child's Rec.709 luminance weighted by alpha.
    Luminance,
}

/// Rasterizable soft/matte mask specification shared by [`MaskDraw`] and [`PendingBackdrop`].
#[derive(Clone, PartialEq)]
pub struct MaskSpec {
    /// Matte scene rendered into an offscreen RGBA8 buffer in scene coordinates.
    pub matte: Scene,
    /// Channel evaluation rule (`Clip`, `Alpha`, or `Luminance`).
    pub mode: MaskMode,
    /// Gaussian blur radius in scene units (`0.0` = unfeathered).
    pub feather: f32,
    /// Invert evaluated weight (`1.0 - weight`).
    pub invert: bool,
    /// Conservative scene-space ROI where mask output can be non-zero (`None` = unbounded).
    pub bounds: Option<Rect>,
}

impl MaskSpec {
    pub(crate) fn transform_in_place(&mut self, outer: Affine) {
        let mut transformed = Scene::new();
        transformed.append(&self.matte, Some(outer));
        self.matte = transformed;
        let [a, b, c, d, ..] = outer.as_coeffs();
        let scale = (a * a + b * b).sqrt().max((c * c + d * d).sqrt()) as f32;
        if scale.is_finite() {
            self.feather *= scale;
        }
        self.bounds = self.bounds.map(|r| outer.transform_rect_bbox(r));
    }
}

/// Soft-feathered or alpha/luminance matted scope boxed inside [`Draw::Mask`].
#[derive(Clone, PartialEq)]
pub struct MaskDraw {
    /// Masked child content scene.
    pub content: Scene,
    /// Matte specification applied to `content`.
    pub mask: MaskSpec,
}

/// A positioned glyph in a hardware-friendly glyph run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    /// Font glyph id.
    pub id: u32,
    /// X position in local scene units.
    pub x: f32,
    /// Y position in local scene units.
    pub y: f32,
}

/// Stroked rectangle payload boxed inside [`Draw::StrokeRect`].
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeRectDraw {
    /// Rectangle in local coordinates.
    pub rect: Rect,
    /// Stroke width, join, cap, and dash settings.
    pub style: StrokeStyle,
    /// Rect-to-scene transform.
    pub transform: Affine,
    /// Paint value, including boxed gradients or image brushes.
    pub brush: DrawBrush,
    /// Optional brush-to-rect transform.
    pub brush_transform: Option<Box<Affine>>,
}

/// A renderer-independent draw or compositing operation.
#[derive(Clone, PartialEq)]
pub enum Draw {
    /// Fill a path with a solid, gradient, or image brush.
    Fill {
        /// Shared geometry in path coordinates.
        path: Arc<BezPath>,
        /// NonZero or EvenOdd fill rule.
        rule: Fill,
        /// Path-to-scene transform.
        transform: Affine,
        /// Paint value, including boxed gradients or image brushes.
        brush: DrawBrush,
        /// Optional brush-to-path transform.
        brush_transform: Option<Box<Affine>>,
    },
    /// Fill an axis-aligned rectangle without allocating a `BezPath`.
    FillRect {
        /// Rectangle in local coordinates.
        rect: Rect,
        /// NonZero or EvenOdd fill rule.
        rule: Fill,
        /// Rect-to-scene transform.
        transform: Affine,
        /// Paint value, including boxed gradients or image brushes.
        brush: DrawBrush,
        /// Optional brush-to-rect transform.
        brush_transform: Option<Box<Affine>>,
    },
    /// Stroke a path.
    Stroke {
        /// Shared geometry in path coordinates.
        path: Arc<BezPath>,
        /// Stroke width, join, cap, and dash settings.
        style: StrokeStyle,
        /// Path-to-scene transform.
        transform: Affine,
        /// Paint value, including boxed gradients or image brushes.
        brush: DrawBrush,
        /// Optional brush-to-path transform.
        brush_transform: Option<Box<Affine>>,
    },
    /// Stroke an axis-aligned rectangle without allocating a `BezPath`.
    StrokeRect(Box<StrokeRectDraw>),
    /// Push a clipping or blend layer.
    Push {
        /// Clip geometry in local coordinates.
        clip: Arc<BezPath>,
        /// Fill rule for the clip path.
        fill: Fill,
        /// Clip-to-scene transform.
        transform: Affine,
        /// None is a plain clip; Some applies the blend mode.
        blend: Option<BlendMode>,
        /// Layer opacity.
        alpha: f32,
    },
    /// Pop the most recently pushed clip or blend layer.
    Pop,
    /// Draw a gaussian-blurred rounded rectangle.
    BlurredRect {
        /// Clip geometry in local coordinates.
        clip: Arc<BezPath>,
        /// Clip-to-scene transform.
        transform: Affine,
        /// Unblurred rounded-rectangle bounds.
        rect: Rect,
        /// Fill color.
        color: Color,
        /// Corner radius.
        corner: f32,
        /// Gaussian standard deviation.
        std_dev: f32,
    },
    /// Draw glyphs from one font run.
    Glyphs(Arc<GlyphRun>),
    /// Depth-tested primitives and mounted vector artwork.
    Spatial {
        /// Opaque geometry and installed face paints.
        layer: Arc<SpatialLayer>,
        /// Additional placement applied when the containing scene is appended.
        transform: Affine,
    },
    /// Compose a scene on a fixed sample grid before filtering its result.
    Sampled(Box<SampledDraw>),
    /// Draw an externally owned texture by symbolic id.
    ///
    /// The id is resolved by the renderer. It is not a GPU handle and does not
    /// own a texture or view.
    Texture {
        /// Renderer-owned texture identity.
        id: u64,
        /// Destination rectangle in scene coordinates.
        rect: Rect,
        /// Opacity multiplier.
        opacity: f32,
        /// Destination-to-scene transform.
        transform: Affine,
        /// Content revision for static external textures eligible for retained
        /// caching. `None` marks a dynamic texture (e.g. video or per-frame
        /// offscreen passes) that must never be cached across frames.
        static_revision: Option<u64>,
    },
    /// Apply a sampled effect chain to a child scene.
    Filter(Box<FilterDraw>),
    /// A deferred backdrop blur followed by its panel content.
    ///
    /// This remains a single queue entry so the renderer always composites the
    /// backdrop before the children and preserves ordering across backdrop scopes.
    Backdrop(Box<BackdropDraw>),
    /// Composite a child scene modulated by a soft-feathered or alpha/luminance matte.
    Mask(Box<MaskDraw>),
}

impl Draw {
    pub(crate) fn transformed(mut self, outer: Affine) -> Self {
        match &mut self {
            Self::Fill { transform, .. }
            | Self::FillRect { transform, .. }
            | Self::Stroke { transform, .. }
            | Self::Push { transform, .. }
            | Self::BlurredRect { transform, .. }
            | Self::Spatial { transform, .. }
            | Self::Texture { transform, .. } => *transform = outer * *transform,
            Self::StrokeRect(stroke_rect) => stroke_rect.transform = outer * stroke_rect.transform,
            Self::Glyphs(run) => {
                let run = Arc::make_mut(run);
                run.transform = outer * run.transform;
            },
            Self::Sampled(sampled) => sampled.transform = outer * sampled.transform,
            Self::Filter(filter) => {
                filter.chain.transform_points(outer);
                let mut transformed = Scene::new();
                transformed.append(&filter.scene, Some(outer));
                filter.scene = transformed;
            },
            Self::Backdrop(backdrop) => {
                backdrop.backdrop.chain.transform_points(outer);
                for mask in &mut backdrop.backdrop.masks {
                    mask.transform_in_place(outer);
                }
                let mut transformed = Scene::new();
                transformed.append(&backdrop.children, Some(outer));
                backdrop.children = transformed;
            },
            Self::Mask(mask_draw) => {
                let mut transformed = Scene::new();
                transformed.append(&mask_draw.content, Some(outer));
                mask_draw.content = transformed;
                mask_draw.mask.transform_in_place(outer);
            },
            Self::Pop => {},
        }
        self
    }
}
