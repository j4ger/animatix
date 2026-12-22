//! Deterministic hand-drawn ("sketch") path filter and hachure fill generator.
//!
//! Pure CPU geometry transform over [`VelloPath`] using fixed-width `u64`
//! SplitMix64 hashing so native and WASM builds render bit-identical frames.

use crate::primitives::commands::RenderCommand;
use crate::renderer::types::VelloPath;
use kurbo::{BezPath, PathEl, Point, Shape, Vec2};
use std::sync::Arc;

/// Fill rendering style for vector shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillStyle {
    /// Standard solid or gradient fill.
    #[default]
    Solid,
    /// Single-direction diagonal hatch lines clipped to the shape interior.
    Hachure,
    /// Two crossed sets of diagonal hatch lines clipped to the shape interior.
    CrossHatch,
}

impl FillStyle {
    /// Parse a canonical `fill_style` enum string.
    pub fn from_str_opt(s: &str) -> Self {
        match s {
            "hachure" => Self::Hachure,
            "cross_hatch" => Self::CrossHatch,
            _ => Self::Solid,
        }
    }
}

/// Sampled hand-drawn style parameters for a single actor at a single frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SketchStyle {
    /// Wobble amplitude (0.0 disables wobble; typical range 0.5–3.0).
    pub roughness: f64,
    /// Deterministic base seed.
    pub seed: u64,
    /// Number of hand-drawn stroke passes (clamped to `1..=4`).
    pub passes: u32,
    /// Frame-rate quantization for "line boil" animation (`0.0` = static).
    pub boil_fps: f64,
    /// Fill rendering mode.
    pub fill_style: FillStyle,
}

impl SketchStyle {
    /// Returns `true` when any sketch perturbation or hatch fill is active.
    #[inline]
    pub fn is_active(&self) -> bool {
        self.roughness > 0.0 || self.fill_style != FillStyle::Solid
    }

    /// Compute the deterministic per-frame seed, quantizing `time_ms` by `boil_fps`.
    #[inline]
    pub fn frame_seed(&self, time_ms: u64) -> u64 {
        let base = splitmix64(self.seed.wrapping_add(0x243F_6A88_85A3_08D3));
        if self.boil_fps > 0.0 && self.boil_fps.is_finite() {
            let bucket = ((time_ms as f64) * self.boil_fps / 1000.0).floor().max(0.0) as u64;
            splitmix64(base ^ bucket.wrapping_mul(0x517C_C1B7_2722_0A95))
        } else {
            base
        }
    }
}

