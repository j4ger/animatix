//! Deterministic RNG, path perturbation, overshoot/ticks, and polygon flattening.

use kurbo::{BezPath, PathEl, Point};

/// SplitMix64 mixing function — fast, deterministic, platform-independent.
#[inline]
pub(crate) fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[inline]
pub(crate) fn hash_pair(a: u64, b: u64) -> u64 {
    splitmix64(a ^ splitmix64(b))
}

/// Deterministic uniform f64 in `[-1.0, 1.0]`.
#[inline]
pub(crate) fn rand_signed(seed: u64, idx: u64) -> f64 {
    let h = hash_pair(seed, idx);
    let unit = (h >> 11) as f64 / ((1u64 << 53) as f64);
    unit * 2.0 - 1.0
}

/// Deterministic uniform f64 in `[0.0, 1.0)`.
#[inline]
pub(crate) fn rand_unit(seed: u64, idx: u64) -> f64 {
    let h = hash_pair(seed, idx);
    (h >> 11) as f64 / ((1u64 << 53) as f64)
}

/// Jitter a single point by up to `amp` pixels along each axis.
#[inline]
fn jitter_point(p: Point, amp: f64, seed: u64, idx: u64) -> Point {
    Point::new(
        p.x + rand_signed(seed, idx) * amp,
        p.y + rand_signed(seed, idx.wrapping_add(0x5555_aaaa)) * amp,
    )
}

/// Append a hand-drawn line segment from `p0` to `p1` (already jittered endpoints),
/// subdividing long lines into bowed cubic curves.
pub(crate) fn push_sketch_segment(
    out: &mut BezPath,
    p0: Point,
    p1: Point,
    roughness: f64,
    seed: u64,
    counter: &mut u64,
) {
    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;
    let len = dx.hypot(dy);
    if len < 1e-4 {
        return;
    }

    let steps = ((len / 48.0).ceil() as usize).clamp(1, 8);
    let max_offset = (roughness * 1.4).min(len * 0.12);
    let nx = -dy / len;
    let ny = dx / len;

    let mut prev = p0;
    for step in 1..=steps {
        let t = step as f64 / steps as f64;
        let next = if step == steps {
            p1
        } else {
            let base = Point::new(p0.x + dx * t, p0.y + dy * t);
            let idx = *counter;
            *counter += 1;
            let perp = rand_signed(seed, idx) * max_offset * 0.65;
            Point::new(base.x + nx * perp, base.y + ny * perp)
        };

        let seg_dx = next.x - prev.x;
        let seg_dy = next.y - prev.y;
        let c1_idx = *counter;
        *counter += 1;
        let c2_idx = *counter;
        *counter += 1;

        let bow1 = rand_signed(seed, c1_idx) * max_offset;
        let bow2 = rand_signed(seed, c2_idx) * max_offset;
        let c1 = Point::new(
            prev.x + seg_dx * (0.33 + rand_signed(seed, c1_idx + 1000) * 0.05) + nx * bow1,
            prev.y + seg_dy * (0.33 + rand_signed(seed, c1_idx + 1000) * 0.05) + ny * bow1,
        );
        let c2 = Point::new(
            prev.x + seg_dx * (0.67 + rand_signed(seed, c2_idx + 2000) * 0.05) + nx * bow2,
            prev.y + seg_dy * (0.67 + rand_signed(seed, c2_idx + 2000) * 0.05) + ny * bow2,
        );
        out.curve_to(c1, c2, next);
        prev = next;
    }
}

/// Deterministically perturb a `BezPath` with hand-drawn wobble.
/// Degenerate zero-length segments (`len < 1e-4`) are filtered out safely.
pub fn wobble_bezpath(path: &BezPath, roughness: f64, seed: u64, is_fill: bool) -> BezPath {
    if roughness <= 1e-4 {
        return path.clone();
    }
    let mut out = BezPath::new();
    let endpoint_amp = roughness * 1.25;
    let ctrl_amp = roughness * 1.75;
    let mut counter: u64 = 1;
    let mut current = Point::ZERO;
    let mut subpath_start = Point::ZERO;
    let mut subpath_start_wobbled = Point::ZERO;
    let mut current_wobbled = Point::ZERO;

    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                let p_j = jitter_point(p, endpoint_amp, seed, counter);
                counter += 2;
                out.move_to(p_j);
                current = p;
                subpath_start = p;
                current_wobbled = p_j;
                subpath_start_wobbled = p_j;
            },
            PathEl::LineTo(p) => {
                if (p - current).hypot() < 1e-4 {
                    continue;
                }
                let p_j = jitter_point(p, endpoint_amp, seed, counter);
                counter += 2;
                push_sketch_segment(&mut out, current_wobbled, p_j, roughness, seed, &mut counter);
                current = p;
                current_wobbled = p_j;
            },
            PathEl::QuadTo(c, p) => {
                let len = (p - current).hypot();
                if len < 1e-4 && (c - current).hypot() < 1e-4 {
                    continue;
                }
                let max_c = ctrl_amp.min(len * 0.25);
                let c_j = jitter_point(c, max_c, seed, counter);
                counter += 2;
                let p_j = jitter_point(p, endpoint_amp.min(len * 0.15), seed, counter);
                counter += 2;
                out.quad_to(c_j, p_j);
                current = p;
                current_wobbled = p_j;
            },
            PathEl::CurveTo(c1, c2, p) => {
                let len = (p - current).hypot();
                if len < 1e-4 && (c1 - current).hypot() < 1e-4 && (c2 - current).hypot() < 1e-4 {
                    continue;
                }
                let max_c = ctrl_amp.min(len * 0.25);
                let c1_j = jitter_point(c1, max_c, seed, counter);
                counter += 2;
                let c2_j = jitter_point(c2, max_c, seed, counter);
                counter += 2;
                let p_j = jitter_point(p, endpoint_amp.min(len * 0.15), seed, counter);
                counter += 2;
                out.curve_to(c1_j, c2_j, p_j);
                current = p;
                current_wobbled = p_j;
            },
            PathEl::ClosePath => {
                if (subpath_start - current).hypot() > 1e-4 {
                    push_sketch_segment(
                        &mut out,
                        current_wobbled,
                        subpath_start_wobbled,
                        roughness,
                        seed,
                        &mut counter,
                    );
                }
                if is_fill {
                    out.close_path();
                }
                current = subpath_start;
                current_wobbled = subpath_start_wobbled;
            },
        }
    }
    out
}

