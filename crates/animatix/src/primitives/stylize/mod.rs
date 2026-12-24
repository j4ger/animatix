//! Generalized deterministic vector stylization pipeline (`sketch`, `risograph`,
//! `blueprint`, `ink`, `chalk`).

pub mod brush;
pub mod fill;
pub mod geometry;
pub mod presets;

use kurbo::{Affine, BezPath};
use std::sync::Arc;

use crate::primitives::RenderCommand;
use crate::timeline::VelloPath;

pub use brush::StrokeBrush;
pub use fill::MAX_FILL_ELEMENTS;
pub use geometry::wobble_bezpath;
pub use presets::RenderStylePreset;

use brush::build_brush_stroke_paths;
use fill::{build_dots_fill, build_hachure_fill, build_wash_fills, build_zigzag_fill};
use geometry::{apply_overshoot_to_path, hash_pair, splitmix64};

/// Fill pattern style for stylized vector shapes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FillStyle {
    /// Solid fill (optionally wobbled when roughness > 0).
    #[default]
    Solid,
    /// Parallel diagonal hachure strokes.
    Hachure,
    /// Two-pass perpendicular cross-hatch strokes.
    CrossHatch,
    /// Continuous back-and-forth zigzag marker strokes.
    Zigzag,
    /// Halftone lattice of 4-vertex positive-winding diamonds.
    Dots,
    /// Three translucent slightly-offset watercolor wash layers.
    Wash,
}

impl FillStyle {
    /// Parse a fill style name, defaulting to [`FillStyle::Solid`].
    pub fn from_str_opt(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "hachure" => Self::Hachure,
            "cross_hatch" => Self::CrossHatch,
            "zigzag" => Self::Zigzag,
            "dots" => Self::Dots,
            "wash" => Self::Wash,
            _ => Self::Solid,
        }
    }
}

/// Resolved per-actor vector stylization parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StylizeSpec {
    /// Active high-level render style preset.
    pub preset: RenderStylePreset,
    /// Hand-drawn wobble amplitude (`0.0` disables wobble).
    pub roughness: f64,
    /// Deterministic base seed.
    pub seed: u64,
    /// Multi-pass stroke count (`1..=4`).
    pub passes: u32,
    /// Frame-quantized boiling rate in Hz (`0.0` = static).
    pub boil_fps: f64,
    /// Fill pattern mode.
    pub fill_style: FillStyle,
    /// Stroke brush ribbon mode.
    pub stroke_brush: StrokeBrush,
    /// Straight-segment endpoint overshoot extension in pixels.
    pub stroke_overshoot: f64,
    /// Fill translation offset `(dx, dy)` in pixels (e.g. risograph misregistration).
    pub fill_offset: [f64; 2],
    /// Normalized fill pattern density (`0.2..=3.0`).
    pub fill_density: f64,
    /// Stroke line cap (`0` = butt, `1` = round).
    pub line_cap: u32,
    /// Stroke line join (`0` = miter, `1` = round).
    pub line_join: u32,
    /// Whether overshoot uses crisp deterministic blueprint extension lengths.
    pub blueprint_ticks: bool,
    /// Per-entity boil phase offset in `[0, 1)` applied only when `sketch_seed` is default.
    pub phase_jitter: f64,
}

impl Default for StylizeSpec {
    fn default() -> Self {
        RenderStylePreset::None.default_spec()
    }
}

impl StylizeSpec {
    /// True when any vector stylization pass is active.
    pub fn is_active(&self) -> bool {
        self.preset != RenderStylePreset::None
            || self.roughness > 0.0
            || self.fill_style != FillStyle::Solid
            || self.stroke_brush != StrokeBrush::Uniform
            || self.stroke_overshoot > 0.0
            || self.fill_offset[0].abs() > 1e-4
            || self.fill_offset[1].abs() > 1e-4
    }

    /// Deterministic frame seed, quantized to `boil_fps` buckets when `boil_fps > 0`.
    pub fn frame_seed(&self, time_ms: u64) -> u64 {
        let bucket = if self.boil_fps > 0.0 && self.boil_fps.is_finite() {
            ((time_ms as f64 / 1000.0) * self.boil_fps + self.phase_jitter).floor().max(0.0) as u64
        } else {
            0
        };
        hash_pair(self.seed.wrapping_add(1), bucket)
    }

