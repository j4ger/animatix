//! Conservative static-frame deduplication for offscreen export.
//!
//! Computes a deterministic 64-bit FNV-1a [`FrameFingerprint`] over
//! [`CanvasMapping`] and every [`Draw`] in an evaluated [`Scene`], requiring
//! both fingerprint equality and exact structural equality (`mapping == last.mapping
//! && *scene == last.scene`) before short-circuiting a hold frame.

use std::collections::VecDeque;

use animatix::scene::{
    BackdropDraw, CompositePlacement, Draw, DrawBrush, FaceArtwork, FilterDraw, GlyphRun,
    SampledDraw, Scene, SpatialLayer, SpatialMaterial, SpatialPatch, SpatialShape, SpatialTexture,
    SpatialTextureFilter, StrokeStyle,
};
use animatix::timeline::SceneDimensions;
use animatix::timeline::effects::{EffectChain, EffectParamValue, EffectRegion, PendingBackdrop};
use kurbo::{Affine, BezPath, Cap, Join, PathEl, Rect};
use peniko::{BlendMode, Brush, Color, Extend, Fill, FontData, Gradient, GradientKind, ImageBrush};

use super::RenderedFrame;
use super::canvas::CanvasMapping;

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Maximum completed `(render_id, RenderedFrame)` pairs retained for resolving
/// pipelined [`PendingFrameKind::Reused`] handles.
const MAX_COMPLETED_ENTRIES: usize = 8;

/// Deterministic 64-bit FNV-1a fingerprint of a frame's mapping and scene draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FrameFingerprint(pub(crate) u64);

impl FrameFingerprint {
    /// Compute a fingerprint for `(mapping, scene)`.
    ///
    /// Returns `None` if the frame is conservatively ineligible for static
    /// deduplication (any `NaN` float or any dynamic `Draw::Texture` with
    /// `static_revision: None`, including nested scopes).
    #[cfg(test)]
    pub(crate) fn compute(mapping: CanvasMapping, scene: &Scene) -> Option<Self> {
        Self::compute_with_transparency(mapping, scene, false)
    }

    /// Compute a fingerprint for `(mapping, scene, transparent)`.
    pub(crate) fn compute_with_transparency(
        mapping: CanvasMapping,
        scene: &Scene,
        transparent: bool,
    ) -> Option<Self> {
        let mut hasher = FnvHasher::new();
        hasher.write_u8(u8::from(transparent));
        hasher.write_mapping(mapping);
        hasher.write_scene(scene);
        hasher.finish()
    }

    #[cfg(test)]
    pub(crate) fn compute_for_draw(mapping: CanvasMapping, draw: &Draw) -> Option<Self> {
        let mut hasher = FnvHasher::new();
        hasher.write_mapping(mapping);
        hasher.write_usize(1);
        hasher.write_draw(draw);
        hasher.finish()
    }
}

/// Outcome of checking whether a frame can reuse the immediately preceding
/// submitted frame.
pub(super) enum DedupDecision {
    /// Deduplication is disabled or the frame is conservatively ineligible.
    Ineligible,
    /// Exact match with an already-submitted (or completed) frame.
    Hit { render_id: u64 },
    /// Eligible frame that differs from `last_submitted`; render on GPU under `render_id`.
    Miss {
        render_id: u64,
        fingerprint: FrameFingerprint,
    },
}

impl DedupDecision {
    pub(super) fn hit_render_id(&self) -> Option<u64> {
        match self {
            Self::Hit { render_id } => Some(*render_id),
            Self::Ineligible | Self::Miss { .. } => None,
        }
    }

    pub(super) fn pending_render_id(&self) -> Option<u64> {
        match self {
            Self::Miss { render_id, .. } => Some(*render_id),
            Self::Ineligible | Self::Hit { .. } => None,
        }
    }
}

struct SubmittedFrameRecord {
    render_id: u64,
    fingerprint: FrameFingerprint,
    mapping: CanvasMapping,
    transparent: bool,
    scene: Scene,
}

