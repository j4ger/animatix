//! Path trimming by normalized progress for stroke animations.
//!
//! Given a `BezPath` and a `progress` value in `[0, 1]`, produces a new
//! `BezPath` containing only the leading fraction of the path's **arc
//! length**. A segment that straddles the cut point is split at the exact
//! arc-length fraction (`ParamCurveArclen::inv_arclen` + `subsegment` for
//! quads/cubics, exact linear interpolation for lines), so straight strokes
//! and curved strokes draw smoothly to the exact target arc length.

use kurbo::{BezPath, ParamCurve, ParamCurveArclen, ParamCurveDeriv, PathSeg, Point, Vec2};

/// Arc-length quadrature and inversion accuracy for quadratic/cubic segments.
const ARCLEN_ACCURACY: f64 = 1e-6;

/// Exact arc length of one path segment.
fn segment_arclen(seg: &PathSeg) -> f64 {
    match seg {
        PathSeg::Line(l) => (l.p1 - l.p0).hypot(),
        PathSeg::Quad(q) => q.arclen(ARCLEN_ACCURACY),
        PathSeg::Cubic(c) => c.arclen(ARCLEN_ACCURACY),
    }
}

/// The `[start_arclen, end_arclen]` slice of one segment, as a segment.
fn cut_segment_range(seg: &PathSeg, start_arclen: f64, end_arclen: f64, seg_len: f64) -> PathSeg {
    let safe_t = |raw: f64, lo: f64| {
        if raw.is_finite() {
            raw.clamp(lo, 1.0)
        } else {
            lo
        }
    };
    if !seg_len.is_finite() || seg_len <= 0.0 {
        let p = seg.start();
        return PathSeg::Line(kurbo::Line::new(p, p));
    }
    match seg {
        PathSeg::Line(l) => {
            let t0 = safe_t(start_arclen / seg_len, 0.0);
            let t1 = safe_t(end_arclen / seg_len, t0);
            PathSeg::Line(kurbo::Line::new(l.p0.lerp(l.p1, t0), l.p0.lerp(l.p1, t1)))
        },
        PathSeg::Quad(q) => {
            let t0 = if start_arclen <= 0.0 {
                0.0
            } else {
                safe_t(q.inv_arclen(start_arclen, ARCLEN_ACCURACY), 0.0)
            };
            let t1 = if end_arclen >= seg_len {
                1.0
            } else {
                safe_t(q.inv_arclen(end_arclen, ARCLEN_ACCURACY), t0)
            };
            PathSeg::Quad(q.subsegment(t0..t1))
        },
        PathSeg::Cubic(c) => {
            let t0 = if start_arclen <= 0.0 {
                0.0
            } else {
                safe_t(c.inv_arclen(start_arclen, ARCLEN_ACCURACY), 0.0)
            };
            let t1 = if end_arclen >= seg_len {
                1.0
            } else {
                safe_t(c.inv_arclen(end_arclen, ARCLEN_ACCURACY), t0)
            };
            PathSeg::Cubic(c.subsegment(t0..t1))
        },
    }
}

/// Append `seg` to `path`; `need_move` opens the subpath first (a run of
/// consecutive segments shares one move so corner line joins survive).
fn push_segment(path: &mut BezPath, seg: &PathSeg, need_move: bool) {
    if need_move {
        path.move_to(seg.start());
    }
    match seg {
        PathSeg::Line(l) => path.line_to(l.p1),
        PathSeg::Quad(q) => path.quad_to(q.p1, q.p2),
        PathSeg::Cubic(c) => path.curve_to(c.p1, c.p2, c.p3),
    };
}

/// Precomputed cumulative segment arc-length table for a `BezPath`.
///
/// Builds segment lengths once in `O(S)` and answers range trims and endpoint
/// lookups in `O(log S)` via binary search (`partition_point`), avoiding
/// repeated `ParamCurveArclen::arclen` quadrature across animated frames or
/// multi-sample path queries.
#[derive(Clone, Debug)]
pub struct PathArclenTable {
    segments: Vec<PathSeg>,
    cum_lengths: Vec<f64>,
    total_length: f64,
}