    /// Non-zero 64-bit cache key covering all stylization fields + current boil bucket.
    /// Returns `0` when inactive.
    pub fn cache_key(&self, time_ms: u64) -> u64 {
        if !self.is_active() {
            return 0;
        }
        let mut h = splitmix64(self.frame_seed(time_ms));
        h = hash_pair(h, self.preset as u64);
        h = hash_pair(h, self.roughness.to_bits());
        h = hash_pair(h, u64::from(self.passes));
        h = hash_pair(h, self.fill_style as u64);
        h = hash_pair(h, self.stroke_brush as u64);
        h = hash_pair(h, self.stroke_overshoot.to_bits());
        h = hash_pair(h, self.fill_offset[0].to_bits());
        h = hash_pair(h, self.fill_offset[1].to_bits());
        h = hash_pair(h, self.fill_density.to_bits());
        h = hash_pair(h, u64::from(self.line_cap) | (u64::from(self.line_join) << 8));
        h = hash_pair(h, u64::from(self.blueprint_ticks));
        // Guarantee non-zero when active so 0 unambiguously means unstylized.
        h | 1
    }
}

/// Transform a single [`VelloPath`] into one or more stylized paths according to [`StylizeSpec`].
pub fn stylize_vello_path(
    vp: &VelloPath,
    spec: StylizeSpec,
    frame_seed: u64,
    path_index: usize,
) -> Vec<VelloPath> {
    if !spec.is_active() {
        return vec![vp.clone()];
    }

    let base_seed = hash_pair(frame_seed, path_index as u64);
    let passes = spec.passes.clamp(1, 4);
    let mut out = Vec::with_capacity((passes as usize) + 3);

    // 1. Fill layer
    if let Some(fill_color) = vp.fill {
        let offset_path: Option<BezPath> = if spec.fill_offset[0].abs() > 1e-4
            || spec.fill_offset[1].abs() > 1e-4
        {
            Some(Affine::translate((spec.fill_offset[0], spec.fill_offset[1])) * vp.path.as_ref())
        } else {
            None
        };
        let fill_src: &BezPath = offset_path.as_ref().unwrap_or(vp.path.as_ref());
        let stroke_w = vp.stroke.map_or(2.0, |(_, w)| (w * 0.65).clamp(1.0, 4.0));

        let fill_bbox = kurbo::Shape::bounding_box(fill_src);
        let effective_fill_style =
            if vp.stroke.is_none() && fill_bbox.width().max(fill_bbox.height()) <= 24.0 {
                FillStyle::Solid
            } else {
                spec.fill_style
            };
        match effective_fill_style {
            FillStyle::Solid => {
                let fill_path = if spec.roughness > 1e-4 {
                    wobble_bezpath(fill_src, spec.roughness * 0.7, hash_pair(base_seed, 101), true)
                } else {
                    fill_src.clone()
                };
                out.push(VelloPath {
                    path: Arc::new(fill_path),
                    fill: Some(fill_color),
                    stroke: None,
                    line_cap: vp.line_cap,
                    line_join: vp.line_join,
                    dash_pattern: None,
                    dash_offset: 0.0,
                    fill_gradient: vp.fill_gradient.clone(),
                    stroke_gradient: None,
                });
            },
            FillStyle::Hachure | FillStyle::CrossHatch => {
                let hachure = build_hachure_fill(
                    fill_src,
                    spec.fill_style == FillStyle::CrossHatch,
                    spec.roughness,
                    spec.fill_density,
                    hash_pair(base_seed, 202),
                );
                if !hachure.elements().is_empty() {
                    let hachure_w = if spec.blueprint_ticks {
                        (stroke_w * 0.65).clamp(0.75, 2.0)
                    } else {
                        stroke_w
                    };
                    out.push(VelloPath {
                        path: Arc::new(hachure),
                        fill: None,
                        stroke: Some((fill_color, hachure_w)),
                        line_cap: spec.line_cap,
                        line_join: spec.line_join,
                        dash_pattern: None,
                        dash_offset: 0.0,
                        fill_gradient: None,
                        stroke_gradient: vp.fill_gradient.clone(),
                    });
                }
            },
            FillStyle::Zigzag => {
                let zigzag = build_zigzag_fill(
                    fill_src,
                    spec.roughness,
                    spec.fill_density,
                    hash_pair(base_seed, 255),
                );
                if !zigzag.elements().is_empty() {
                    out.push(VelloPath {
                        path: Arc::new(zigzag),
                        fill: None,
                        stroke: Some((fill_color, (stroke_w * 1.15).clamp(1.2, 5.0))),
                        line_cap: spec.line_cap,
                        line_join: spec.line_join,
                        dash_pattern: None,
                        dash_offset: 0.0,
                        fill_gradient: None,
                        stroke_gradient: vp.fill_gradient.clone(),
                    });
                }
            },
            FillStyle::Dots => {
                let dots = build_dots_fill(fill_src, spec.fill_density, hash_pair(base_seed, 288));
                if !dots.elements().is_empty() {
                    out.push(VelloPath {
                        path: Arc::new(dots),
                        fill: Some(fill_color),
                        stroke: None,
                        line_cap: vp.line_cap,
                        line_join: vp.line_join,
                        dash_pattern: None,
                        dash_offset: 0.0,
                        fill_gradient: vp.fill_gradient.clone(),
                        stroke_gradient: None,
                    });
                }
            },
            FillStyle::Wash => {
                let wash = build_wash_fills(
                    vp.path.as_ref(),
                    vp,
                    fill_color,
                    spec.roughness,
                    spec.fill_offset,
                    hash_pair(base_seed, 311),
                );
                out.extend(wash);
            },
        }
    }

    // 2. Stroke layer
    if let Some((stroke_color, stroke_width)) = vp.stroke
        && stroke_width > 0.0
    {
        let base_stroke_path = if spec.stroke_overshoot > 1e-4 {
            apply_overshoot_to_path(
                vp.path.as_ref(),
                spec.stroke_overshoot,
                hash_pair(base_seed, 404),
                !spec.blueprint_ticks,
            )
        } else {
            vp.path.as_ref().clone()
        };

        if spec.stroke_brush != StrokeBrush::Uniform {
            let brush_src = if spec.roughness > 1e-4 {
                wobble_bezpath(
                    &base_stroke_path,
                    spec.roughness * 0.75,
                    hash_pair(base_seed, 505),
                    false,
                )
            } else {
                base_stroke_path
            };
            let ribbons = build_brush_stroke_paths(
                &brush_src,
                vp,
                stroke_color,
                stroke_width,
                spec.stroke_brush,
                spec.roughness,
                hash_pair(base_seed, 606),
            );
            out.extend(ribbons);
        } else if spec.roughness > 1e-4 {
            for pass in 0..passes {
                let pass_seed = hash_pair(base_seed, 303_u64.wrapping_add(u64::from(pass)));
                let pass_roughness = spec.roughness * if pass == 0 { 1.0 } else { 1.15 };
                let pass_width = if pass == 0 {
                    stroke_width
                } else {
                    stroke_width * 0.85
                };
                let wobbled = wobble_bezpath(&base_stroke_path, pass_roughness, pass_seed, false);
                out.push(VelloPath {
                    path: Arc::new(wobbled),
                    fill: None,
                    stroke: Some((stroke_color, pass_width)),
                    line_cap: spec.line_cap,
                    line_join: spec.line_join,
                    dash_pattern: vp.dash_pattern.clone(),
                    dash_offset: vp.dash_offset,
                    fill_gradient: None,
                    stroke_gradient: vp.stroke_gradient.clone(),
                });
            }
        } else {
            out.push(VelloPath {
                path: Arc::new(base_stroke_path),
                fill: None,
                stroke: Some((stroke_color, stroke_width)),
                line_cap: spec.line_cap,
                line_join: spec.line_join,
                dash_pattern: vp.dash_pattern.clone(),
                dash_offset: vp.dash_offset,
                fill_gradient: None,
                stroke_gradient: vp.stroke_gradient.clone(),
            });
        }
    }

    out
}

