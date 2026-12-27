//! Owned, ordered scene operations produced by timeline evaluation.
//!
//! Scene is the renderer boundary: it owns paths, paints, fonts, glyphs,
//! images, and effect-scope inputs without owning a GPU device or a renderer
//! scene. Backends translate Draw values into their own encoding.

mod draw;
pub mod geom_kernel;
mod spatial;
mod spatial_shape;

use std::sync::{Arc, LazyLock};

pub use draw::{
    BackdropDraw, DashSpec, Draw, DrawBrush, FilterDraw, Glyph, GlyphRun, MaskDraw, MaskMode,
    MaskSpec, SampledDraw, StrokeRectDraw, StrokeStyle,
};
pub use kurbo::Stroke;
use kurbo::{Affine, BezPath, Rect, RoundedRect, Shape};
pub use peniko::{BlendMode, Brush, Color, Fill, FontData, ImageBrush};
pub use spatial::{
    FaceArtwork, LightingProfile, SPATIAL_NEAR_W, SpatialCylinderData, SpatialDof,
    SpatialFaceShadow, SpatialFog, SpatialLayer, SpatialLightingPreset, SpatialMaterial,
    SpatialMesh, SpatialMeshData, SpatialMeshPrefix, SpatialNpr, SpatialPatch, SpatialPattern,
    SpatialPointLight, SpatialPointLightsUniform, SpatialShadowConfig, SpatialShape,
    SpatialSphereData, SpatialTexture, SpatialTextureFilter, SpatialWireframe,
    next_spatial_mesh_id,
};

use crate::timeline::effects::{EffectChain, EffectRegion, PendingBackdrop};

const SHAPE_PATH_TOLERANCE: f64 = 0.1;

static EMPTY_DRAWS: LazyLock<Arc<Vec<Draw>>> = LazyLock::new(|| Arc::new(Vec::new()));

/// Compact bitmask summarizing special draw categories present in a [`Scene`].
///
/// Maintained conservatively in O(1) as draws are recorded or appended so
/// renderers can skip O(N) scans over [`Scene::draws`] on plain 2D frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SceneFlags(u8);

impl SceneFlags {
    /// No special draw categories present.
    pub const EMPTY: Self = Self(0);
    /// Scene contains at least one `Draw::Filter` or `Draw::Backdrop`.
    pub const HAS_EFFECTS: Self = Self(1 << 0);
    /// Scene contains at least one `Draw::Push` with a non-default blend mode.
    pub const HAS_BACKDROP_BLEND: Self = Self(1 << 1);
    /// Scene contains at least one `Draw::Spatial`.
    pub const HAS_SPATIAL: Self = Self(1 << 2);
    /// Scene contains at least one `Draw::Sampled`.
    pub const HAS_SAMPLED: Self = Self(1 << 3);
    /// Scene contains at least one `Draw::Texture`.
    pub const HAS_TEXTURE: Self = Self(1 << 4);
    /// Scene contains at least one `Draw::Filter`.
    pub const HAS_FILTER: Self = Self(1 << 5);
    /// Conservative mask covering all flags.
    pub const ALL: Self = Self(0b0011_1111);

    /// Whether every bit in `other` is set in `self`.
    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Whether any bit in `other` is set in `self`.
    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    /// Bitwise union of two flag sets.
    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether no flags are set.
    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Classify a single [`Draw`] into its flag bits.
    #[inline]
    pub fn from_draw(draw: &Draw) -> Self {
        match draw {
            Draw::Filter(_) => Self::HAS_EFFECTS.union(Self::HAS_FILTER),
            Draw::Backdrop(_) | Draw::Mask(_) => Self::HAS_EFFECTS,
            Draw::Push {
                blend: Some(mode), ..
            } if *mode != BlendMode::default() => Self::HAS_BACKDROP_BLEND,
            Draw::Spatial { .. } => Self::HAS_SPATIAL,
            Draw::Sampled(_) => Self::HAS_SAMPLED,
            Draw::Texture { .. } => Self::HAS_TEXTURE,
            Draw::Fill { .. }
            | Draw::FillRect { .. }
            | Draw::Stroke { .. }
            | Draw::StrokeRect(_)
            | Draw::Push { .. }
            | Draw::Pop
            | Draw::BlurredRect { .. }
            | Draw::Glyphs(_) => Self::EMPTY,
        }
    }