impl PathArclenTable {
    /// Compute the cumulative arc-length table for `path`.
    pub fn from_path(path: &BezPath) -> Self {
        let segments: Vec<PathSeg> = path.segments().collect();
        let mut cum_lengths = Vec::with_capacity(segments.len() + 1);
        let mut total = 0.0;
        cum_lengths.push(0.0);
        for seg in &segments {
            total += segment_arclen(seg);
            cum_lengths.push(total);
        }
        Self {
            segments,
            cum_lengths,
            total_length: total,
        }
    }

    /// Total arc length of the indexed path.
    #[inline]
    pub fn total_length(&self) -> f64 {
        self.total_length
    }

    /// Whether the indexed path has no drawable segments.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// Trim the indexed path to the `[start, end]` fraction of its total arc length.
    ///
    /// Uses `O(log S)` binary search (`partition_point`) to jump directly to the
    /// starting segment.
    pub fn trim_range(&self, start: f64, end: f64) -> BezPath {
        if !start.is_finite() || !end.is_finite() {
            return BezPath::new();
        }
        let start = start.clamp(0.0, 1.0);
        let end = end.clamp(0.0, 1.0);
        if start >= end || self.segments.is_empty() || self.total_length <= 0.0 {
            return BezPath::new();
        }
        let start_dist = start * self.total_length;
        let end_dist = end * self.total_length;
        let boundary_eps = (self.total_length * 1e-9).max(1e-9);

        // First segment whose end cumulative length exceeds `start_dist + boundary_eps`.
        let start_idx = self.cum_lengths[1..].partition_point(|&c| c <= start_dist + boundary_eps);

        let mut result = BezPath::new();
        let mut last_end: Option<Point> = None;
        for idx in start_idx..self.segments.len() {
            let consumed = self.cum_lengths[idx];
            if consumed >= end_dist - boundary_eps {
                break;
            }
            let seg = &self.segments[idx];
            let len = self.cum_lengths[idx + 1] - consumed;
            if len <= 0.0 {
                continue;
            }
            let local_start = (start_dist - consumed).max(0.0);
            let local_end = (end_dist - consumed).min(len);
            let keep_whole = local_start <= boundary_eps && local_end + boundary_eps >= len;
            let out_seg = if keep_whole {
                *seg
            } else {
                cut_segment_range(seg, local_start, local_end, len)
            };
            let need_move = last_end.is_none_or(|p| p != out_seg.start());
            push_segment(&mut result, &out_seg, need_move);
            last_end = Some(out_seg.end());
        }
        result
    }

    /// Trim the indexed path to the first `progress` fraction of its total arc length.
    #[inline]
    pub fn trim_progress(&self, progress: f64) -> BezPath {
        self.trim_range(0.0, progress)
    }

    /// Return the point on the path at normalized arc-length `progress` in `[0, 1]`.
    ///
    /// Uses `O(log S)` binary search directly without allocating a trimmed `BezPath`.
    pub fn endpoint_at_progress(&self, progress: f64) -> Option<Point> {
        let progress = progress.clamp(0.0, 1.0);
        if progress <= 0.0 || self.segments.is_empty() || self.total_length <= 0.0 {
            return None;
        }
        if progress >= 1.0 {
            return self.segments.last().map(ParamCurve::end);
        }
        let end_dist = progress * self.total_length;
        let boundary_eps = (self.total_length * 1e-9).max(1e-9);
        let idx = self.cum_lengths[1..]
            .partition_point(|&c| c < end_dist - boundary_eps)
            .min(self.segments.len() - 1);
        let consumed = self.cum_lengths[idx];
        let seg = &self.segments[idx];
        let len = self.cum_lengths[idx + 1] - consumed;
        if len <= 0.0 {
            return Some(seg.end());
        }
        let local_end = (end_dist - consumed).clamp(0.0, len);
        if local_end + boundary_eps >= len {
            Some(seg.end())
        } else {
            Some(match seg {
                PathSeg::Line(l) => l.p0.lerp(l.p1, (local_end / len).clamp(0.0, 1.0)),
                PathSeg::Quad(q) => {
                    q.eval(q.inv_arclen(local_end, ARCLEN_ACCURACY).clamp(0.0, 1.0))
                },
                PathSeg::Cubic(c) => {
                    c.eval(c.inv_arclen(local_end, ARCLEN_ACCURACY).clamp(0.0, 1.0))
                },
            })
        }
    }

