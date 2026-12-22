//! CPU variable-width brush ribbon expansion (`tapered`, `calligraphy`, `chalk`).
//!
//! All ribbons emit closed positive-winding `BezPath` polygons filled by Vello
//! under `Fill::NonZero`, with adaptive flattening and a hard per-subpath sample cap.

use kurbo::{BezPath, PathEl, Point};
use peniko::Color;
use std::sync::Arc;

use crate::timeline::VelloPath;

use super::geometry::{hash_pair, rand_signed, rand_unit};

/// Maximum sampled points per subpath for variable-width brush expansion.
const MAX_SUBPATH_SAMPLES: usize = 256;

/// Stroke brush mode for stylized paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StrokeBrush {
    /// Standard uniform-width Vello stroke.
    #[default]
    Uniform,
    /// Pressure-tapered variable-width ink ribbon.
    Tapered,
    /// Fixed-angle broad calligraphy nib ribbon.
    Calligraphy,
    /// Multi-strand broken dusty chalk ribbon.
    Chalk,
}

impl StrokeBrush {
    /// Parse a stroke brush name, defaulting to [`StrokeBrush::Uniform`].
    pub fn from_str_opt(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "tapered" => Self::Tapered,
            "calligraphy" => Self::Calligraphy,
            "chalk" => Self::Chalk,
            _ => Self::Uniform,
        }
    }
}

struct SampledSubpath {
    points: Vec<Point>,
    closed: bool,
}

/// Flatten `path` into deduplicated polylines capped at [`MAX_SUBPATH_SAMPLES`].
fn flatten_subpaths_capped(path: &BezPath, tolerance: f64) -> Vec<SampledSubpath> {
    let mut subpaths: Vec<SampledSubpath> = Vec::new();
    let mut pts: Vec<Point> = Vec::new();
    let mut closed = false;

    let flush = |pts: &mut Vec<Point>, closed: &mut bool, out: &mut Vec<SampledSubpath>| {
        if pts.len() >= 2 {
            // Downsample evenly if flattening exceeded MAX_SUBPATH_SAMPLES.
            let final_pts = if pts.len() > MAX_SUBPATH_SAMPLES {
                let n = pts.len();
                (0..MAX_SUBPATH_SAMPLES)
                    .map(|i| {
                        let idx = i * (n - 1) / (MAX_SUBPATH_SAMPLES - 1);
                        pts[idx]
                    })
                    .collect()
            } else {
                std::mem::take(pts)
            };
            out.push(SampledSubpath {
                points: final_pts,
                closed: *closed,
            });
        }
        pts.clear();
        *closed = false;
    };

    kurbo::flatten(path.elements().iter().copied(), tolerance, |el| match el {
        PathEl::MoveTo(p) => {
            flush(&mut pts, &mut closed, &mut subpaths);
            pts.push(p);
        },
        PathEl::LineTo(p) | PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
            if pts.last().is_none_or(|prev| (*prev - p).hypot() > 1e-3) {
                pts.push(p);
            }
        },
        PathEl::ClosePath => {
            if let Some(&first) = pts.first()
                && pts.last().is_some_and(|last| (*last - first).hypot() > 1e-3)
            {
                pts.push(first);
            }
            closed = true;
            flush(&mut pts, &mut closed, &mut subpaths);
        },
    });
    flush(&mut pts, &mut closed, &mut subpaths);
    subpaths
}

/// Compute cumulative arc lengths along a polyline.
fn cumulative_lengths(pts: &[Point]) -> Vec<f64> {
    let mut acc = Vec::with_capacity(pts.len());
    acc.push(0.0);
    let mut total = 0.0;
    for pair in pts.windows(2) {
        total += (pair[1] - pair[0]).hypot();
        acc.push(total);
    }
    acc
}

/// Append a single closed ribbon polygon from a polyline with per-vertex half-width
/// and bevel-clamped normals to prevent bow-tie self-intersection under `NonZero`.
fn append_ribbon_polygon(
    out: &mut BezPath,
    pts: &[Point],
    half_widths: &[f64],
    nib_dir: Option<(f64, f64)>,
) {
    let n = pts.len();
    if n < 2 {
        return;
    }
    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);

    for i in 0..n {
        let hw = half_widths[i].max(0.15);
        let (ox, oy) = if let Some((nx, ny)) = nib_dir {
            (nx * hw, ny * hw)
        } else {
            // Compute incoming and outgoing unit tangents.
            let t_in = if i > 0 {
                let d = pts[i] - pts[i - 1];
                let l = d.hypot();
                if l > 1e-4 {
                    Some((d.x / l, d.y / l))
                } else {
                    None
                }
            } else {
                None
            };
            let t_out = if i + 1 < n {
                let d = pts[i + 1] - pts[i];
                let l = d.hypot();
                if l > 1e-4 {
                    Some((d.x / l, d.y / l))
                } else {
                    None
                }
            } else {
                None
            };
            let (tx, ty) = match (t_in, t_out) {
                (Some((ax, ay)), Some((bx, by))) => {
                    let dot = ax * bx + ay * by;
                    if dot < -0.25 {
                        // Sharp corner: clamp to outgoing normal to avoid bow-tie self-intersection.
                        (bx, by)
                    } else {
                        let sx = ax + bx;
                        let sy = ay + by;
                        let sl = sx.hypot(sy);
                        if sl > 1e-4 {
                            (sx / sl, sy / sl)
                        } else {
                            (bx, by)
                        }
                    }
                },
                (Some(t), None) | (None, Some(t)) => t,
                (None, None) => (1.0, 0.0),
            };
            (-ty * hw, tx * hw)
        };
        left.push(Point::new(pts[i].x + ox, pts[i].y + oy));
        right.push(Point::new(pts[i].x - ox, pts[i].y - oy));
    }

    out.move_to(left[0]);
    for &p in &left[1..] {
        out.line_to(p);
    }
    for &p in right.iter().rev() {
        out.line_to(p);
    }
    out.close_path();
}