/// Extend straight line segments at both endpoints by `overshoot` pixels (classic
/// architectural sketch corners and blueprint extension ticks). Curves are kept intact.
pub fn apply_overshoot_to_path(path: &BezPath, overshoot: f64, seed: u64, jitter: bool) -> BezPath {
    if overshoot <= 1e-4 {
        return path.clone();
    }
    let mut out = BezPath::new();
    let mut current = Point::ZERO;
    let mut subpath_start = Point::ZERO;
    let mut idx: u64 = 1;

    let emit_extended_line = |p0: Point, p1: Point, out: &mut BezPath, idx: &mut u64| {
        let dx = p1.x - p0.x;
        let dy = p1.y - p0.y;
        let len = dx.hypot(dy);
        if len < 1e-4 {
            return;
        }
        let ux = dx / len;
        let uy = dy / len;
        let max_ext = overshoot.min(len * 0.35);
        let ext0 = if jitter {
            max_ext * (0.65 + 0.35 * rand_unit(seed, *idx))
        } else {
            max_ext
        };
        *idx += 1;
        let ext1 = if jitter {
            max_ext * (0.65 + 0.35 * rand_unit(seed, *idx))
        } else {
            max_ext
        };
        *idx += 1;
        let a = Point::new(p0.x - ux * ext0, p0.y - uy * ext0);
        let b = Point::new(p1.x + ux * ext1, p1.y + uy * ext1);
        out.move_to(a);
        out.line_to(b);
    };

    let mut has_cursor = false;
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                current = p;
                subpath_start = p;
                has_cursor = false;
            },
            PathEl::LineTo(p) => {
                emit_extended_line(current, p, &mut out, &mut idx);
                current = p;
                has_cursor = false;
            },
            PathEl::QuadTo(c, p) => {
                if !has_cursor {
                    out.move_to(current);
                }
                out.quad_to(c, p);
                current = p;
                has_cursor = true;
            },
            PathEl::CurveTo(c1, c2, p) => {
                if !has_cursor {
                    out.move_to(current);
                }
                out.curve_to(c1, c2, p);
                current = p;
                has_cursor = true;
            },
            PathEl::ClosePath => {
                if (subpath_start - current).hypot() > 1e-4 {
                    emit_extended_line(current, subpath_start, &mut out, &mut idx);
                }
                current = subpath_start;
                has_cursor = false;
            },
        }
    }
    out
}

/// Flatten a `BezPath` into closed polygons (one per subpath with >= 3 vertices).
pub(crate) fn flatten_to_polygons(path: &BezPath, tolerance: f64) -> Vec<Vec<Point>> {
    let mut polys: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    kurbo::flatten(path.elements().iter().copied(), tolerance, |el| match el {
        PathEl::MoveTo(p) => {
            if current.len() >= 3 {
                polys.push(std::mem::take(&mut current));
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
                polys.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        },
        PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
            if current.last().is_none_or(|prev| (*prev - p).hypot() > 1e-4) {
                current.push(p);
            }
        },
    });
    if current.len() >= 3 {
        polys.push(current);
    }
    polys
}

/// Ray-casting point-in-polygon test against a set of closed polygons (even-odd).
pub(crate) fn point_in_polygons(pt: Point, polys: &[Vec<Point>]) -> bool {
    let mut inside = false;
    for poly in polys {
        let n = poly.len();
        if n < 3 {
            continue;
        }
        let mut j = n - 1;
        for i in 0..n {
            let a = poly[i];
            let b = poly[j];
            let crosses = (a.y > pt.y) != (b.y > pt.y);
            if crosses {
                let x_hit = a.x + (pt.y - a.y) * (b.x - a.x) / (b.y - a.y);
                if pt.x < x_hit {
                    inside = !inside;
                }
            }
            j = i;
        }
    }
    inside
}