    /// Return the point and unit tangent vector at arc-length distance `dist`
    /// along the path (clamped to `[0, total_length]`).
    pub fn point_and_tangent_at_distance(&self, dist: f64) -> Option<(Point, Vec2)> {
        if self.segments.is_empty() || self.total_length <= 0.0 || !dist.is_finite() {
            return None;
        }
        let d = dist.clamp(0.0, self.total_length);
        let boundary_eps = (self.total_length * 1e-9).max(1e-9);
        let idx = if d <= boundary_eps {
            0
        } else if d + boundary_eps >= self.total_length {
            self.segments.len() - 1
        } else {
            self.cum_lengths[1..]
                .partition_point(|&c| c < d - boundary_eps)
                .min(self.segments.len() - 1)
        };

        let consumed = self.cum_lengths[idx];
        let seg = &self.segments[idx];
        let len = self.cum_lengths[idx + 1] - consumed;
        let local_d = (d - consumed).clamp(0.0, len.max(0.0));
        let t = if len <= 1e-12 || local_d <= boundary_eps {
            0.0
        } else if local_d + boundary_eps >= len {
            1.0
        } else {
            match seg {
                PathSeg::Line(_) => (local_d / len).clamp(0.0, 1.0),
                PathSeg::Quad(q) => q.inv_arclen(local_d, ARCLEN_ACCURACY).clamp(0.0, 1.0),
                PathSeg::Cubic(c) => c.inv_arclen(local_d, ARCLEN_ACCURACY).clamp(0.0, 1.0),
            }
        };

        let pt = seg.eval(t);
        let mut deriv = match seg {
            PathSeg::Line(l) => l.p1 - l.p0,
            PathSeg::Quad(q) => {
                let v = q.deriv().eval(t).to_vec2();
                if v.hypot2() < 1e-12 { q.p2 - q.p0 } else { v }
            },
            PathSeg::Cubic(c) => {
                let d_curve = c.deriv();
                let mut v = d_curve.eval(t).to_vec2();
                if v.hypot2() < 1e-12 {
                    let t_alt = if t < 0.5 {
                        (t + 1e-3).min(1.0)
                    } else {
                        (t - 1e-3).max(0.0)
                    };
                    v = d_curve.eval(t_alt).to_vec2();
                }
                if v.hypot2() < 1e-12 { c.p3 - c.p0 } else { v }
            },
        };
        let norm = deriv.hypot();
        if norm > 1e-12 {
            deriv /= norm;
        } else {
            deriv = Vec2::new(1.0, 0.0);
        }
        Some((pt, deriv))
    }

    /// True when the path's first and last endpoints meet (within 1.0 scene px).
    #[inline]
    pub fn is_closed_loop(&self) -> bool {
        let (Some(first), Some(last)) = (self.segments.first(), self.segments.last()) else {
            return false;
        };
        (first.start() - last.end()).hypot() <= 1.0
    }
}

/// Trim a bezier path to the `[start, end]` fraction of its total arc length.
///
/// Both `start` and `end` are clamped to `[0.0, 1.0]`.
/// When `start >= end`, returns an empty path.
/// When `start <= 0.0 && end >= 1.0`, returns the full path unchanged.
pub fn trim_path_by_range(path: &BezPath, start: f64, end: f64) -> BezPath {
    let start = start.clamp(0.0, 1.0);
    let end = end.clamp(0.0, 1.0);
    if start >= end {
        return BezPath::new();
    }
    if start <= 0.0 && end >= 1.0 {
        return path.clone();
    }
    let table = PathArclenTable::from_path(path);
    if table.is_empty() || table.total_length() <= 0.0 {
        // Zero-length geometry (a dot) cannot be meaningfully partial.
        return path.clone();
    }
    table.trim_range(start, end)
}