/// SplitMix64 mixer — identical across all platforms and architectures.
#[inline]
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Deterministic pseudo-random float in `[-1.0, 1.0)`.
#[inline]
fn hash_signed(seed: u64, index: u64) -> f64 {
    let h = splitmix64(seed ^ splitmix64(index));
    let unit = ((h >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
    unit * 2.0 - 1.0
}

#[inline]
fn jitter_point(p: Point, max_offset: f64, seed: u64, idx: &mut u64) -> Point {
    let dx = hash_signed(seed, *idx) * max_offset;
    *idx = idx.wrapping_add(1);
    let dy = hash_signed(seed, *idx) * max_offset;
    *idx = idx.wrapping_add(1);
    Point::new(p.x + dx, p.y + dy)
}

/// Append a hand-drawn wavy cubic Bezier chain from `p0` to `p1`.
fn push_sketch_segment(
    out: &mut BezPath,
    p0: Point,
    p1: Point,
    roughness: f64,
    seed: u64,
    idx: &mut u64,
    continuous_endpoints: bool,
) {
    let delta = p1 - p0;
    let len = delta.hypot();
    if len < 1e-4 {
        return;
    }

    // Subdivide long lines so they exhibit gentle organic waviness rather than one giant bow.
    let chunks = ((len / 90.0).ceil() as usize).clamp(1, 8);
    let step = delta / (chunks as f64);
    let normal = Vec2::new(-delta.y / len, delta.x / len);

    for c in 0..chunks {
        let a = p0 + step * (c as f64);
        let b = if c + 1 == chunks {
            p1
        } else {
            p0 + step * ((c + 1) as f64)
        };
        let seg_len = (b - a).hypot();
        let max_offset = (roughness * 1.6).min(seg_len * 0.14);

        let end_pt = if continuous_endpoints && c + 1 == chunks {
            b
        } else {
            jitter_point(b, max_offset * 0.32, seed, idx)
        };

        let bow = hash_signed(seed, *idx) * max_offset * 0.85;
        *idx = idx.wrapping_add(1);

        let c1_base = a + (b - a) * 0.35 + normal * bow;
        let c2_base = a + (b - a) * 0.70 + normal * (bow * 0.85);
        let c1 = jitter_point(c1_base, max_offset * 0.45, seed, idx);
        let c2 = jitter_point(c2_base, max_offset * 0.45, seed, idx);

        out.curve_to(c1, c2, end_pt);
    }
}

/// Perturb a [`BezPath`] with deterministic hand-drawn wobble.
pub fn wobble_bezpath(path: &BezPath, roughness: f64, seed: u64, is_fill: bool) -> BezPath {
    if roughness <= 0.0 || !roughness.is_finite() {
        return path.clone();
    }

    let mut out = BezPath::new();
    let mut idx = 1u64;
    let mut subpath_start = Point::ZERO;
    let mut subpath_start_wobbled = Point::ZERO;
    let mut current = Point::ZERO;
    let mut has_subpath = false;

    let fill_scale = if is_fill { 0.65 } else { 1.0 };
    let eff_roughness = roughness * fill_scale;

    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                let start_jitter = (eff_roughness * 0.55).min(4.0);
                let p_j = jitter_point(p, start_jitter, seed, &mut idx);
                out.move_to(p_j);
                subpath_start = p;
                subpath_start_wobbled = p_j;
                current = p;
                has_subpath = true;
            },
            PathEl::LineTo(p) => {
                if !has_subpath {
                    out.move_to(p);
                    subpath_start = p;
                    subpath_start_wobbled = p;
                    has_subpath = true;
                } else {
                    push_sketch_segment(
                        &mut out,
                        current,
                        p,
                        eff_roughness,
                        seed,
                        &mut idx,
                        is_fill,
                    );
                }
                current = p;
            },
            PathEl::QuadTo(c, p) => {
                let len = (c - current).hypot() + (p - c).hypot();
                let max_offset = (eff_roughness * 1.4).min(len * 0.12);
                let cj = jitter_point(c, max_offset * 0.75, seed, &mut idx);
                let pj = if is_fill {
                    jitter_point(p, max_offset * 0.25, seed, &mut idx)
                } else {
                    jitter_point(p, max_offset * 0.35, seed, &mut idx)
                };
                out.quad_to(cj, pj);
                current = p;
            },
            PathEl::CurveTo(c1, c2, p) => {
                let len = (c1 - current).hypot() + (c2 - c1).hypot() + (p - c2).hypot();
                let max_offset = (eff_roughness * 1.4).min(len * 0.12);
                let c1j = jitter_point(c1, max_offset * 0.7, seed, &mut idx);
                let c2j = jitter_point(c2, max_offset * 0.7, seed, &mut idx);
                let pj = if is_fill {
                    jitter_point(p, max_offset * 0.25, seed, &mut idx)
                } else {
                    jitter_point(p, max_offset * 0.35, seed, &mut idx)
                };
                out.curve_to(c1j, c2j, pj);
                current = p;
            },
            PathEl::ClosePath => {
                if has_subpath {
                    if (subpath_start - current).hypot() > 1e-4 {
                        push_sketch_segment(
                            &mut out,
                            current,
                            subpath_start_wobbled,
                            eff_roughness,
                            seed,
                            &mut idx,
                            is_fill,
                        );
                    }
                    if is_fill {
                        out.close_path();
                    }
                    current = subpath_start;
                }
            },
        }
    }

    out
}