/// Apply [`StylizeSpec`] to all `RenderCommand::Paths` in-place.
pub fn apply_stylize_to_commands(commands: &mut [RenderCommand], spec: StylizeSpec, time_ms: u64) {
    if !spec.is_active() {
        return;
    }
    let frame_seed = spec.frame_seed(time_ms);
    for cmd in commands.iter_mut() {
        if let RenderCommand::Paths { paths } = cmd {
            let mut next = Vec::with_capacity(paths.len() * 3);
            for (idx, vp) in paths.iter().enumerate() {
                next.extend(stylize_vello_path(vp, spec, frame_seed, idx));
            }
            *paths = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Rect, Shape};
    use peniko::Color;

    fn sample_rect_vp() -> VelloPath {
        VelloPath {
            path: Arc::new(Rect::new(-80.0, -50.0, 80.0, 50.0).to_path(0.1)),
            fill: Some(Color::from_rgba8(60, 130, 240, 255)),
            stroke: Some((Color::from_rgba8(20, 30, 50, 255), 3.0)),
            line_cap: 0,
            line_join: 0,
            dash_pattern: None,
            dash_offset: 0.0,
            fill_gradient: None,
            stroke_gradient: None,
        }
    }

    #[test]
    fn wobble_is_deterministic_and_seed_sensitive() {
        let rect = Rect::new(-80.0, -50.0, 80.0, 50.0).to_path(0.1);
        let a = wobble_bezpath(&rect, 1.5, 42, false);
        let b = wobble_bezpath(&rect, 1.5, 42, false);
        let c = wobble_bezpath(&rect, 1.5, 99, false);
        assert_eq!(a.elements(), b.elements());
        assert_ne!(a.elements(), c.elements());
    }

    #[test]
    fn boil_fps_quantizes_frame_seed_and_cache_key() {
        let spec = RenderStylePreset::Chalk.default_spec();
        assert_eq!(spec.boil_fps, 6.0);
        // 6 fps => bucket duration 166.67ms
        assert_eq!(spec.cache_key(0), spec.cache_key(100));
        assert_ne!(spec.cache_key(0), spec.cache_key(200));
        assert_ne!(spec.cache_key(0), 0);
        assert_eq!(StylizeSpec::default().cache_key(0), 0);
    }

    #[test]
    fn all_five_presets_emit_non_empty_bounded_paths() {
        let vp = sample_rect_vp();
        for preset in [
            RenderStylePreset::Sketch,
            RenderStylePreset::Risograph,
            RenderStylePreset::Blueprint,
            RenderStylePreset::Ink,
            RenderStylePreset::Chalk,
        ] {
            let spec = preset.default_spec();
            let out = stylize_vello_path(&vp, spec, spec.frame_seed(0), 0);
            assert!(!out.is_empty(), "preset {preset:?} should emit paths");
            for p in &out {
                assert!(!p.path.elements().is_empty());
            }
        }
    }

    #[test]
    fn dots_and_zigzag_stay_within_fill_element_budget() {
        let huge = Rect::new(-1000.0, -1000.0, 1000.0, 1000.0).to_path(0.1);
        let dots = build_dots_fill(&huge, 3.0, 7);
        let close_count = dots
            .elements()
            .iter()
            .filter(|el| matches!(el, kurbo::PathEl::ClosePath))
            .count();
        assert!(
            close_count > 0 && close_count <= MAX_FILL_ELEMENTS,
            "expected 1..={MAX_FILL_ELEMENTS} dots, got {close_count}"
        );

        let zig = build_zigzag_fill(&huge, 1.0, 3.0, 7);
        assert!(!zig.elements().is_empty());
    }

    #[test]
    fn degenerate_zero_length_segments_do_not_produce_nan() {
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((0.0, 0.0));
        p.quad_to((0.0, 0.0), (0.0, 0.0));
        p.curve_to((0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
        p.line_to((40.0, 0.0));
        let vp = VelloPath {
            path: Arc::new(p),
            fill: None,
            stroke: Some((Color::WHITE, 4.0)),
            ..sample_rect_vp()
        };
        for brush in [
            StrokeBrush::Tapered,
            StrokeBrush::Calligraphy,
            StrokeBrush::Chalk,
        ] {
            let spec = StylizeSpec {
                stroke_brush: brush,
                roughness: 1.0,
                ..StylizeSpec::default()
            };
            let out = stylize_vello_path(&vp, spec, 42, 0);
            assert!(!out.is_empty());
            for item in &out {
                let bbox = item.path.bounding_box();
                assert!(
                    bbox.x0.is_finite()
                        && bbox.y0.is_finite()
                        && bbox.x1.is_finite()
                        && bbox.y1.is_finite()
                );
            }
        }
    }

    #[test]
    fn dots_fill_vertices_stay_inside_polygon_bounds() {
        let mut rect = BezPath::new();
        rect.move_to((0.0, 0.0));
        rect.line_to((120.0, 0.0));
        rect.line_to((120.0, 80.0));
        rect.line_to((0.0, 80.0));
        rect.close_path();
        let dots = fill::build_dots_fill(&rect, 1.5, 23);
        let bbox = dots.bounding_box();
        assert!(!dots.elements().is_empty(), "expected non-empty dot fill");
        assert!(
            bbox.x0 >= -1e-6
                && bbox.y0 >= -1e-6
                && bbox.x1 <= 120.0 + 1e-6
                && bbox.y1 <= 80.0 + 1e-6,
            "dot fill vertices bled outside rect bounds: {bbox:?}"
        );
    }
}