/// Trim a bezier path to the first `progress` fraction of its total arc length.
///
/// `progress` must be in `[0.0, 1.0]`.
/// At `progress = 0.0` returns an empty path.
/// At `progress = 1.0` returns the full path unchanged.
///
/// A partially-consumed segment is cut at the exact arc-length fraction and the
/// result is left open — a closed stroke drawing at 50% renders as half an
/// outline, not half plus a chord back to the start.
pub fn trim_path_by_progress(path: &BezPath, progress: f64) -> BezPath {
    trim_path_by_range(path, 0.0, progress)
}

/// Return the terminal point of `path` after trimming to `progress` in `[0, 1]`.
///
/// Returns `None` when `progress <= 0.0` or the trimmed path has no drawable segments.
pub fn trimmed_path_endpoint(path: &BezPath, progress: f64) -> Option<Point> {
    if progress <= 0.0 {
        return None;
    }
    PathArclenTable::from_path(path).endpoint_at_progress(progress)
}

/// Normalize arc-length progress `u` for path sampling.
///
/// When `loop_path` is `true`, values inside `0.0..=1.0` (including exact `1.0`)
/// are preserved at the endpoint instead of wrapping `1.0.rem_euclid(1.0)` back
/// to `0.0`; only values strictly `< 0.0` or `> 1.0` wrap modulo `1.0`.
#[inline]
pub fn normalize_along_progress(u: f64, loop_path: bool) -> f64 {
    if !u.is_finite() {
        return 0.0;
    }
    if loop_path {
        if (0.0..=1.0).contains(&u) {
            u
        } else {
            u.rem_euclid(1.0)
        }
    } else {
        u.clamp(0.0, 1.0)
    }
}

/// First `MoveTo` point in `path`, or `Point::ZERO` if the path has none.
fn first_move_to(path: &BezPath) -> Point {
    path.elements()
        .iter()
        .find_map(|el| match el {
            kurbo::PathEl::MoveTo(p) => Some(*p),
            _ => None, // Skip non-MoveTo segments when finding zero-length fallback.
        })
        .unwrap_or(Point::ZERO)
}

/// Sample `(point, tangent_angle_degrees)` along `path` at normalized arc-length `u`.
///
/// On zero-length paths, falls back to the first `MoveTo` point instead of `Point::ZERO`.
pub fn sample_path_point_and_angle(path: &BezPath, u: f64, loop_path: bool) -> (Point, f64) {
    let table = PathArclenTable::from_path(path);
    if table.is_empty() || table.total_length() <= 0.0 {
        return (first_move_to(path), 0.0);
    }
    let p = normalize_along_progress(u, loop_path);
    let dist = p * table.total_length();
    match table.point_and_tangent_at_distance(dist) {
        Some((pt, tangent)) => (pt, tangent.y.atan2(tangent.x).to_degrees()),
        None => (first_move_to(path), 0.0),
    }
}

#[cfg(test)]
mod tests {
    use kurbo::{BezPath, CubicBez, ParamCurve, ParamCurveArclen, PathEl, Point};

    use super::{trim_path_by_progress, trimmed_path_endpoint};

    fn endpoint(path: &BezPath) -> Point {
        path.elements()
            .iter()
            .rev()
            .find_map(|el| match el {
                PathEl::LineTo(p) | PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => Some(*p),
                _ => None,
            })
            .expect("trimmed path has an end point")
    }

    #[test]
    fn straight_line_is_cut_at_the_length_fraction() {
        let mut line = BezPath::new();
        line.move_to((100.0, 180.0));
        line.line_to((540.0, 180.0));

        let half = trim_path_by_progress(&line, 0.5);
        let end = endpoint(&half);
        assert!((end.x - 320.0).abs() < 1e-6, "expected the midpoint, got {end:?}");
        assert!((end.y - 180.0).abs() < 1e-6, "expected no y drift, got {end:?}");

        let quarter = trim_path_by_progress(&line, 0.25);
        assert!((endpoint(&quarter).x - 210.0).abs() < 1e-6);
    }