    /// Compute flags by scanning a slice of draws.
    pub fn from_draws(draws: &[Draw]) -> Self {
        draws.iter().fold(Self::EMPTY, |acc, draw| acc.union(Self::from_draw(draw)))
    }
}

/// Optional producer hint identifying a leading or trailing draw span whose
/// contents are invariant across frames while `len` and `signature` match.
///
/// Maintained conservatively: mutating or appending to a [`Scene`] invalidates
/// `static_suffix`, and clearing or re-shading invalidates both hints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StaticSpanHint {
    /// Number of draws in the static span (`0..len` for prefix, `draws.len() - len..` for suffix).
    pub len: usize,
    /// Deterministic 64-bit signature covering timeline identity, epoch, root range,
    /// dimensions, background, debug options, and camera transform.
    pub signature: u64,
}

/// A sequence of owned, copy-on-write drawing operations.
#[derive(Clone)]
pub struct Scene {
    draws: Arc<Vec<Draw>>,
    flags: SceneFlags,
    static_prefix: Option<StaticSpanHint>,
    static_suffix: Option<StaticSpanHint>,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            draws: Arc::clone(&EMPTY_DRAWS),
            flags: SceneFlags::EMPTY,
            static_prefix: None,
            static_suffix: None,
        }
    }
}

impl PartialEq for Scene {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.draws, &other.draws) || *self.draws == *other.draws
    }
}

/// Static vector ink shared by all instances of an authored component.
#[derive(Clone)]
pub struct VectorArtwork {
    scene: Scene,
    /// Local ink extent, including strokes.
    pub bounds: Rect,
}

impl std::fmt::Debug for VectorArtwork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VectorArtwork")
            .field("draws", &self.scene.draws.len())
            .field("bounds", &self.bounds)
            .finish()
    }
}

impl VectorArtwork {
    pub(crate) fn from_draws(draws: impl Iterator<Item = Draw>) -> Result<Option<Self>, String> {
        let mut scene = Scene::new();
        let mut bounds: Option<Rect> = None;
        for draw in draws {
            let extent = match &draw {
                Draw::Fill {
                    path, transform, ..
                } => Some(transform.transform_rect_bbox(path.bounding_box())),
                Draw::FillRect {
                    rect, transform, ..
                } => Some(transform.transform_rect_bbox(*rect)),
                Draw::Stroke {
                    path,
                    style,
                    transform,
                    ..
                } => {
                    let outline =
                        kurbo::stroke(&**path, &style.to_kurbo(), &Default::default(), 0.1);
                    Some(transform.transform_rect_bbox(outline.bounding_box()))
                },
                Draw::StrokeRect(stroke_rect) => {
                    let outline = kurbo::stroke(
                        stroke_rect.rect.path_elements(SHAPE_PATH_TOLERANCE),
                        &stroke_rect.style.to_kurbo(),
                        &Default::default(),
                        0.1,
                    );
                    Some(stroke_rect.transform.transform_rect_bbox(outline.bounding_box()))
                },
                Draw::BlurredRect {
                    clip, transform, ..
                } => Some(transform.transform_rect_bbox(clip.bounding_box())),
                Draw::Glyphs(run) => glyph_run_bounds(run),
                Draw::Push { .. } | Draw::Pop => None,
                Draw::Spatial { .. }
                | Draw::Sampled(_)
                | Draw::Texture { .. }
                | Draw::Filter(_)
                | Draw::Backdrop(_)
                | Draw::Mask(_) => {
                    return Err(
                        "vector artwork supports path paints, glyphs, blurred rectangles and clipping"
                            .into(),
                    );
                },
            };
            if let Some(ink) = extent {
                bounds = Some(bounds.map_or(ink, |b| b.union(ink)));
            }
            scene.push_draw(draw);
        }
        Ok(bounds.map(|bounds| Self { scene, bounds }))
    }