/// Pipelining-aware static-frame deduplication state owned by [`OffscreenRenderer`].
pub(super) struct FrameDedupCache {
    enabled: bool,
    next_render_id: u64,
    last_submitted: Option<SubmittedFrameRecord>,
    completed: VecDeque<(u64, RenderedFrame)>,
    hits: u64,
}

impl FrameDedupCache {
    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            next_render_id: 1,
            last_submitted: None,
            completed: VecDeque::with_capacity(MAX_COMPLETED_ENTRIES),
            hits: 0,
        }
    }

    pub(super) fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub(super) fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.last_submitted = None;
        }
    }

    pub(super) fn hits(&self) -> u64 {
        self.hits
    }

    /// Conservatively prevent the next frame from deduplicating against prior
    /// state (used by transitions, raw readbacks, dry runs, and error paths).
    pub(super) fn mark_ineligible(&mut self) {
        self.last_submitted = None;
    }

    /// Clear both `last_submitted` and completed frame caches (used after
    /// pipeline rollback / retry resets).
    pub(super) fn reset(&mut self) {
        self.last_submitted = None;
        self.completed.clear();
    }

    /// Check whether `(mapping, scene, transparent)` matches the last submitted frame.
    pub(super) fn check(
        &mut self,
        mapping: CanvasMapping,
        scene: &Scene,
        transparent: bool,
    ) -> DedupDecision {
        if !self.enabled {
            return DedupDecision::Ineligible;
        }
        let Some(fingerprint) =
            FrameFingerprint::compute_with_transparency(mapping, scene, transparent)
        else {
            return DedupDecision::Ineligible;
        };

        if let Some(last) = &self.last_submitted
            && last.fingerprint == fingerprint
            && last.transparent == transparent
            && mapping == last.mapping
            && *scene == last.scene
        {
            self.hits = self.hits.saturating_add(1);
            return DedupDecision::Hit {
                render_id: last.render_id,
            };
        }

        let render_id = self.next_render_id;
        self.next_render_id = self.next_render_id.wrapping_add(1).max(1);
        DedupDecision::Miss {
            render_id,
            fingerprint,
        }
    }

    /// Record a successfully submitted GPU frame as the new deduplication base.
    pub(super) fn commit_submitted(
        &mut self,
        decision: DedupDecision,
        mapping: CanvasMapping,
        scene: &Scene,
        transparent: bool,
    ) {
        match decision {
            DedupDecision::Miss {
                render_id,
                fingerprint,
            } => {
                self.last_submitted = Some(SubmittedFrameRecord {
                    render_id,
                    fingerprint,
                    mapping,
                    transparent,
                    scene: scene.clone(),
                });
            },
            DedupDecision::Ineligible => {
                self.last_submitted = None;
            },
            DedupDecision::Hit { .. } => {},
        }
    }

    /// Cache the completed pixels for `render_id` so subsequent pipelined reuse
    /// handles resolve via `Arc::clone` in `wait_frame`.
    pub(super) fn record_completed(&mut self, render_id: u64, frame: RenderedFrame) {
        if let Some(existing) = self.completed.iter_mut().find(|(id, _)| *id == render_id) {
            existing.1 = frame;
            return;
        }
        if self.completed.len() >= MAX_COMPLETED_ENTRIES {
            self.completed.pop_front();
        }
        self.completed.push_back((render_id, frame));
    }

    /// Resolve a cached [`RenderedFrame`] by `render_id` via `Arc::clone`.
    pub(super) fn get_completed(&self, render_id: u64) -> Option<RenderedFrame> {
        self.completed
            .iter()
            .rev()
            .find(|(id, _)| *id == render_id)
            .map(|(_, frame)| frame.clone())
    }
}

// ── Deterministic 64-bit FNV-1a hasher ──────────────────────────────────────

struct FnvHasher {
    state: u64,
    eligible: bool,
}

impl FnvHasher {
    fn new() -> Self {
        Self {
            state: FNV_OFFSET_BASIS,
            eligible: true,
        }
    }

    fn finish(self) -> Option<FrameFingerprint> {
        self.eligible.then_some(FrameFingerprint(self.state))
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        if !self.eligible {
            return;
        }
        for &byte in bytes {
            self.state ^= u64::from(byte);
            self.state = self.state.wrapping_mul(FNV_PRIME);
        }
    }