    #[test]
    fn multi_segment_path_splits_the_straddling_segment() {
        // 3 equal 100-length segments: 50% = one full segment plus half of
        // the second; 100% (and beyond the clamp) returns the full path.
        let mut zigzag = BezPath::new();
        zigzag.move_to((0.0, 0.0));
        zigzag.line_to((100.0, 0.0));
        zigzag.line_to((100.0, 100.0));
        zigzag.line_to((200.0, 100.0));

        let half = trim_path_by_progress(&zigzag, 0.5);
        let end = endpoint(&half);
        assert!((end.x - 100.0).abs() < 1e-6 && (end.y - 50.0).abs() < 1e-6, "got {end:?}");

        let full = trim_path_by_progress(&zigzag, 1.0);
        assert_eq!(full.elements().len(), zigzag.elements().len());
        assert_eq!(trim_path_by_progress(&zigzag, 0.0).elements().len(), 0);
        assert_eq!(trimmed_path_endpoint(&zigzag, 0.0), None);
    }

    #[test]
    fn coarse_polyline_vertex_aligned_and_fractional_cuts_are_exact() {
        // 4 equal 100-unit segments forming a coarse polyline (total length 400).
        let mut poly = BezPath::new();
        poly.move_to((0.0, 0.0));
        poly.line_to((100.0, 0.0));
        poly.line_to((100.0, 100.0));
        poly.line_to((200.0, 100.0));
        poly.line_to((200.0, 200.0));

        // Vertex-aligned cuts at 0.25 and 0.50 must not overshoot onto the next
        // segment or emit trailing MoveTo elements.
        let q = trim_path_by_progress(&poly, 0.25);
        assert_eq!(q.segments().count(), 1, "0.25 should keep exactly 1 segment: {q:?}");
        assert!(!matches!(q.elements().last(), Some(PathEl::MoveTo(_))));
        let q_end = trimmed_path_endpoint(&poly, 0.25).expect("endpoint at 0.25");
        assert!((q_end - Point::new(100.0, 0.0)).hypot() < 1e-3, "got {q_end:?}");

        let h = trim_path_by_progress(&poly, 0.50);
        assert_eq!(h.segments().count(), 2, "0.50 should keep exactly 2 segments: {h:?}");
        assert!(!matches!(h.elements().last(), Some(PathEl::MoveTo(_))));
        let h_end = trimmed_path_endpoint(&poly, 0.50).expect("endpoint at 0.50");
        assert!((h_end - Point::new(100.0, 100.0)).hypot() < 1e-3, "got {h_end:?}");

        // 0.60 * 400 = 240 -> 2 full segments (200) + 40 units along segment 3.
        let s = trim_path_by_progress(&poly, 0.60);
        assert_eq!(s.segments().count(), 3, "0.60 should split segment 3: {s:?}");
        let s_end = trimmed_path_endpoint(&poly, 0.60).expect("endpoint at 0.60");
        assert!((s_end - Point::new(140.0, 100.0)).hypot() < 1e-3, "got {s_end:?}");

        // Disjoint subpaths cut right at the subpath boundary (0.50) must not
        // emit a dangling MoveTo for the second subpath.
        let mut disjoint = BezPath::new();
        disjoint.move_to((0.0, 0.0));
        disjoint.line_to((100.0, 0.0));
        disjoint.move_to((200.0, 50.0));
        disjoint.line_to((300.0, 50.0));
        let half_disjoint = trim_path_by_progress(&disjoint, 0.50);
        assert_eq!(half_disjoint.segments().count(), 1);
        assert!(!matches!(half_disjoint.elements().last(), Some(PathEl::MoveTo(_))));
    }

