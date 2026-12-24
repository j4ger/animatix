//! Bounded-budget vector fill generators: hachure, cross-hatch, zigzag, dots, and wash.

use kurbo::{Affine, BezPath, Point, Shape};
use peniko::Color;
use std::sync::Arc;

use crate::timeline::VelloPath;

use super::geometry::{
    flatten_to_polygons, hash_pair, point_in_polygons, push_sketch_segment, rand_signed,
    wobble_bezpath,
};

/// Hard per-shape budget on emitted fill primitives (segments or halftone dots)
/// to bound Vello GPU tile/path tessellation cost.
pub const MAX_FILL_ELEMENTS: usize = 180;

/// Compute sorted scanline intersection chords `(x0, x1)` into reusable scratch buffers.
fn scanline_chords(
    rotated_polys: &[Vec<Point>],
    y: f64,
    xs: &mut Vec<f64>,
    chords: &mut Vec<(f64, f64)>,
) {
    xs.clear();
    chords.clear();
    for poly in rotated_polys {
        let n = poly.len();
        for i in 0..n {
            let a = poly[i];
            let b = poly[(i + 1) % n];
            let (y0, y1) = (a.y, b.y);
            if (y0 <= y && y1 > y) || (y1 <= y && y0 > y) {
                let t = (y - y0) / (y1 - y0);
                xs.push(a.x + t * (b.x - a.x));
            }
        }
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    for &[x0, x1] in xs.as_chunks::<2>().0 {
        if (x1 - x0) > 1.0 {
            chords.push((x0, x1));
        }
    }
}

/// Build one scanline hachure pass with strict emitted-segment budget `max_segments`.
fn build_hachure_pass(
    polys: &[Vec<Point>],
    angle_deg: f64,
    gap: f64,
    roughness: f64,
    seed: u64,
    max_segments: usize,
) -> BezPath {
    let mut out = BezPath::new();
    if polys.is_empty() || gap <= 0.5 || max_segments == 0 {
        return out;
    }

    let rad = angle_deg.to_radians();
    let (sin_a, cos_a) = rad.sin_cos();

    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut rotated_polys: Vec<Vec<Point>> = Vec::with_capacity(polys.len());
    for poly in polys {
        let mut rpoly = Vec::with_capacity(poly.len());
        for &p in poly {
            let rx = p.x * cos_a + p.y * sin_a;
            let ry = -p.x * sin_a + p.y * cos_a;
            min_y = min_y.min(ry);
            max_y = max_y.max(ry);
            rpoly.push(Point::new(rx, ry));
        }
        rotated_polys.push(rpoly);
    }
    if !min_y.is_finite() || !max_y.is_finite() || max_y - min_y < 1.0 {
        return out;
    }

    // Coarsen gap automatically for huge shapes so the entire shape is evenly covered within budget.
    let span = max_y - min_y;
    let eff_gap = gap.max(span / (max_segments as f64));
    let mut y = min_y + eff_gap * 0.5;
    let mut counter: u64 = 1;
    let mut emitted = 0usize;
    let max_iters = max_segments.saturating_mul(8).max(64);
    let mut iters = 0usize;

    let mut xs = Vec::new();
    let mut chords = Vec::new();
    while y < max_y && emitted < max_segments && iters < max_iters {
        iters += 1;
        scanline_chords(&rotated_polys, y, &mut xs, &mut chords);
        for &(x0, x1) in &chords {
            if emitted >= max_segments {
                break;
            }
            let p0 = Point::new(x0 * cos_a - y * sin_a, x0 * sin_a + y * cos_a);
            let p1 = Point::new(x1 * cos_a - y * sin_a, x1 * sin_a + y * cos_a);
            if roughness > 1e-4 {
                let amp = roughness * 0.85;
                let p0j = Point::new(
                    p0.x + rand_signed(seed, counter) * amp,
                    p0.y + rand_signed(seed, counter + 1) * amp,
                );
                let p1j = Point::new(
                    p1.x + rand_signed(seed, counter + 2) * amp,
                    p1.y + rand_signed(seed, counter + 3) * amp,
                );
                counter += 4;
                out.move_to(p0j);
                push_sketch_segment(&mut out, p0j, p1j, roughness * 0.7, seed, &mut counter);
            } else {
                out.move_to(p0);
                out.line_to(p1);
            }
            emitted += 1;
        }
        let next_y = y + eff_gap;
        if next_y <= y {
            break;
        }
        y = next_y;
    }
    out
}

/// Generate a single compound `BezPath` of hachure or cross-hatch fill strokes.
pub fn build_hachure_fill(
    path: &BezPath,
    cross_hatch: bool,
    roughness: f64,
    density: f64,
    seed: u64,
) -> BezPath {
    let polys = flatten_to_polygons(path, 1.5);
    if polys.is_empty() {
        return BezPath::new();
    }
    let bbox = path.bounding_box();
    let diag = bbox.width().hypot(bbox.height());
    let base_gap = (diag / 26.0).clamp(5.5, 16.0);
    let gap = (base_gap / density.clamp(0.2, 3.0)).clamp(3.0, 36.0);
    let budget = if cross_hatch {
        MAX_FILL_ELEMENTS / 2
    } else {
        MAX_FILL_ELEMENTS
    };
    let mut combined = build_hachure_pass(&polys, -41.0, gap, roughness, seed, budget);
    if cross_hatch {
        let second =
            build_hachure_pass(&polys, 49.0, gap * 1.1, roughness, hash_pair(seed, 0x7777), budget);
        for el in second.elements() {
            combined.push(*el);
        }
    }
    combined
}

/// Generate a continuous back-and-forth zigzag marker fill clipped inside the shape.
pub fn build_zigzag_fill(path: &BezPath, roughness: f64, density: f64, seed: u64) -> BezPath {
    let polys = flatten_to_polygons(path, 1.5);
    if polys.is_empty() {
        return BezPath::new();
    }
    let bbox = path.bounding_box();
    let diag = bbox.width().hypot(bbox.height());
    let base_gap = (diag / 22.0).clamp(6.5, 18.0);
    let gap = (base_gap / density.clamp(0.2, 3.0)).clamp(3.5, 40.0);

    let rad = (-41.0_f64).to_radians();
    let (sin_a, cos_a) = rad.sin_cos();
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut rotated_polys: Vec<Vec<Point>> = Vec::with_capacity(polys.len());
    for poly in &polys {
        let mut rpoly = Vec::with_capacity(poly.len());
        for &p in poly {
            let rx = p.x * cos_a + p.y * sin_a;
            let ry = -p.x * sin_a + p.y * cos_a;
            min_y = min_y.min(ry);
            max_y = max_y.max(ry);
            rpoly.push(Point::new(rx, ry));
        }
        rotated_polys.push(rpoly);
    }
    if !min_y.is_finite() || !max_y.is_finite() || max_y - min_y < 1.0 {
        return BezPath::new();
    }

    let eff_gap = gap.max((max_y - min_y) / (MAX_FILL_ELEMENTS as f64));
    let mut out = BezPath::new();
    let mut y = min_y + eff_gap * 0.5;
    let mut flip = false;
    let mut prev_end: Option<Point> = None;
    let mut emitted = 0usize;
    let mut counter: u64 = 1;
    let max_iters = MAX_FILL_ELEMENTS.saturating_mul(8).max(64);
    let mut iters = 0usize;

    let mut xs = Vec::new();
    let mut chords = Vec::new();
    while y < max_y && emitted < MAX_FILL_ELEMENTS && iters < max_iters {
        iters += 1;
        scanline_chords(&rotated_polys, y, &mut xs, &mut chords);
        if chords.len() == 1 {
            let (x0, x1) = chords[0];
            let (sx, ex) = if flip { (x1, x0) } else { (x0, x1) };
            let p0 = Point::new(sx * cos_a - y * sin_a, sx * sin_a + y * cos_a);
            let p1 = Point::new(ex * cos_a - y * sin_a, ex * sin_a + y * cos_a);
            if let Some(pe) = prev_end {
                if (pe - p0).hypot() <= eff_gap * 2.8 {
                    if roughness > 1e-4 {
                        push_sketch_segment(&mut out, pe, p0, roughness * 0.5, seed, &mut counter);
                    } else {
                        out.line_to(p0);
                    }
                } else {
                    out.move_to(p0);
                }
            } else {
                out.move_to(p0);
            }
            if roughness > 1e-4 {
                push_sketch_segment(&mut out, p0, p1, roughness * 0.7, seed, &mut counter);
            } else {
                out.line_to(p1);
            }
            prev_end = Some(p1);
            flip = !flip;
            emitted += 1;
        } else {
            prev_end = None;
            for &(x0, x1) in &chords {
                if emitted >= MAX_FILL_ELEMENTS {
                    break;
                }
                let p0 = Point::new(x0 * cos_a - y * sin_a, x0 * sin_a + y * cos_a);
                let p1 = Point::new(x1 * cos_a - y * sin_a, x1 * sin_a + y * cos_a);
                out.move_to(p0);
                if roughness > 1e-4 {
                    push_sketch_segment(&mut out, p0, p1, roughness * 0.7, seed, &mut counter);
                } else {
                    out.line_to(p1);
                }
                emitted += 1;
            }
        }
        let next_y = y + eff_gap;
        if next_y <= y {
            break;
        }
        y = next_y;
    }
    out
}

/// Generate a halftone dot pattern packed into 1 compound `BezPath` of
/// consistent positive-winding 4-vertex diamonds (4x fewer segments than cubic circles).
pub fn build_dots_fill(path: &BezPath, density: f64, seed: u64) -> BezPath {
    let polys = flatten_to_polygons(path, 1.5);
    let mut out = BezPath::new();
    if polys.is_empty() {
        return out;
    }
    let bbox = path.bounding_box();
    let w = bbox.width();
    let h = bbox.height();
    if w < 2.0 || h < 2.0 {
        return out;
    }

    let base_pitch = ((w.hypot(h)) / 18.0).clamp(7.0, 18.0);
    let desired_pitch = (base_pitch / density.clamp(0.2, 3.0)).clamp(4.5, 36.0);
    // Coarsen pitch so total lattice candidates stay near MAX_FILL_ELEMENTS.
    let area_pitch = ((w * h) / (MAX_FILL_ELEMENTS as f64)).sqrt();
    let pitch = desired_pitch.max(area_pitch);
    let radius = (pitch * 0.27).clamp(1.2, 5.5);

    let mut emitted = 0usize;
    let mut row = 0usize;
    let mut y = bbox.y0 + pitch * 0.5;
    let mut idx: u64 = 1;
    let max_iters = MAX_FILL_ELEMENTS.saturating_mul(8).max(64);
    let mut total_iters = 0usize;

    while y < bbox.y1 && emitted < MAX_FILL_ELEMENTS && total_iters < max_iters {
        let x_offset = if row % 2 == 1 { pitch * 0.5 } else { 0.0 };
        let mut x = bbox.x0 + pitch * 0.5 + x_offset;
        while x < bbox.x1 && emitted < MAX_FILL_ELEMENTS && total_iters < max_iters {
            total_iters += 1;
            let jx = rand_signed(seed, idx) * (pitch * 0.04);
            let jy = rand_signed(seed, idx + 1) * (pitch * 0.04);
            idx += 2;
            let pt = Point::new(x + jx, y + jy);
            if point_in_polygons(pt, &polys)
                && point_in_polygons(Point::new(pt.x, pt.y - radius), &polys)
                && point_in_polygons(Point::new(pt.x + radius, pt.y), &polys)
                && point_in_polygons(Point::new(pt.x, pt.y + radius), &polys)
                && point_in_polygons(Point::new(pt.x - radius, pt.y), &polys)
            {
                // Consistent clockwise/positive winding in screen Y-down coords.
                out.move_to(Point::new(pt.x, pt.y - radius));
                out.line_to(Point::new(pt.x + radius, pt.y));
                out.line_to(Point::new(pt.x, pt.y + radius));
                out.line_to(Point::new(pt.x - radius, pt.y));
                out.close_path();
                emitted += 1;
            }
            let next_x = x + pitch;
            if next_x <= x {
                break;
            }
            x = next_x;
        }
        let next_y = y + pitch;
        if next_y <= y {
            break;
        }
        y = next_y;
        row += 1;
    }
    out
}

/// Build 3 translucent slightly-offset wobbled fill layers simulating watercolor wash.
pub fn build_wash_fills(
    base_path: &BezPath,
    vp: &VelloPath,
    fill_color: Color,
    roughness: f64,
    fill_offset: [f64; 2],
    seed: u64,
) -> Vec<VelloPath> {
    let rgba = fill_color.to_rgba8();
    if rgba.a == 0 {
        return Vec::new();
    }
    let alpha_weights = [0.38_f32, 0.34_f32, 0.28_f32];
    let wash_roughness = roughness.max(0.85);
    let mut out = Vec::with_capacity(3);

    for (layer, &weight) in alpha_weights.iter().enumerate() {
        let layer_seed = hash_pair(seed, 0x3333_u64.wrapping_add(layer as u64));
        let ox = fill_offset[0] + rand_signed(layer_seed, 11) * 3.2;
        let oy = fill_offset[1] + rand_signed(layer_seed, 29) * 3.2;
        let shifted = Affine::translate((ox, oy)) * base_path;
        let wobbled = wobble_bezpath(&shifted, wash_roughness, layer_seed, true);
        let layer_a = ((f32::from(rgba.a) * weight).round() as u32).clamp(1, 255) as u8;
        let layer_color = Color::from_rgba8(rgba.r, rgba.g, rgba.b, layer_a);
        out.push(VelloPath {
            path: Arc::new(wobbled),
            fill: Some(layer_color),
            stroke: None,
            line_cap: vp.line_cap,
            line_join: vp.line_join,
            dash_pattern: None,
            dash_offset: 0.0,
            fill_gradient: if layer == 0 {
                vp.fill_gradient.clone()
            } else {
                None
            },
            stroke_gradient: None,
        });
    }
    out
}