    #[inline]
    fn write_u8(&mut self, v: u8) {
        self.write_bytes(&[v]);
    }

    #[inline]
    fn write_bool(&mut self, v: bool) {
        self.write_u8(u8::from(v));
    }

    #[inline]
    fn write_i16(&mut self, v: i16) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline]
    fn write_u32(&mut self, v: u32) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline]
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }

    #[inline]
    fn write_f32(&mut self, v: f32) {
        if v.is_nan() {
            self.eligible = false;
            return;
        }
        let canonical = if v == 0.0 { 0.0 } else { v };
        self.write_bytes(&canonical.to_bits().to_le_bytes());
    }

    #[inline]
    fn write_f64(&mut self, v: f64) {
        if v.is_nan() {
            self.eligible = false;
            return;
        }
        let canonical = if v == 0.0 { 0.0 } else { v };
        self.write_bytes(&canonical.to_bits().to_le_bytes());
    }

    fn write_dims(&mut self, dims: SceneDimensions) {
        self.write_u32(dims.width);
        self.write_u32(dims.height);
    }

    fn write_mapping(&mut self, mapping: CanvasMapping) {
        self.write_dims(mapping.logical);
        self.write_dims(mapping.output);
        self.write_dims(mapping.raster);
        self.write_affine(mapping.transform);
    }

    fn write_affine(&mut self, affine: Affine) {
        for c in affine.as_coeffs() {
            self.write_f64(c);
        }
    }

    fn write_rect(&mut self, rect: Rect) {
        self.write_f64(rect.x0);
        self.write_f64(rect.y0);
        self.write_f64(rect.x1);
        self.write_f64(rect.y1);
    }

    fn write_color(&mut self, color: Color) {
        for c in color.components {
            self.write_f32(c);
        }
    }

    fn write_fill(&mut self, fill: Fill) {
        self.write_u8(match fill {
            Fill::NonZero => 0,
            Fill::EvenOdd => 1,
        });
    }

    fn write_extend(&mut self, extend: Extend) {
        self.write_u8(match extend {
            Extend::Pad => 0,
            Extend::Repeat => 1,
            Extend::Reflect => 2,
        });
    }

    fn write_blend(&mut self, blend: BlendMode) {
        self.write_u8(blend.mix as u8);
        self.write_u8(blend.compose as u8);
    }

    fn write_path(&mut self, path: &BezPath) {
        let elements = path.elements();
        self.write_usize(elements.len());
        for &el in elements {
            match el {
                PathEl::MoveTo(p) => {
                    self.write_u8(0);
                    self.write_f64(p.x);
                    self.write_f64(p.y);
                },
                PathEl::LineTo(p) => {
                    self.write_u8(1);
                    self.write_f64(p.x);
                    self.write_f64(p.y);
                },
                PathEl::QuadTo(p1, p2) => {
                    self.write_u8(2);
                    self.write_f64(p1.x);
                    self.write_f64(p1.y);
                    self.write_f64(p2.x);
                    self.write_f64(p2.y);
                },
                PathEl::CurveTo(p1, p2, p3) => {
                    self.write_u8(3);
                    self.write_f64(p1.x);
                    self.write_f64(p1.y);
                    self.write_f64(p2.x);
                    self.write_f64(p2.y);
                    self.write_f64(p3.x);
                    self.write_f64(p3.y);
                },
                PathEl::ClosePath => {
                    self.write_u8(4);
                },
            }
        }
    }

    fn write_stroke_style(&mut self, style: &StrokeStyle) {
        self.write_f64(style.width);
        self.write_f64(style.miter_limit);
        self.write_u8(match style.join {
            Join::Bevel => 0,
            Join::Miter => 1,
            Join::Round => 2,
        });
        let cap_tag = |cap: Cap| match cap {
            Cap::Butt => 0,
            Cap::Square => 1,
            Cap::Round => 2,
        };
        self.write_u8(cap_tag(style.start_cap));
        self.write_u8(cap_tag(style.end_cap));
        match &style.dash {
            None => self.write_u8(0),
            Some(dash) => {
                self.write_u8(1);
                self.write_f64(dash.offset);
                self.write_usize(dash.pattern.len());
                for &v in &dash.pattern {
                    self.write_f64(v);
                }
            },
        }
    }

    fn write_draw_brush(&mut self, brush: &DrawBrush) {
        match brush {
            DrawBrush::Solid(color) => {
                self.write_u8(0);
                self.write_color(*color);
            },
            DrawBrush::Complex(inner) => {
                self.write_u8(1);
                self.write_brush(inner);
            },
        }
    }

    fn write_brush(&mut self, brush: &Brush) {
        match brush {
            Brush::Solid(color) => {
                self.write_u8(0);
                self.write_color(*color);
            },
            Brush::Gradient(gradient) => {
                self.write_u8(1);
                self.write_gradient(gradient);
            },
            Brush::Image(image) => {
                self.write_u8(2);
                self.write_image_brush(image);
            },
        }
    }

    fn write_gradient(&mut self, gradient: &Gradient) {
        match &gradient.kind {
            GradientKind::Linear(lin) => {
                self.write_u8(0);
                self.write_f64(lin.start.x);
                self.write_f64(lin.start.y);
                self.write_f64(lin.end.x);
                self.write_f64(lin.end.y);
            },
            GradientKind::Radial(rad) => {
                self.write_u8(1);
                self.write_f64(rad.start_center.x);
                self.write_f64(rad.start_center.y);
                self.write_f32(rad.start_radius);
                self.write_f64(rad.end_center.x);
                self.write_f64(rad.end_center.y);
                self.write_f32(rad.end_radius);
            },
            GradientKind::Sweep(sweep) => {
                self.write_u8(2);
                self.write_f64(sweep.center.x);
                self.write_f64(sweep.center.y);
                self.write_f32(sweep.start_angle);
                self.write_f32(sweep.end_angle);
            },
        }
        self.write_extend(gradient.extend);
        self.write_u8(gradient.interpolation_cs as u8);
        self.write_u8(gradient.hue_direction as u8);
        self.write_usize(gradient.stops.len());
        for stop in gradient.stops.iter() {
            self.write_f32(stop.offset);
            for c in stop.color.components {
                self.write_f32(c);
            }
            self.write_u8(stop.color.cs as u8);
        }
    }

    fn write_image_data(&mut self, image: &peniko::ImageData) {
        self.write_u64(image.data.id());
        self.write_usize(image.data.data().len());
        self.write_u8(image.format as u8);
        self.write_u8(image.alpha_type as u8);
        self.write_u32(image.width);
        self.write_u32(image.height);
    }

    fn write_image_brush(&mut self, brush: &ImageBrush) {
        self.write_image_data(&brush.image);
        self.write_extend(brush.sampler.x_extend);
        self.write_extend(brush.sampler.y_extend);
        self.write_u8(brush.sampler.quality as u8);
        self.write_f32(brush.sampler.alpha);
    }

    fn write_font_data(&mut self, font: &FontData) {
        self.write_u64(font.data.id());
        self.write_u32(font.index);
    }

    fn write_glyph_run(&mut self, run: &GlyphRun) {
        self.write_font_data(&run.font);
        self.write_f32(run.size);
        self.write_affine(run.transform);
        match run.glyph_transform {
            None => self.write_u8(0),
            Some(tr) => {
                self.write_u8(1);
                self.write_affine(tr);
            },
        }
        self.write_usize(run.coords.len());
        for &coord in &run.coords {
            self.write_i16(coord);
        }
        self.write_usize(run.glyphs.len());
        for glyph in &run.glyphs {
            self.write_u32(glyph.id);
            self.write_f32(glyph.x);
            self.write_f32(glyph.y);
        }
        self.write_bool(run.hint);
        self.write_color(run.color);
    }

    fn write_effect_region(&mut self, region: EffectRegion) {
        self.write_f32(region.origin[0]);
        self.write_f32(region.origin[1]);
        self.write_dims(region.size);
    }

    fn write_effect_chain(&mut self, chain: &EffectChain) {
        if let Some(frame) = chain.time_frame() {
            if !chain.time_ms.is_finite() {
                self.eligible = false;
                return;
            }
            self.write_u8(1);
            self.write_u32(frame);
        } else {
            self.write_u8(0);
        }
        self.write_usize(chain.instances.len());
        for instance in &chain.instances {
            let name = instance.id.as_str().as_bytes();
            self.write_usize(name.len());
            self.write_bytes(name);
            self.write_bool(instance.enabled);
            self.write_usize(instance.params.values.len());
            for value in &instance.params.values {
                match *value {
                    EffectParamValue::F32(v) => {
                        self.write_u8(0);
                        self.write_f32(v);
                    },
                    EffectParamValue::U32(v) => {
                        self.write_u8(1);
                        self.write_u32(v);
                    },
                    EffectParamValue::Vec2([x, y]) => {
                        self.write_u8(2);
                        self.write_f32(x);
                        self.write_f32(y);
                    },
                    EffectParamValue::Vec4(v) => {
                        self.write_u8(3);
                        for c in v {
                            self.write_f32(c);
                        }
                    },
                    EffectParamValue::Bool(b) => {
                        self.write_u8(4);
                        self.write_bool(b);
                    },
                }
            }
        }
        self.write_usize(chain.point_centers.len());
        for &(stage, param, sample) in &chain.point_centers {
            self.write_usize(stage);
            self.write_usize(param);
            // Probe `texture_uv` at three independent affine/size points so
            // `uv`, `position`, and `weight` all enter the fingerprint.
            for uv in [
                sample.texture_uv(Affine::IDENTITY, [1, 1]),
                sample.texture_uv(Affine::translate((1.0, 1.0)), [1, 1]),
                sample.texture_uv(Affine::IDENTITY, [2, 2]),
            ] {
                self.write_f32(uv[0]);
                self.write_f32(uv[1]);
            }
        }
    }

    fn write_spatial_material(&mut self, material: SpatialMaterial) {
        self.write_f32(material.metallic);
        self.write_f32(material.roughness);
        self.write_f32(material.rim);
        self.write_f32(material.emissive);
        self.write_u8(material.pattern as u8);
        self.write_f32(material.pattern_phase);
        for c in material.section_cap_color {
            self.write_f32(c);
        }
        self.write_u8(u8::from(material.section_hatch));
    }

    fn write_spatial_texture(&mut self, texture: &SpatialTexture) {
        self.write_image_data(&texture.image);
        self.write_extend(texture.wrap[0]);
        self.write_extend(texture.wrap[1]);
        for filter in texture.filter {
            self.write_u8(match filter {
                SpatialTextureFilter::Nearest => 0,
                SpatialTextureFilter::Linear => 1,
            });
        }
    }

    fn write_face_artwork(&mut self, artwork: &FaceArtwork) {
        self.write_rect(artwork.bounds);
        self.write_u32(artwork.size[0]);
        self.write_u32(artwork.size[1]);
        self.write_scene(&artwork.scene);
    }

    fn write_spatial_shape(&mut self, shape: &SpatialShape) {
        match shape {
            SpatialShape::Face => self.write_u8(0),
            SpatialShape::Sphere {
                canvas_rect,
                canvas_to_camera,
                q_rows,
                radius,
                light,
                material,
                world_center,
                camera_center,
                camera_right,
                camera_down,
                camera_eye,
            } => {
                self.write_u8(1);
                self.write_rect(*canvas_rect);
                self.write_affine(*canvas_to_camera);
                for row in q_rows {
                    for v in row {
                        self.write_f64(*v);
                    }
                }
                self.write_f32(*radius);
                match light {
                    None => self.write_u8(0),
                    Some(l) => {
                        self.write_u8(1);
                        for v in l {
                            self.write_f32(*v);
                        }
                    },
                }
                self.write_spatial_material(*material);
                for v in world_center {
                    self.write_f64(*v);
                }
                for v in camera_center {
                    self.write_f64(*v);
                }
                for v in camera_right {
                    self.write_f32(*v);
                }
                for v in camera_down {
                    self.write_f32(*v);
                }
                for v in camera_eye {
                    self.write_f32(*v);
                }
            },
            SpatialShape::Cylinder {
                canvas_rect,
                canvas_to_camera,
                q_rows,
                radius,
                half_height,
                light,
                material,
                world_center,
                pose_axes,
                camera_in_local,
            } => {
                self.write_u8(6);
                self.write_rect(*canvas_rect);
                self.write_affine(*canvas_to_camera);
                for row in q_rows {
                    for v in row {
                        self.write_f64(*v);
                    }
                }
                self.write_f32(*radius);
                self.write_f32(*half_height);
                match light {
                    None => self.write_u8(0),
                    Some(l) => {
                        self.write_u8(1);
                        for v in l {
                            self.write_f32(*v);
                        }
                    },
                }
                self.write_spatial_material(*material);
                for v in world_center {
                    self.write_f64(*v);
                }
                for axis in pose_axes {
                    for v in axis {
                        self.write_f64(*v);
                    }
                }
                for row in camera_in_local {
                    for v in row {
                        self.write_f64(*v);
                    }
                }
            },
            SpatialShape::Stroke { span } => {
                self.write_u8(2);
                self.write_f32(*span);
            },
            SpatialShape::HiddenStroke {
                span,
                dash_on,
                dash_period,
                phase,
            } => {
                self.write_u8(3);
                self.write_f32(*span);
                self.write_f32(*dash_on);
                self.write_f32(*dash_period);
                self.write_f32(*phase);
            },
            SpatialShape::Plane {
                include_equal,
                uv_map,
            } => {
                self.write_u8(4);
                self.write_bool(*include_equal);
                match uv_map {
                    None => self.write_u8(0),
                    Some(uv) => {
                        self.write_u8(1);
                        for v in uv {
                            self.write_f32(*v);
                        }
                    },
                }
            },
            SpatialShape::Mesh {
                rows,
                world_rows,
                light,
                view_dir,
                material,
                texture,
                wireframe,
                data,
            } => {
                self.write_u8(5);
                for row in rows {
                    for v in row {
                        self.write_f64(*v);
                    }
                }
                for row in world_rows {
                    for v in row {
                        self.write_f64(*v);
                    }
                }
                match light {
                    None => self.write_u8(0),
                    Some(l) => {
                        self.write_u8(1);
                        for v in l {
                            self.write_f32(*v);
                        }
                    },
                }
                for v in view_dir {
                    self.write_f32(*v);
                }
                self.write_spatial_material(*material);
                match texture {
                    None => self.write_u8(0),
                    Some(tex) => {
                        self.write_u8(1);
                        self.write_spatial_texture(tex);
                    },
                }
                match wireframe {
                    None => self.write_u8(0),
                    Some(wf) => {
                        self.write_u8(1);
                        for v in wf.color {
                            self.write_f32(v);
                        }
                        self.write_f32(wf.width_px);
                        self.write_f32(wf.cells);
                    },
                }
                for bound in data.bounds {
                    for v in bound {
                        self.write_f64(v);
                    }
                }
                for v in data.buffer_origin {
                    self.write_f64(v);
                }
                self.write_usize(data.vertices.len());
                self.write_usize(data.triangles.len());
                self.write_bool(data.two_sided);
                self.write_bool(data.uv.is_some());
                self.write_bool(data.normals.is_some());
            },
        }
    }

    fn write_spatial_patch(&mut self, patch: &SpatialPatch) {
        for corner in patch.corners {
            for v in corner {
                self.write_f64(v);
            }
        }
        for c in patch.color {
            self.write_f32(c);
        }
        self.write_spatial_shape(&patch.shape);
        self.write_usize(patch.section_planes.len());
        for plane in &patch.section_planes {
            for v in plane {
                self.write_f64(*v);
            }
        }
        for pos in patch.clip_positions {
            for v in pos {
                self.write_f64(v);
            }
        }
        match &patch.artwork {
            None => self.write_u8(0),
            Some(artwork) => {
                self.write_u8(1);
                self.write_face_artwork(artwork);
            },
        }
        match patch.translucent {
            None => self.write_u8(0),
            Some(flag) => {
                self.write_u8(1);
                self.write_bool(flag);
            },
        }
        match patch.face_shadow {
            None => self.write_u8(0),
            Some(fs) => {
                self.write_u8(1);
                for corner in fs.world_corners {
                    for v in corner {
                        self.write_f64(v);
                    }
                }
                for v in fs.world_normal {
                    self.write_f32(v);
                }
                match fs.shadow_rgb {
                    None => self.write_u8(0),
                    Some(rgb) => {
                        self.write_u8(1);
                        for v in rgb {
                            self.write_f32(v);
                        }
                    },
                }
            },
        }
    }

    fn write_spatial_layer(&mut self, layer: &SpatialLayer) {
        self.write_rect(layer.bounds);
        self.write_u32(layer.size[0]);
        self.write_u32(layer.size[1]);
        self.write_f64(layer.quality);
        self.write_f64(layer.inverse_distance);
        match layer.shadows {
            None => self.write_u8(0),
            Some(cfg) => {
                self.write_u8(1);
                for v in cfg.light_dir {
                    self.write_f32(v);
                }
                self.write_f32(cfg.bias);
            },
        }
        self.write_u8(layer.lighting as u8);
        for light in &layer.point_lights {
            for v in light.position {
                self.write_f32(v);
            }
            self.write_f32(light.radius);
            for v in light.color {
                self.write_f32(v);
            }
            self.write_f32(light.intensity);
            for v in light.direction {
                self.write_f32(v);
            }
            self.write_f32(light.cos_outer);
            self.write_f32(light.cos_inner);
        }
        for v in layer.fog.color {
            self.write_f32(v);
        }
        self.write_f32(layer.fog.density);
        self.write_f32(layer.fog.near);
        self.write_f32(layer.fog.far);
        self.write_f32(layer.dof.blur);
        self.write_f32(layer.dof.focus);
        self.write_f32(layer.dof.range);
        self.write_usize(layer.patches.len());
        for patch in &layer.patches {
            self.write_spatial_patch(patch);
            if !self.eligible {
                return;
            }
        }
    }

    fn write_sampled(&mut self, sampled: &SampledDraw) {
        self.write_rect(sampled.rect);
        self.write_u32(sampled.extent[0]);
        self.write_u32(sampled.extent[1]);
        self.write_affine(sampled.transform);
        self.write_scene(&sampled.scene);
        match &sampled.alternative {
            None => self.write_u8(0),
            Some((alt, weight)) => {
                self.write_u8(1);
                self.write_f32(*weight);
                self.write_scene(alt);
            },
        }
    }

    fn write_filter(&mut self, filter: &FilterDraw) {
        match filter.region {
            None => self.write_u8(0),
            Some(region) => {
                self.write_u8(1);
                self.write_effect_region(region);
            },
        }
        self.write_effect_chain(&filter.chain);
        self.write_f32(filter.opacity);
        self.write_u8(match filter.placement {
            CompositePlacement::Inline => 0,
            CompositePlacement::AfterScene => 1,
        });
        self.write_scene(&filter.scene);
    }

    fn write_backdrop(&mut self, backdrop: &BackdropDraw) {
        let PendingBackdrop {
            region,
            clip,
            chain,
            corner_radius,
            alpha,
        } = &backdrop.backdrop;
        self.write_effect_region(*region);
        self.write_effect_region(*clip);
        self.write_effect_chain(chain);
        self.write_f32(*corner_radius);
        self.write_f32(*alpha);
        self.write_scene(&backdrop.children);
    }

    fn write_optional_affine(&mut self, affine: Option<&Affine>) {
        match affine {
            None => self.write_u8(0),
            Some(tr) => {
                self.write_u8(1);
                self.write_affine(*tr);
            },
        }
    }

    fn write_scene(&mut self, scene: &Scene) {
        let draws = scene.draws();
        self.write_usize(draws.len());
        for draw in draws {
            self.write_draw(draw);
            if !self.eligible {
                return;
            }
        }
    }

    fn write_draw(&mut self, draw: &Draw) {
        match draw {
            Draw::Fill {
                path,
                rule,
                transform,
                brush,
                brush_transform,
            } => {
                self.write_u8(0);
                self.write_path(path);
                self.write_fill(*rule);
                self.write_affine(*transform);
                self.write_draw_brush(brush);
                self.write_optional_affine(brush_transform.as_deref());
            },
            Draw::FillRect {
                rect,
                rule,
                transform,
                brush,
                brush_transform,
            } => {
                self.write_u8(1);
                self.write_rect(*rect);
                self.write_fill(*rule);
                self.write_affine(*transform);
                self.write_draw_brush(brush);
                self.write_optional_affine(brush_transform.as_deref());
            },
            Draw::Stroke {
                path,
                style,
                transform,
                brush,
                brush_transform,
            } => {
                self.write_u8(2);
                self.write_path(path);
                self.write_stroke_style(style);
                self.write_affine(*transform);
                self.write_draw_brush(brush);
                self.write_optional_affine(brush_transform.as_deref());
            },
            Draw::StrokeRect(sr) => {
                self.write_u8(3);
                self.write_rect(sr.rect);
                self.write_stroke_style(&sr.style);
                self.write_affine(sr.transform);
                self.write_draw_brush(&sr.brush);
                self.write_optional_affine(sr.brush_transform.as_deref());
            },
            Draw::Push {
                clip,
                fill,
                transform,
                blend,
                alpha,
            } => {
                self.write_u8(4);
                self.write_path(clip);
                self.write_fill(*fill);
                self.write_affine(*transform);
                match blend {
                    None => self.write_u8(0),
                    Some(b) => {
                        self.write_u8(1);
                        self.write_blend(*b);
                    },
                }
                self.write_f32(*alpha);
            },
            Draw::Pop => {
                self.write_u8(5);
            },
            Draw::BlurredRect {
                clip,
                transform,
                rect,
                color,
                corner,
                std_dev,
            } => {
                self.write_u8(6);
                self.write_path(clip);
                self.write_affine(*transform);
                self.write_rect(*rect);
                self.write_color(*color);
                self.write_f32(*corner);
                self.write_f32(*std_dev);
            },
            Draw::Glyphs(run) => {
                self.write_u8(7);
                self.write_glyph_run(run);
            },
            Draw::Spatial { layer, transform } => {
                self.write_u8(8);
                self.write_affine(*transform);
                self.write_spatial_layer(layer);
            },
            Draw::Sampled(sampled) => {
                self.write_u8(9);
                self.write_sampled(sampled);
            },
            Draw::Texture {
                id,
                rect,
                opacity,
                transform,
                static_revision,
            } => {
                let Some(revision) = static_revision else {
                    self.eligible = false;
                    return;
                };
                self.write_u8(10);
                self.write_u64(*id);
                self.write_u64(*revision);
                self.write_rect(*rect);
                self.write_f32(*opacity);
                self.write_affine(*transform);
            },
            Draw::Filter(filter) => {
                self.write_u8(11);
                self.write_filter(filter);
            },
            Draw::Backdrop(backdrop) => {
                self.write_u8(12);
                self.write_backdrop(backdrop);
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_cache_distinguishes_opaque_and_transparent_frames() {
        let dims = SceneDimensions {
            width: 320,
            height: 240,
        };
        let mapping = CanvasMapping::new(dims, dims);
        let scene = Scene::default();

        let fp_opaque =
            FrameFingerprint::compute_with_transparency(mapping, &scene, false).expect("fp opaque");
        let fp_transparent =
            FrameFingerprint::compute_with_transparency(mapping, &scene, true).expect("fp trans");
        assert_ne!(fp_opaque, fp_transparent);

        let mut cache = FrameDedupCache::new(true);
        let d0 = cache.check(mapping, &scene, false);
        let id0 = d0.pending_render_id().expect("first opaque frame misses");
        cache.commit_submitted(d0, mapping, &scene, false);

        let d1 = cache.check(mapping, &scene, false);
        assert_eq!(d1.hit_render_id(), Some(id0));

        let d2 = cache.check(mapping, &scene, true);
        assert!(
            d2.pending_render_id().is_some(),
            "toggling transparent=true must miss dedup cache"
        );
    }
}