    #[test]
    fn cubic_is_cut_at_exact_arclength_fractions() {
        // Asymmetric cubic where parameter t != arc-length fraction.
        let cubic = CubicBez::new((0.0, 0.0), (10.0, 0.0), (290.0, 180.0), (300.0, 180.0));
        let mut curve = BezPath::new();
        curve.move_to(cubic.p0);
        curve.curve_to(cubic.p1, cubic.p2, cubic.p3);

        let total = cubic.arclen(1e-9);
        for fraction in [0.25, 0.50, 0.60] {
            let trimmed = trim_path_by_progress(&curve, fraction);
            let got_end = trimmed_path_endpoint(&curve, fraction).expect("cubic endpoint");
            let expected_t = cubic.inv_arclen(fraction * total, 1e-9);
            let expected_end = cubic.eval(expected_t);
            assert!(
                (got_end - expected_end).hypot() < 1e-3,
                "fraction {fraction}: got {got_end:?}, expected {expected_end:?}"
            );
            let trimmed_len: f64 = trimmed.segments().map(|seg| seg.arclen(1e-9)).sum();
            assert!(
                (trimmed_len - fraction * total).abs() < 1e-3,
                "fraction {fraction}: arclen {trimmed_len} vs expected {}",
                fraction * total
            );
        }
    }

    #[test]
    fn trim_path_by_range_slices_middle_and_handles_degenerate_ranges() {
        let mut line = BezPath::new();
        line.move_to((0.0, 0.0));
        line.line_to((100.0, 0.0));

        let mid = super::trim_path_by_range(&line, 0.25, 0.75);
        let seg = mid.segments().next().expect("middle slice has one segment");
        assert!((seg.start().x - 25.0).abs() < 1e-6);
        assert!((seg.end().x - 75.0).abs() < 1e-6);

        assert!(super::trim_path_by_range(&line, 0.6, 0.4).elements().is_empty());
        assert!(super::trim_path_by_range(&line, 0.5, 0.5).elements().is_empty());
        assert_eq!(
            super::trim_path_by_range(&line, 0.0, 1.0).elements().len(),
            line.elements().len()
        );

        // Multi-segment path: [0.25, 0.75] of 4x100 = [100, 300] -> exactly 2 segments.
        let mut poly = BezPath::new();
        poly.move_to((0.0, 0.0));
        poly.line_to((100.0, 0.0));
        poly.line_to((100.0, 100.0));
        poly.line_to((200.0, 100.0));
        poly.line_to((200.0, 200.0));
        let middle = super::trim_path_by_range(&poly, 0.25, 0.75);
        let len: f64 = middle.segments().map(|s| s.arclen(1e-9)).sum();
        assert!((len - 200.0).abs() < 1e-3, "expected length 200, got {len}");
    }

    #[test]
    fn point_and_tangent_at_distance_matches_line_and_cubic() {
        let mut line = BezPath::new();
        line.move_to((0.0, 0.0));
        line.line_to((60.0, 80.0)); // length 100, unit tangent (0.6, 0.8)
        let table = super::PathArclenTable::from_path(&line);
        let (pt, tan) = table.point_and_tangent_at_distance(50.0).expect("midpoint");
        assert!((pt.x - 30.0).abs() < 1e-4 && (pt.y - 40.0).abs() < 1e-4);
        assert!((tan.x - 0.6).abs() < 1e-4 && (tan.y - 0.8).abs() < 1e-4);
        assert!(!table.is_closed_loop());

        // Closed circle loop
        use kurbo::Shape;
        let circle = kurbo::Circle::new((0.0, 0.0), 100.0).to_path(0.01);
        let ctable = super::PathArclenTable::from_path(&circle);
        assert!(ctable.is_closed_loop());
        let (p0, t0) = ctable.point_and_tangent_at_distance(0.0).expect("start");
        assert!((p0.to_vec2().hypot() - 100.0).abs() < 0.2);
        assert!((t0.hypot() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn trim_range_ignores_non_finite_bounds() {
        let mut line = BezPath::new();
        line.move_to((0.0, 0.0));
        line.line_to((100.0, 0.0));
        let table = super::PathArclenTable::from_path(&line);
        assert!(table.trim_range(f64::NAN, 1.0).is_empty());
        assert!(table.trim_range(0.0, f64::NAN).is_empty());
        assert!(table.trim_range(f64::INFINITY, 1.0).is_empty());
    }
}
