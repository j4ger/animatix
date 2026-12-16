//! Path trimming by normalized progress for stroke animations.
//!
//! Given a `BezPath` and a `progress` value in `[0, 1]`, produces a new
//! `BezPath` containing only the leading fraction of the path's **arc
//! length**. A segment that straddles the cut point is split at the exact
//! arc-length fraction (`ParamCurveArclen::inv_arclen` + `subsegment` for
//! quads/cubics, exact linear interpolation for lines), so straight strokes
//! and curved strokes draw smoothly to the exact target arc length.

use kurbo::{BezPath, ParamCurve, ParamCurveArclen, PathSeg, Point};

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

/// The leading `target_arclen` slice of one segment, as a segment.
fn cut_segment_by_arclen(seg: &PathSeg, target_arclen: f64, seg_len: f64) -> PathSeg {
    match seg {
        PathSeg::Line(l) => {
            let t = (target_arclen / seg_len).clamp(0.0, 1.0);
            PathSeg::Line(kurbo::Line::new(l.p0, l.p0.lerp(l.p1, t)))
        },
        PathSeg::Quad(q) => {
            let t = q.inv_arclen(target_arclen, ARCLEN_ACCURACY).clamp(0.0, 1.0);
            PathSeg::Quad(q.subsegment(0.0..t))
        },
        PathSeg::Cubic(c) => {
            let t = c.inv_arclen(target_arclen, ARCLEN_ACCURACY).clamp(0.0, 1.0);
            PathSeg::Cubic(c.subsegment(0.0..t))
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
    if progress <= 0.0 {
        return BezPath::new();
    }
    if progress >= 1.0 {
        return path.clone();
    }

    let segments: Vec<PathSeg> = path.segments().collect();
    if segments.is_empty() {
        return path.clone();
    }

    let lengths: Vec<f64> = segments.iter().map(segment_arclen).collect();
    let total: f64 = lengths.iter().sum();
    if total <= 0.0 {
        // Zero-length geometry (a dot) cannot be meaningfully partial.
        return path.clone();
    }
    let target = progress * total;
    let boundary_eps = (total * 1e-9).max(1e-9);

    let mut result = BezPath::new();
    let mut consumed = 0.0;
    let mut last_end: Option<Point> = None;
    for (seg, &len) in segments.iter().zip(&lengths) {
        let remaining = target - consumed;
        if remaining <= boundary_eps {
            break;
        }
        if len <= 0.0 {
            continue;
        }
        let need_move = last_end.is_none_or(|p| p != seg.start());
        if remaining + boundary_eps >= len {
            push_segment(&mut result, seg, need_move);
            consumed += len;
            last_end = Some(seg.end());
        } else {
            let cut = cut_segment_by_arclen(seg, remaining, len);
            push_segment(&mut result, &cut, need_move);
            break;
        }
    }
    result
}

/// Return the terminal point of `path` after trimming to `progress` in `[0, 1]`.
///
/// Returns `None` when `progress <= 0.0` or the trimmed path has no drawable segments.
pub fn trimmed_path_endpoint(path: &BezPath, progress: f64) -> Option<Point> {
    let trimmed = trim_path_by_progress(path, progress);
    trimmed.segments().last().map(|seg| seg.end())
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
}