/// Build variable-width filled stroke path(s) for `Tapered`, `Calligraphy`, or `Chalk`.
pub fn build_brush_stroke_paths(
    path: &BezPath,
    vp: &VelloPath,
    stroke_color: Color,
    stroke_width: f32,
    brush: StrokeBrush,
    roughness: f64,
    seed: u64,
) -> Vec<VelloPath> {
    let width = if stroke_width.is_finite() {
        f64::from(stroke_width).max(0.75)
    } else {
        0.75
    };
    let roughness = if roughness.is_finite() {
        roughness.max(0.0)
    } else {
        0.0
    };
    let tolerance = (width * 0.15).max(0.75);
    let subpaths = flatten_subpaths_capped(path, tolerance);
    if subpaths.is_empty() {
        return Vec::new();
    }

    let mut compound = BezPath::new();
    match brush {
        StrokeBrush::Uniform => return Vec::new(),
        StrokeBrush::Tapered => {
            for (sp_idx, sp) in subpaths.iter().enumerate() {
                let lengths = cumulative_lengths(&sp.points);
                let total = lengths.last().copied().unwrap_or(1.0).max(1e-4);
                let sp_seed = hash_pair(seed, sp_idx as u64);
                let half_widths: Vec<f64> = lengths
                    .iter()
                    .enumerate()
                    .map(|(i, &dist)| {
                        let u = (dist / total).clamp(0.0, 1.0);
                        let envelope = if sp.closed {
                            0.78 + 0.34 * (std::f64::consts::TAU * u).sin().abs()
                        } else {
                            let s = (std::f64::consts::PI * u).sin().max(0.0);
                            0.18 + 0.92 * s.powf(0.42)
                        };
                        let jitter =
                            1.0 + rand_signed(sp_seed, i as u64) * (roughness * 0.08).min(0.18);
                        (width * 0.5 * envelope * jitter).max(0.2)
                    })
                    .collect();
                append_ribbon_polygon(&mut compound, &sp.points, &half_widths, None);
            }
        },
        StrokeBrush::Calligraphy => {
            // Fixed -35 deg broad nib vector.
            let nib_rad = (-35.0_f64).to_radians();
            let nib = (nib_rad.cos(), nib_rad.sin());
            for sp in &subpaths {
                let half_widths = vec![width * 0.55; sp.points.len()];
                append_ribbon_polygon(&mut compound, &sp.points, &half_widths, Some(nib));
            }
        },
        StrokeBrush::Chalk => {
            // 3 micro-offset broken chalk strands packed into 1 compound BezPath.
            for (sp_idx, sp) in subpaths.iter().enumerate() {
                let n = sp.points.len();
                if n < 2 {
                    continue;
                }
                for strand in 0..3u64 {
                    let s_seed = hash_pair(seed, (sp_idx as u64) * 17 + strand + 1);
                    let strand_offset = (strand as f64 - 1.0) * (width * 0.24);
                    let mut seg_pts: Vec<Point> = Vec::new();
                    let mut seg_hw: Vec<f64> = Vec::new();

                    for (i, pt) in sp.points.iter().enumerate() {
                        // Occasional dry-chalk grain break on outer strands.
                        let skip = strand != 1 && rand_unit(s_seed, i as u64 + 700) < 0.16;
                        if skip {
                            if seg_pts.len() >= 2 {
                                append_ribbon_polygon(&mut compound, &seg_pts, &seg_hw, None);
                            }
                            seg_pts.clear();
                            seg_hw.clear();
                            continue;
                        }
                        let jx =
                            rand_signed(s_seed, i as u64 * 2) * (width * 0.18 + roughness * 0.35);
                        let jy = rand_signed(s_seed, i as u64 * 2 + 1)
                            * (width * 0.18 + roughness * 0.35);
                        seg_pts.push(Point::new(
                            pt.x + strand_offset + jx,
                            pt.y + strand_offset * 0.6 + jy,
                        ));
                        let hw =
                            (width * (0.20 + 0.14 * rand_unit(s_seed, i as u64 + 300))).max(0.35);
                        seg_hw.push(hw);
                    }
                    if seg_pts.len() >= 2 {
                        append_ribbon_polygon(&mut compound, &seg_pts, &seg_hw, None);
                    }
                }
            }
        },
    }

    if compound.elements().is_empty() {
        return Vec::new();
    }

    // Chalk slightly softens alpha for dusty texture.
    let fill_color = if brush == StrokeBrush::Chalk {
        let rgba = stroke_color.to_rgba8();
        if rgba.a == 0 {
            return Vec::new();
        }
        let a = ((f32::from(rgba.a) * 0.88).round() as u32).clamp(1, 255) as u8;
        Color::from_rgba8(rgba.r, rgba.g, rgba.b, a)
    } else {
        stroke_color
    };

    vec![VelloPath {
        path: Arc::new(compound),
        fill: Some(fill_color),
        stroke: None,
        line_cap: vp.line_cap,
        line_join: vp.line_join,
        dash_pattern: None,
        dash_offset: 0.0,
        fill_gradient: vp.stroke_gradient.clone(),
        stroke_gradient: None,
    }]
}