    pub(crate) fn paint(&self, scene: &mut Scene, transform: Affine, opacity: f32) {
        if opacity <= 0.0 {
            return;
        }
        if opacity < 1.0 {
            scene.push_layer(
                Fill::NonZero,
                BlendMode::default(),
                opacity,
                transform,
                &self.bounds.inflate(1., 1.),
            );
        }
        scene.append(&self.scene, Some(transform));
        if opacity < 1.0 {
            scene.pop_layer();
        }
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

    /// Optional hint describing a leading static span of draws (`0..hint.len`).
    #[inline]
    pub fn static_prefix(&self) -> Option<StaticSpanHint> {
        self.static_prefix
    }

    /// Optional hint describing a trailing static span of draws (`draws.len() - hint.len..`).
    #[inline]
    pub fn static_suffix(&self) -> Option<StaticSpanHint> {
        self.static_suffix
    }

    /// Attach or clear the leading static-span hint.
    ///
    /// Hints with `len == 0` or `len > self.draws.len()` are normalized to `None`.
    #[inline]
    pub fn set_static_prefix(&mut self, hint: Option<StaticSpanHint>) {
        self.static_prefix = hint.filter(|h| h.len > 0 && h.len <= self.draws.len());
    }

    /// Attach or clear the trailing static-span hint.
    ///
    /// Hints with `len == 0` or `len > self.draws.len()` are normalized to `None`.
    #[inline]
    pub fn set_static_suffix(&mut self, hint: Option<StaticSpanHint>) {
        self.static_suffix = hint.filter(|h| h.len > 0 && h.len <= self.draws.len());
    }

    #[inline]
    pub(crate) fn push_draw(&mut self, draw: Draw) {
        self.static_suffix = None;
        self.flags = self.flags.union(SceneFlags::from_draw(&draw));
        Arc::make_mut(&mut self.draws).push(draw);
    }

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
        self.static_prefix = None;
        self.static_suffix = None;
        for draw in Arc::make_mut(&mut self.draws) {
            match draw {
                Draw::Fill { brush, .. }
                | Draw::FillRect { brush, .. }
                | Draw::Stroke { brush, .. } => shade_draw_brush(brush, factor),
                Draw::StrokeRect(stroke_rect) => shade_draw_brush(&mut stroke_rect.brush, factor),
                Draw::BlurredRect { color, .. } => shade(color, factor),
                Draw::Glyphs(run) => shade(&mut Arc::make_mut(run).color, factor),
                Draw::Backdrop(backdrop) => backdrop.children.shade_paints(factor),
                Draw::Mask(mask) => mask.content.shade_paints(factor),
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

    /// Create an empty scene.
    pub fn new() -> Self {
        Self::default()
    }

    /// Read the operations in painter order.
    pub fn draws(&self) -> &[Draw] {
        &self.draws
    }

    pub(crate) fn spatial_layer(&mut self, layer: SpatialLayer) {
        self.static_suffix = None;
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
            self.static_suffix = None;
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
        self.static_prefix = None;
        self.static_suffix = None;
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
        self.static_suffix = None;
        let Some(transform) = transform else {
            if self.draws.is_empty() {
                self.static_prefix = None;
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
        self.static_suffix = None;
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
        self.static_suffix = None;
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
        self.static_suffix = None;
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
        self.static_suffix = None;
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
        self.static_suffix = None;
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
        self.static_suffix = None;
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
        self.static_suffix = None;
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
        self.static_suffix = None;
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
        self.static_suffix = None;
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

    /// Draw an image brush at its natural pixel dimensions.
    pub fn draw_image(&mut self, image: &ImageBrush, transform: Affine) {
        let rect = Rect::new(0.0, 0.0, f64::from(image.image.width), f64::from(image.image.height));
        self.fill_rect(Fill::NonZero, transform, Brush::Image(image.clone()), None, rect);
    }

    /// Record a symbolic external-texture draw (dynamic by default, never retained).
    pub fn draw_texture(&mut self, id: u64, rect: Rect, opacity: f32, transform: Affine) {
        self.static_suffix = None;
        self.flags = self.flags.union(SceneFlags::HAS_TEXTURE);
        Arc::make_mut(&mut self.draws).push(Draw::Texture {
            id,
            rect,
            opacity,
            transform,
            static_revision: None,
        });
    }

    /// Record a versioned static external-texture draw eligible for retained caching.
    pub fn draw_static_texture(
        &mut self,
        id: u64,
        rect: Rect,
        opacity: f32,
        transform: Affine,
        revision: u64,
    ) {
        self.flags = self.flags.union(SceneFlags::HAS_TEXTURE);
        Arc::make_mut(&mut self.draws).push(Draw::Texture {
            id,
            rect,
            opacity,
            transform,
            static_revision: Some(revision),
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
        self.static_suffix = None;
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
        self.static_suffix = None;
        self.flags = self.flags.union(SceneFlags::HAS_EFFECTS);
        Arc::make_mut(&mut self.draws)
            .push(Draw::Backdrop(Box::new(BackdropDraw { backdrop, children })));
    }

    /// Record a soft-feathered or alpha/luminance matted scope.
    pub fn push_mask(&mut self, mask: MaskDraw) {
        self.static_suffix = None;
        self.flags = self.flags.union(SceneFlags::HAS_EFFECTS);
        Arc::make_mut(&mut self.draws).push(Draw::Mask(Box::new(mask)));
    }

    /// Compute a conservative scene-space bounding rectangle over all draws, or `None` if empty/unbounded.
    pub(crate) fn conservative_bounds(&self) -> Option<Rect> {
        let mut bounds: Option<Rect> = None;
        for draw in self.draws.iter() {
            let extent = match draw {
                Draw::Fill {
                    path, transform, ..
                }
                | Draw::BlurredRect {
                    clip: path,
                    transform,
                    ..
                } => Some(transform.transform_rect_bbox(path.bounding_box())),
                Draw::FillRect {
                    rect, transform, ..
                }
                | Draw::Texture {
                    rect, transform, ..
                } => Some(transform.transform_rect_bbox(*rect)),
                Draw::Stroke {
                    path,
                    style,
                    transform,
                    ..
                } => {
                    let pad = style.width.abs() * style.miter_limit.abs().max(1.5) * 0.5 + 1.0;
                    Some(transform.transform_rect_bbox(path.bounding_box().inflate(pad, pad)))
                },
                Draw::StrokeRect(sr) => {
                    let pad =
                        sr.style.width.abs() * sr.style.miter_limit.abs().max(1.5) * 0.5 + 1.0;
                    Some(sr.transform.transform_rect_bbox(sr.rect.inflate(pad, pad)))
                },
                Draw::Glyphs(run) => glyph_run_bounds(run),
                Draw::Spatial { layer, transform } => {
                    Some(transform.transform_rect_bbox(layer.bounds))
                },
                Draw::Sampled(sampled) => Some(sampled.transform.transform_rect_bbox(sampled.rect)),
                Draw::Filter(filter) => filter
                    .region
                    .map(|r| {
                        Rect::from_origin_size(
                            (f64::from(r.origin[0]), f64::from(r.origin[1])),
                            (f64::from(r.size.width), f64::from(r.size.height)),
                        )
                    })
                    .or_else(|| filter.scene.conservative_bounds()),
                Draw::Mask(mask) => mask.mask.bounds.or_else(|| mask.content.conservative_bounds()),
                Draw::Backdrop(_) => return None,
                Draw::Push { .. } | Draw::Pop => continue,
            };
            let rect = extent?;
            if !rect.is_finite() {
                return None;
            }
            bounds = Some(bounds.map_or(rect, |b| b.union(rect)));
        }
        bounds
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
        self.scene.static_suffix = None;
        let color = self.color.with_alpha(self.color.components[3] * self.alpha);
        Arc::make_mut(&mut self.scene.draws).push(Draw::Glyphs(Arc::new(GlyphRun {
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

fn glyph_run_bounds(run: &GlyphRun) -> Option<Rect> {
    if run.glyphs.is_empty() {
        return None;
    }
    let [x0, y0, x1, y1] = run
        .coords
        .is_empty()
        .then(|| animatix_text::font_ink_extent(run.font.data.data(), run.font.index))
        .flatten()
        .unwrap_or([-0.5, -1.5, 1.5, 0.5]);
    let glyph = run.glyph_transform.unwrap_or(Affine::IDENTITY).transform_rect_bbox(
        Affine::scale(f64::from(run.size)).transform_rect_bbox(Rect::new(x0, y0, x1, y1)),
    );
    let run_box = run
        .glyphs
        .iter()
        .map(|g| glyph + kurbo::Vec2::new(f64::from(g.x), f64::from(g.y)))
        .reduce(|a, b| a.union(b))?;
    Some(run.transform.transform_rect_bbox(run_box))
}

fn shape_to_path(shape: &impl Shape) -> BezPath {
    let mut path = BezPath::new();
    path.extend(shape.path_elements(SHAPE_PATH_TOLERANCE));
    path
}

#[cfg(test)]
mod tests;