/// Flatten closed subpaths of `path` into polygon rings for scanline hatching.
fn flatten_to_polygons(path: &BezPath) -> Vec<Vec<Point>> {
    let mut polygons: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::new();

    kurbo::flatten(path.elements().iter().copied(), 0.5, |el| match el {
        PathEl::MoveTo(p) => {
            if current.len() >= 3 {
                polygons.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            current.push(p);
        },
        PathEl::LineTo(p) => {
            if current.last().is_none_or(|prev| (*prev - p).hypot() > 1e-4) {
                current.push(p);
            }
        },
        PathEl::ClosePath => {
            if current.len() >= 3 {
                polygons.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        },
        PathEl::QuadTo(..) | PathEl::CurveTo(..) => {},
    });

    if current.len() >= 3 {
        polygons.push(current);
    }

    polygons
}

/// Generate diagonal clipped scanline hatch strokes for `path` at `angle_rad`.
fn build_hachure_pass(
    polygons: &[Vec<Point>],
    angle_rad: f64,
    gap: f64,
    roughness: f64,
    seed: u64,
    out: &mut BezPath,
) {
    if polygons.is_empty() || gap <= 0.5 {
        return;
    }

    let (sin_a, cos_a) = angle_rad.sin_cos();
    let rot_to_scan = |p: Point| Point::new(p.x * cos_a + p.y * sin_a, -p.x * sin_a + p.y * cos_a);
    let rot_from_scan = |p: Point| Point::new(p.x * cos_a - p.y * sin_a, p.x * sin_a + p.y * cos_a);

    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut rotated_polys: Vec<Vec<Point>> = Vec::with_capacity(polygons.len());

    for poly in polygons {
        let mut rpoly = Vec::with_capacity(poly.len());
        for &p in poly {
            let rp = rot_to_scan(p);
            min_y = min_y.min(rp.y);
            max_y = max_y.max(rp.y);
            rpoly.push(rp);
        }
        rotated_polys.push(rpoly);
    }

    if !min_y.is_finite() || !max_y.is_finite() || max_y - min_y < 1e-3 {
        return;
    }

    let mut intersections: Vec<f64> = Vec::new();
    let mut idx = 1u64;
    // Guard against extreme pathological bounds by widening spacing evenly so
    // large shapes remain fully covered rather than truncated mid-way.
    let max_lines = 512usize;
    let effective_gap = gap.max((max_y - min_y) / max_lines as f64);
    let mut y = min_y + effective_gap * 0.5;
    let mut line_count = 0usize;

    while y < max_y && line_count < max_lines {
        intersections.clear();
        for poly in &rotated_polys {
            let n = poly.len();
            for i in 0..n {
                let a = poly[i];
                let b = poly[(i + 1) % n];
                // Half-open y interval avoids double-counting vertices.
                let (lo, hi) = if a.y < b.y { (a, b) } else { (b, a) };
                if y >= lo.y && y < hi.y {
                    let dy = hi.y - lo.y;
                    if dy > 1e-9 {
                        let t = (y - lo.y) / dy;
                        intersections.push(lo.x + t * (hi.x - lo.x));
                    }
                }
            }
        }

        intersections.sort_by(|a, b| a.total_cmp(b));
        let mut pair = 0usize;
        while pair + 1 < intersections.len() {
            let x0 = intersections[pair];
            let x1 = intersections[pair + 1];
            pair += 2;
            if x1 - x0 < 0.5 {
                continue;
            }
            let p0 = rot_from_scan(Point::new(x0, y));
            let p1 = rot_from_scan(Point::new(x1, y));
            if roughness > 0.0 {
                let start_jitter = (roughness * 0.4).min((x1 - x0) * 0.08);
                let p0j = jitter_point(p0, start_jitter, seed, &mut idx);
                out.move_to(p0j);
                push_sketch_segment(out, p0j, p1, roughness * 0.7, seed, &mut idx, false);
            } else {
                out.move_to(p0);
                out.line_to(p1);
            }
        }

        y += effective_gap;
        line_count += 1;
    }
}

/// Generate a hachure or cross-hatch fill [`BezPath`] clipped to `path`.
pub fn build_hachure_fill(
    path: &BezPath,
    style: FillStyle,
    gap: f64,
    roughness: f64,
    seed: u64,
) -> BezPath {
    let polygons = flatten_to_polygons(path);
    let mut out = BezPath::new();
    // Classic Rough.js -41° primary hatch angle.
    let primary_angle = -41.0_f64.to_radians();
    build_hachure_pass(&polygons, primary_angle, gap, roughness, seed, &mut out);
    if style == FillStyle::CrossHatch {
        let secondary_angle = 49.0_f64.to_radians();
        build_hachure_pass(
            &polygons,
            secondary_angle,
            gap,
            roughness,
            splitmix64(seed ^ 0xA24B_AED4_963E_E407),
            &mut out,
        );
    }
    out
}

/// Transform a single [`VelloPath`] according to `sketch` at `frame_seed`.
pub fn sketch_vello_path(
    vp: &VelloPath,
    sketch: SketchStyle,
    frame_seed: u64,
    path_index: u64,
) -> Vec<VelloPath> {
    if !sketch.is_active() {
        return vec![vp.clone()];
    }

    let base_seed = splitmix64(frame_seed ^ path_index.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut out = Vec::new();

    // 1. Fill layer (solid wobbled fill, or hachure/cross-hatch strokes).
    if vp.fill.is_some() || vp.fill_gradient.is_some() {
        match sketch.fill_style {
            FillStyle::Solid => {
                let fill_path = if sketch.roughness > 0.0 {
                    Arc::new(wobble_bezpath(
                        &vp.path,
                        sketch.roughness,
                        splitmix64(base_seed ^ 0x1111_2222_3333_4444),
                        true,
                    ))
                } else {
                    Arc::clone(&vp.path)
                };
                out.push(VelloPath {
                    path: fill_path,
                    fill: vp.fill,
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
                let stroke_w = vp.stroke.map_or(2.0, |(_, w)| w);
                let hachure_w = (stroke_w * 0.55).clamp(1.2, 4.0);
                // Adaptive gap: crisp at typical scene sizes, never too dense on large rects.
                let bbox = vp.path.bounding_box();
                let min_dim = bbox.width().min(bbox.height());
                let gap =
                    (f64::from(stroke_w) * 3.2).clamp(6.0, 14.0).min((min_dim * 0.25).max(4.0));
                let hachure_path = build_hachure_fill(
                    &vp.path,
                    sketch.fill_style,
                    gap,
                    sketch.roughness,
                    splitmix64(base_seed ^ 0x5555_6666_7777_8888),
                );
                if !hachure_path.is_empty() {
                    let hachure_color = vp.fill.unwrap_or(peniko::Color::WHITE);
                    out.push(VelloPath {
                        path: Arc::new(hachure_path),
                        fill: None,
                        stroke: Some((hachure_color, hachure_w)),
                        line_cap: 1,  // Round
                        line_join: 1, // Round
                        dash_pattern: None,
                        dash_offset: 0.0,
                        fill_gradient: None,
                        stroke_gradient: vp.fill_gradient.clone(),
                    });
                }
            },
        }
    }

    // 2. Stroke layer (multi-pass wobbled strokes when roughness > 0, or original stroke when roughness == 0).
    if vp.stroke.is_some() || vp.stroke_gradient.is_some() {
        if sketch.roughness > 0.0 {
            let passes = sketch.passes.clamp(1, 4);
            for pass in 0..passes {
                let pass_seed = splitmix64(
                    base_seed ^ (u64::from(pass) + 1).wrapping_mul(0xD6E8_FEB8_6659_FD93),
                );
                let wobbled = wobble_bezpath(&vp.path, sketch.roughness, pass_seed, false);
                out.push(VelloPath {
                    path: Arc::new(wobbled),
                    fill: None,
                    stroke: vp.stroke,
                    line_cap: 1,  // Round caps look natural for hand-drawn ink
                    line_join: 1, // Round joins avoid sharp spikes on jittered corners
                    dash_pattern: vp.dash_pattern.clone(),
                    dash_offset: vp.dash_offset,
                    fill_gradient: None,
                    stroke_gradient: vp.stroke_gradient.clone(),
                });
            }
        } else {
            out.push(VelloPath {
                path: Arc::clone(&vp.path),
                fill: None,
                stroke: vp.stroke,
                line_cap: vp.line_cap,
                line_join: vp.line_join,
                dash_pattern: vp.dash_pattern.clone(),
                dash_offset: vp.dash_offset,
                fill_gradient: None,
                stroke_gradient: vp.stroke_gradient.clone(),
            });
        }
    }

    out
}

/// Apply the deterministic sketch filter to all [`RenderCommand::Paths`] in `commands`.
pub(crate) fn apply_sketch_to_commands(
    commands: &mut [RenderCommand],
    sketch: SketchStyle,
    time_ms: u64,
) {
    if !sketch.is_active() {
        return;
    }
    let frame_seed = sketch.frame_seed(time_ms);
    let mut path_index = 0u64;
    for cmd in commands.iter_mut() {
        if let RenderCommand::Paths { paths } = cmd {
            let mut next = Vec::with_capacity(paths.len() * 2);
            for vp in paths.iter() {
                next.extend(sketch_vello_path(vp, sketch, frame_seed, path_index));
                path_index = path_index.wrapping_add(1);
            }
            *paths = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Rect;

    fn sample_rect_path() -> BezPath {
        Rect::new(-50.0, -30.0, 50.0, 30.0).to_path(0.1)
    }

    #[test]
    fn wobble_is_deterministic_and_seed_sensitive() {
        let base = sample_rect_path();
        let a = wobble_bezpath(&base, 1.5, 42, false);
        let b = wobble_bezpath(&base, 1.5, 42, false);
        let c = wobble_bezpath(&base, 1.5, 99, false);

        assert_eq!(a.elements(), b.elements());
        assert_ne!(a.elements(), c.elements());
    }

    #[test]
    fn boil_fps_quantizes_frame_seed() {
        let s = SketchStyle {
            roughness: 1.5,
            seed: 7,
            passes: 2,
            boil_fps: 8.0, // 125ms per bucket
            fill_style: FillStyle::Solid,
        };
        assert_eq!(s.frame_seed(0), s.frame_seed(120));
        assert_ne!(s.frame_seed(0), s.frame_seed(125));

        let static_s = SketchStyle { boil_fps: 0.0, ..s };
        assert_eq!(static_s.frame_seed(0), static_s.frame_seed(5000));
    }

    #[test]
    fn sketch_passes_clamps_and_emits_expected_count() {
        let vp = VelloPath {
            path: Arc::new(sample_rect_path()),
            fill: None,
            stroke: Some((peniko::Color::WHITE, 2.0)),
            ..VelloPath::default()
        };
        let style = SketchStyle {
            roughness: 1.2,
            seed: 1,
            passes: 2,
            boil_fps: 0.0,
            fill_style: FillStyle::Solid,
        };
        let out = sketch_vello_path(&vp, style, style.frame_seed(0), 0);
        assert_eq!(out.len(), 2);

        let clamped = SketchStyle {
            passes: 99,
            ..style
        };
        assert_eq!(sketch_vello_path(&vp, clamped, clamped.frame_seed(0), 0).len(), 4);
    }

    #[test]
    fn hachure_and_cross_hatch_stay_inside_rect_bounds() {
        let rect = Rect::new(-50.0, -30.0, 50.0, 30.0);
        let path = rect.to_path(0.1);
        let hachure = build_hachure_fill(&path, FillStyle::Hachure, 8.0, 0.0, 1);
        let cross = build_hachure_fill(&path, FillStyle::CrossHatch, 8.0, 0.0, 1);

        assert!(!hachure.is_empty());
        assert!(cross.elements().len() > hachure.elements().len());

        let hb = hachure.bounding_box();
        assert!(hb.x0 >= rect.x0 - 1e-3 && hb.x1 <= rect.x1 + 1e-3);
        assert!(hb.y0 >= rect.y0 - 1e-3 && hb.y1 <= rect.y1 + 1e-3);
    }

    #[test]
    fn hachure_widens_spacing_evenly_on_large_shapes() {
        let rect = Rect::new(0.0, 0.0, 10_000.0, 10_000.0);
        let path = rect.to_path(0.1);
        let hachure = build_hachure_fill(&path, FillStyle::Hachure, 4.0, 0.0, 1);
        let hb = hachure.bounding_box();
        assert!(hb.y1 > 9_000.0, "hachure truncated early at y1={}", hb.y1);
        assert!(hb.x1 > 9_000.0, "hachure truncated early at x1={}", hb.x1);
    }
}
