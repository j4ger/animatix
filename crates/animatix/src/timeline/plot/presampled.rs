//! Pre-sampled parametric `PlotCurve` cache, content-addressed sibling sharing,
//! and O(log N) domain slicing with `Arc<BezPath>` slice memoization.
//!
//! When a parametric curve's `func` depends only on its parameter `s` and
//! time-invariant values (constants, pure helper functions/closures, or baked
//! `evolve` `pub state` signals), we adaptively sample `(s_i, pt_i)` once over
//! `[domain_start, domain_end]` and slice `[d_start, d_end]` on each frame in
//! O(log N) with linear endpoint interpolation so the trail tip aligns with `t`
//! even under non-uniform speed.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use smallvec::SmallVec;

use crate::ast::{Expr, UnaryOp};
use crate::renderer::types::VelloPath;
use crate::timeline::Value;
use crate::timeline::compiler::HirTy;
use crate::timeline::env::Environment;
use crate::timeline::evolve::{BakedSeries, BakedTrackState};
use crate::timeline::vm::CompiledProgram;

use super::vm_compile::{append_program_fingerprint, compile_plot_program_1};

use super::adaptive::{CurvePathBuilder, PlotScreenTransform, PointSink, base_subdivision_depth};
use super::procedural::{ProceduralPlot, make_curve_vello_path};
use super::{PlotFuncRef, eval_vec2};

const PRESAMPLED_SIBLING_CACHE_CAP: usize = 32;

type SliceMemoSlot = Option<((u64, u64), Arc<kurbo::BezPath>)>;

/// Shared sample buffer and 2-slot slice `BezPath` memo shared across sibling curves
/// (e.g. core + glow pendulum trails over identical `func` and coordinate frames).
#[derive(Debug)]
pub struct PreSampledSamples {
    /// Ordered `(s_i, screen_point)` samples. NaN coordinates mark curve breaks.
    pub points: Vec<(f64, kurbo::Point)>,
    slice_memo: Mutex<[SliceMemoSlot; 2]>,
    slice_cursor: AtomicUsize,
}

impl PreSampledSamples {
    /// Wrap a pre-sampled `(s_i, screen_point)` vector with an empty slice memo.
    pub fn new(points: Vec<(f64, kurbo::Point)>) -> Self {
        Self {
            points,
            slice_memo: Mutex::new([None, None]),
            slice_cursor: AtomicUsize::new(0),
        }
    }

    fn lookup_slice(&self, key: (u64, u64)) -> Option<Arc<kurbo::BezPath>> {
        let guard = self.slice_memo.lock().ok()?;
        for slot in guard.iter().flatten() {
            if slot.0 == key {
                return Some(Arc::clone(&slot.1));
            }
        }
        None
    }

    fn store_slice(&self, key: (u64, u64), path: &Arc<kurbo::BezPath>) {
        if let Ok(mut guard) = self.slice_memo.lock() {
            for slot in guard.iter_mut() {
                if let Some((existing_key, existing_path)) = slot
                    && *existing_key == key
                {
                    *existing_path = Arc::clone(path);
                    return;
                }
            }
            let idx = self.slice_cursor.fetch_add(1, Ordering::Relaxed) & 1;
            guard[idx] = Some((key, Arc::clone(path)));
        }
    }
}

/// Pre-sampled screen-space points paired with strictly non-decreasing parameter values `s_i`.
#[derive(Clone, Debug)]
pub struct PreSampledParametricCurve {
    /// Start of the pre-sampled parameter domain.
    pub domain_start: f64,
    /// End of the pre-sampled parameter domain.
    pub domain_end: f64,
    /// Shared sample buffer and recent-slice `BezPath` memo.
    pub samples: Arc<PreSampledSamples>,
}

impl PreSampledParametricCurve {
    /// Whether this pre-sampled curve covers the requested slice `[d_start, d_end]`.
    pub fn covers(&self, d_start: f64, d_end: f64) -> bool {
        d_start >= self.domain_start - 1e-12 && d_end <= self.domain_end + 1e-12
    }

    /// Interpolate the screen-space point at parameter `target_s` in O(log N).
    pub fn interpolate_at(&self, target_s: f64) -> kurbo::Point {
        let pts = &self.samples.points;
        let len = pts.len();
        if len == 0 {
            return kurbo::Point::new(f64::NAN, f64::NAN);
        }
        let idx = pts.partition_point(|(s, _)| *s < target_s);
        if idx == 0 {
            return pts[0].1;
        }
        if idx >= len {
            return pts[len - 1].1;
        }
        let (s1, p1) = pts[idx];
        if (s1 - target_s).abs() <= 1e-12 {
            return p1;
        }
        let (s0, p0) = pts[idx - 1];
        if p0.x.is_nan() || p0.y.is_nan() || p1.x.is_nan() || p1.y.is_nan() {
            return kurbo::Point::new(f64::NAN, f64::NAN);
        }
        let denom = s1 - s0;
        if denom <= 1e-15 {
            return p1;
        }
        let alpha = ((target_s - s0) / denom).clamp(0.0, 1.0);
        kurbo::Point::new(p0.x + (p1.x - p0.x) * alpha, p0.y + (p1.y - p0.y) * alpha)
    }

    /// Slice `[d_start, d_end]` into a stroked `VelloPath` in O(log N + K),
    /// reusing the shared `Arc<BezPath>` when a sibling curve already sliced
    /// the exact same window on this frame.
    pub fn slice_to_paths(
        &self,
        d_start: f64,
        d_end: f64,
        stroke_width: f32,
        stroke_color: [f32; 4],
    ) -> Vec<VelloPath> {
        let pts = &self.samples.points;
        if !d_start.is_finite() || !d_end.is_finite() || d_end <= d_start || pts.is_empty() {
            return Vec::new();
        }
        let lo = d_start.max(self.domain_start);
        let hi = d_end.min(self.domain_end);
        if hi <= lo {
            return Vec::new();
        }

        let slice_key = (lo.to_bits(), hi.to_bits());
        if let Some(cached_path) = self.samples.lookup_slice(slice_key) {
            if cached_path.elements().is_empty() {
                return Vec::new();
            }
            return vec![make_curve_vello_path(
                cached_path,
                stroke_width,
                stroke_color,
            )];
        }

        let mut builder = CurvePathBuilder::new();
        builder.push(self.interpolate_at(lo));

        let first_inside = pts.partition_point(|(s, _)| *s <= lo);
        let last_inside = pts.partition_point(|(s, _)| *s < hi);
        for &(_, pt) in &pts[first_inside..last_inside] {
            builder.push(pt);
        }

        builder.push(self.interpolate_at(hi));

        let shared_path = Arc::new(builder.path);
        self.samples.store_slice(slice_key, &shared_path);
        if shared_path.elements().is_empty() {
            return Vec::new();
        }
        vec![make_curve_vello_path(
            shared_path,
            stroke_width,
            stroke_color,
        )]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PreSampledCacheKey {
    plan_fingerprint: Vec<u64>,
    domain_bits: [u64; 2],
    x_domain_bits: [u64; 2],
    y_domain_bits: [u64; 2],
    size_bits: [u64; 2],
    padding_bits: [u64; 4],
    resolution: usize,
    max_depth: usize,
    tolerance_bits: u64,
}

struct PreSampledCacheEntry {
    stamp: u64,
    key: PreSampledCacheKey,
    samples: Arc<PreSampledSamples>,
    /// Keep referenced `BakedSeries` backing `Arc<[f64]>` buffers alive while cached
    /// so pointer-based `content_identity()` keys can never suffer ABA reuse.
    _pinned_series: Vec<Arc<BakedSeries>>,
}

static PRESAMPLED_CACHE: OnceLock<Mutex<Vec<PreSampledCacheEntry>>> = OnceLock::new();
static PRESAMPLED_STAMP: AtomicU64 = AtomicU64::new(1);

fn presampled_cache() -> &'static Mutex<Vec<PreSampledCacheEntry>> {
    PRESAMPLED_CACHE.get_or_init(|| Mutex::new(Vec::with_capacity(PRESAMPLED_SIBLING_CACHE_CAP)))
}

fn build_cache_key(
    plot: &ProceduralPlot,
    program: &CompiledProgram,
    domain_start: f64,
    domain_end: f64,
) -> (PreSampledCacheKey, Vec<Arc<BakedSeries>>) {
    let mut plan_fingerprint = Vec::with_capacity(64);
    let mut pinned = Vec::new();
    append_program_fingerprint(program, &mut plan_fingerprint, &mut pinned);
    let key = PreSampledCacheKey {
        plan_fingerprint,
        domain_bits: [domain_start.to_bits(), domain_end.to_bits()],
        x_domain_bits: plot.p_x_domain.map(f64::to_bits),
        y_domain_bits: plot.p_y_domain.map(f64::to_bits),
        size_bits: plot.p_size.map(f64::to_bits),
        padding_bits: plot.padding.map(f64::to_bits),
        resolution: plot.resolution,
        max_depth: plot.max_depth,
        tolerance_bits: plot.tolerance.to_bits(),
    };
    (key, pinned)
}

fn lookup_cached_samples(key: &PreSampledCacheKey) -> Option<Arc<PreSampledSamples>> {
    let mut guard = presampled_cache().lock().ok()?;
    let entry = guard.iter_mut().find(|e| e.key == *key)?;
    entry.stamp = PRESAMPLED_STAMP.fetch_add(1, Ordering::Relaxed);
    Some(Arc::clone(&entry.samples))
}

fn store_cached_samples(
    key: PreSampledCacheKey,
    samples: &Arc<PreSampledSamples>,
    pinned_series: Vec<Arc<BakedSeries>>,
) {
    let Ok(mut guard) = presampled_cache().lock() else {
        return;
    };
    let stamp = PRESAMPLED_STAMP.fetch_add(1, Ordering::Relaxed);
    if let Some(existing) = guard.iter_mut().find(|e| e.key == key) {
        existing.stamp = stamp;
        existing.samples = Arc::clone(samples);
        existing._pinned_series = pinned_series;
        return;
    }
    if guard.len() >= PRESAMPLED_SIBLING_CACHE_CAP
        && let Some((oldest_idx, _)) = guard.iter().enumerate().min_by_key(|(_, e)| e.stamp)
    {
        guard.swap_remove(oldest_idx);
    }
    guard.push(PreSampledCacheEntry {
        stamp,
        key,
        samples: Arc::clone(samples),
        _pinned_series: pinned_series,
    });
}

/// Adaptively pre-sample a frame-invariant parametric curve across `[domain_start, domain_end]`.
pub fn build_presampled_parametric_curve(
    plot: &ProceduralPlot,
    env: &Environment,
    domain_start: f64,
    domain_end: f64,
) -> PreSampledParametricCurve {
    if !domain_start.is_finite() || !domain_end.is_finite() || domain_end <= domain_start {
        return PreSampledParametricCurve {
            domain_start,
            domain_end,
            samples: Arc::new(PreSampledSamples::new(Vec::new())),
        };
    }

    let arg_name = plot.func_args.first().map(String::as_str).unwrap_or("s");
    let transform =
        PlotScreenTransform::new(&plot.p_x_domain, &plot.p_y_domain, &plot.p_size, &plot.padding);
    let min_depth = base_subdivision_depth(plot.resolution, plot.max_depth);

    // Only clone `env` when custom static plot `params` need unshadowed injection.
    let owned_param_env;
    let compile_env = if plot.params.iter().any(|(name, _)| env.get(name).is_none()) {
        let mut cloned = env.clone();
        for (name, val) in &plot.params {
            if cloned.get(name).is_none() {
                cloned.set(name, Value::Num(*val));
            }
        }
        owned_param_env = cloned;
        &owned_param_env
    } else {
        env
    };

    if let Some(program) = compile_plot_program_1(
        &plot.func_body,
        arg_name,
        HirTy::Vec2,
        compile_env,
        Some(&plot.extra_captures),
    ) {
        let (cache_key, pinned_series) = build_cache_key(plot, &program, domain_start, domain_end);
        if let Some(shared) = lookup_cached_samples(&cache_key) {
            return PreSampledParametricCurve {
                domain_start,
                domain_end,
                samples: shared,
            };
        }

        let mut scratch = SmallVec::<[f64; 32]>::new();
        let mut eval = |s: f64| program.eval_vec2_2(s, 0.0, &mut scratch);
        let points = run_adaptive_presample(
            plot,
            domain_start,
            domain_end,
            min_depth,
            &transform,
            &mut eval,
        );
        let shared = Arc::new(PreSampledSamples::new(points));
        store_cached_samples(cache_key, &shared, pinned_series);
        return PreSampledParametricCurve {
            domain_start,
            domain_end,
            samples: shared,
        };
    }

    let func_ref = PlotFuncRef::Declaration(&plot.func_args, &plot.func_body, &plot.extra_captures);
    let mut local_env = compile_env.clone();
    let mut from_cache = HashMap::<u64, Value>::new();
    let mut to_cache = HashMap::<u64, Value>::new();
    let mut eval =
        |s: f64| eval_vec2(&func_ref, &mut local_env, arg_name, s, &mut from_cache, &mut to_cache);
    let points =
        run_adaptive_presample(plot, domain_start, domain_end, min_depth, &transform, &mut eval);

    PreSampledParametricCurve {
        domain_start,
        domain_end,
        samples: Arc::new(PreSampledSamples::new(points)),
    }
}

fn run_adaptive_presample<F: FnMut(f64) -> [f64; 2]>(
    plot: &ProceduralPlot,
    domain_start: f64,
    domain_end: f64,
    min_depth: usize,
    transform: &PlotScreenTransform,
    eval: &mut F,
) -> Vec<(f64, kurbo::Point)> {
    let [x0, y0] = eval(domain_start);
    let [x1, y1] = eval(domain_end);
    let p0 = transform.map_point(x0, y0);
    let p1 = transform.map_point(x1, y1);

    let mut samples = Vec::with_capacity(plot.resolution.max(16) + 2);
    samples.push((domain_start, p0));

    sample_recursive_parametric_with_param(
        domain_start,
        domain_end,
        p0,
        p1,
        0,
        plot.max_depth,
        min_depth,
        plot.tolerance,
        transform,
        &mut samples,
        eval,
    );
    samples
}

#[allow(clippy::too_many_arguments)]
fn sample_recursive_parametric_with_param<F: FnMut(f64) -> [f64; 2]>(
    min_t: f64,
    max_t: f64,
    p0: kurbo::Point,
    p1: kurbo::Point,
    depth: usize,
    max_depth: usize,
    min_depth: usize,
    tolerance: f64,
    transform: &PlotScreenTransform,
    samples: &mut Vec<(f64, kurbo::Point)>,
    eval: &mut F,
) {
    let dist_sq_jump = (p1.x - p0.x).powi(2) + (p1.y - p0.y).powi(2);
    if dist_sq_jump > transform.jump_dist_sq {
        let mid_t = (min_t + max_t) * 0.5;
        samples.push((mid_t, kurbo::Point::new(f64::NAN, f64::NAN)));
        samples.push((max_t, p1));
        return;
    }

    if depth >= max_depth {
        samples.push((max_t, p1));
        return;
    }

    let mid_t = (min_t + max_t) * 0.5;
    let [math_x, math_y] = eval(mid_t);
    if math_x.is_nan() || math_y.is_nan() {
        samples.push((mid_t, kurbo::Point::new(f64::NAN, f64::NAN)));
        samples.push((max_t, p1));
        return;
    }

    let p_mid = transform.map_point(math_x, math_y);
    let expected_mid_x = (p0.x + p1.x) * 0.5;
    let expected_mid_y = (p0.y + p1.y) * 0.5;
    let dist_sq = (p_mid.x - expected_mid_x).powi(2) + (p_mid.y - expected_mid_y).powi(2);

    if dist_sq > tolerance || depth < min_depth || p_mid.x.is_nan() || p_mid.y.is_nan() {
        sample_recursive_parametric_with_param(
            min_t,
            mid_t,
            p0,
            p_mid,
            depth + 1,
            max_depth,
            min_depth,
            tolerance,
            transform,
            samples,
            eval,
        );
        sample_recursive_parametric_with_param(
            mid_t,
            max_t,
            p_mid,
            p1,
            depth + 1,
            max_depth,
            min_depth,
            tolerance,
            transform,
            samples,
            eval,
        );
    } else {
        samples.push((max_t, p1));
    }
}

/// Returns `true` if `expr` reads a frame-varying variable (such as `t` or a
/// `frame_written_vars` binding). Calling an `evolve` `pub state` signal as
/// `state_var(s)` is time-invariant (depends only on its argument `s`), so only
/// its argument expressions are inspected.
pub fn expr_reads_frame_var(
    expr: &Expr,
    func_args: &[String],
    frame_written_vars: &HashSet<String>,
    baked_signals: Option<&HashMap<String, BakedTrackState>>,
) -> bool {
    let is_frame_name = |name: &str| {
        !func_args.iter().any(|arg| arg == name)
            && (name == "t"
                || name == crate::timeline::env::FRAME_TIME_IDENT
                || frame_written_vars.contains(name))
    };
    let recur =
        |child: &Expr| expr_reads_frame_var(child, func_args, frame_written_vars, baked_signals);

    match expr {
        Expr::Ident(id) => {
            is_frame_name(id)
                || (!func_args.iter().any(|arg| arg == id)
                    && baked_signals.is_some_and(|m| m.contains_key(id)))
        },
        Expr::Path(parts) => {
            if let Some((field, actor)) = parts.split_last()
                && !actor.is_empty()
                && actor[0] != "scene"
                && crate::timeline::ActorPoint::named(field).is_some()
            {
                return true;
            }
            let joined = parts.join(".");
            is_frame_name(&joined)
                || parts.first().is_some_and(|root| {
                    !func_args.iter().any(|arg| arg == root)
                        && (is_frame_name(root)
                            || baked_signals.is_some_and(|m| m.contains_key(root)))
                })
        },
        Expr::QualifiedPath(parts) => {
            let joined = parts.join("::");
            is_frame_name(&joined)
                || (!func_args.iter().any(|arg| arg == &joined)
                    && baked_signals.is_some_and(|m| m.contains_key(&joined)))
        },
        Expr::Field(base, field) => {
            crate::timeline::ActorPoint::named(field).is_some() || recur(base)
        },
        Expr::Tuple(items) | Expr::List(items) => items.iter().any(recur),
        Expr::Unary(op, inner) => *op == UnaryOp::Ref || recur(inner),
        Expr::Binary(left, _, right) => recur(left) || recur(right),
        Expr::Conditional(cond, then_expr, else_expr) => {
            recur(cond) || recur(then_expr) || recur(else_expr)
        },
        Expr::Call(callee, args) => {
            let callee_reads = match callee.as_ref() {
                Expr::Ident(name) => {
                    let callee_is_baked = baked_signals.is_some_and(|m| m.contains_key(name));
                    !callee_is_baked && is_frame_name(name)
                },
                Expr::Field(receiver, _) => recur(receiver),
                other => recur(other),
            };
            callee_reads || args.iter().any(|arg| recur(&arg.value))
        },
        Expr::Index(container, index) => recur(container) || recur(index),
        Expr::Closure(params, body) => {
            let mut shadowed = func_args.to_vec();
            shadowed.extend(params.iter().cloned());
            expr_reads_frame_var(body, &shadowed, frame_written_vars, baked_signals)
        },
        Expr::LetChain(bindings, tail) => {
            let mut shadowed = func_args.to_vec();
            for (name, val) in bindings {
                if expr_reads_frame_var(val, &shadowed, frame_written_vars, baked_signals) {
                    return true;
                }
                shadowed.push(name.clone());
            }
            expr_reads_frame_var(tail, &shadowed, frame_written_vars, baked_signals)
        },
        Expr::Match(scrutinee, arms) => recur(scrutinee) || arms.iter().any(|(_, arm)| recur(arm)),
        Expr::Construct(_, props) => props.iter().any(|prop| recur(&prop.value)),
        Expr::Num(_)
        | Expr::Percent(_)
        | Expr::Angle(_)
        | Expr::Str(_)
        | Expr::Color(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::Duration(_)
        | Expr::Unit
        | Expr::Timeline(_)
        | Expr::Sequence(_)
        | Expr::Stagger { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Stmt;
    use crate::test_support::parse;
    use crate::timeline::builtins::standard_environment;
    use crate::timeline::env::CapturedEnv;
    use crate::timeline::evolve::{BakedData, BakedSeries};
    use crate::timeline::plot::{PlotCurveKind, ProceduralPlotKind};

    fn make_test_plot(body_src: &str, stroke_width: f32, stroke_color: [f32; 4]) -> ProceduralPlot {
        let stmts = parse(&format!("let __b = {body_src}\n"));
        let Some(Stmt::LetDecl { value, .. }) = stmts.into_iter().next() else {
            panic!("expected LetDecl");
        };
        ProceduralPlot {
            plot_type: ProceduralPlotKind::Curve(PlotCurveKind::Parametric),
            kind: PlotCurveKind::Parametric,
            func_args: vec!["s".to_string()],
            func_body: value,
            actor_label: "trail".to_string(),
            param_names: Vec::new(),
            p_x_domain: [-2.0, 2.0],
            p_y_domain: [-2.0, 2.0],
            p_size: [200.0, 200.0],
            padding: [0.0; 4],
            t_domain: [0.0, 2.0],
            has_authored_t_domain: true,
            has_authored_stroke: false,
            tolerance: 0.25,
            max_depth: 10,
            resolution: 64,
            density: 16,
            levels: Vec::new(),
            stroke_width,
            stroke_color,
            fill_color: [0.0; 4],
            params: Vec::new(),
            extra_captures: CapturedEnv::default(),
        }
    }

    #[test]
    fn slice_interpolates_endpoints_accurately_under_non_uniform_speed() {
        let n = 400;
        let samples: Vec<(f64, kurbo::Point)> = (0..=n)
            .map(|i| {
                let s = 4.0 * (i as f64) / (n as f64);
                (s, kurbo::Point::new(s * s * 10.0, 50.0))
            })
            .collect();
        let curve = PreSampledParametricCurve {
            domain_start: 0.0,
            domain_end: 4.0,
            samples: Arc::new(PreSampledSamples::new(samples)),
        };

        let paths = curve.slice_to_paths(0.75, 2.345, 2.0, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(paths.len(), 1);
        let elems = paths[0].path.elements();
        assert!(elems.len() >= 2);
        let kurbo::PathEl::MoveTo(start_pt) = elems[0] else {
            panic!("expected MoveTo");
        };
        let kurbo::PathEl::LineTo(end_pt) = elems[elems.len() - 1] else {
            panic!("expected LineTo");
        };
        assert!((start_pt.x - 0.75 * 0.75 * 10.0).abs() < 1e-2);
        assert!((end_pt.x - 2.345 * 2.345 * 10.0).abs() < 1e-2);
    }

    #[test]
    fn slice_returns_empty_for_zero_width_or_inverted_domain() {
        let curve = PreSampledParametricCurve {
            domain_start: 0.0,
            domain_end: 2.0,
            samples: Arc::new(PreSampledSamples::new(vec![
                (0.0, kurbo::Point::new(0.0, 0.0)),
                (2.0, kurbo::Point::new(100.0, 0.0)),
            ])),
        };
        assert!(curve.slice_to_paths(0.0, 0.0, 2.0, [1.0; 4]).is_empty());
        assert!(curve.slice_to_paths(1.5, 1.0, 2.0, [1.0; 4]).is_empty());
    }

    #[test]
    fn sibling_curves_share_presampled_buffer_and_slice_bez_path_without_signal_collisions() {
        let mut env = standard_environment();
        let mut signals = HashMap::new();
        signals.insert(
            "th".to_string(),
            BakedTrackState::Baked(BakedSeries {
                start_s: 0.0,
                end_s: 2.0,
                sample_rate_hz: 4.0,
                data: BakedData::Number(Arc::from([
                    0.0_f64, 0.4, 0.9, 1.3, 1.6, 1.4, 1.0, 0.5, 0.1,
                ])),
            }),
        );
        env.baked_signals = Some(Arc::new(signals));

        let fn_stmts =
            parse("fn bob_tip(s) {\n    let a = th(s)\n    return (sin(a), -cos(a))\n}\n");
        let (name, params, return_type, body) =
            crate::timeline::fn_eval::collect_user_fns(&fn_stmts)
                .into_iter()
                .next()
                .expect("expected user fn");
        env.set(
            &name,
            Value::UserFn {
                name: name.clone(),
                params: Arc::new(params),
                return_type,
                body: Arc::new(body),
                function_context: None,
                definition_path: None,
                component_scope: None,
            },
        );

        let glow_plot = make_test_plot("bob_tip(s)", 10.0, [0.2, 0.8, 1.0, 0.25]);
        let core_plot = make_test_plot("bob_tip(s)", 2.5, [0.2, 0.8, 1.0, 1.0]);

        let glow_curve = build_presampled_parametric_curve(&glow_plot, &env, 0.0, 2.0);
        let core_curve = build_presampled_parametric_curve(&core_plot, &env, 0.0, 2.0);
        assert!(
            Arc::ptr_eq(&glow_curve.samples, &core_curve.samples),
            "sibling curves over identical func + BakedSeries must share Arc<PreSampledSamples>"
        );

        let glow_slice = glow_curve.slice_to_paths(0.25, 1.65, 10.0, [0.2, 0.8, 1.0, 0.25]);
        let core_slice = core_curve.slice_to_paths(0.25, 1.65, 2.5, [0.2, 0.8, 1.0, 1.0]);
        assert_eq!(glow_slice.len(), 1);
        assert_eq!(core_slice.len(), 1);
        assert!(
            Arc::ptr_eq(&glow_slice[0].path, &core_slice[0].path),
            "slicing identical [d_start, d_end] window must reuse memoized Arc<BezPath>"
        );
        assert_ne!(glow_slice[0].stroke, core_slice[0].stroke);

        let mut env_b = env.clone();
        let mut signals_b = HashMap::new();
        signals_b.insert(
            "th".to_string(),
            BakedTrackState::Baked(BakedSeries {
                start_s: 0.0,
                end_s: 2.0,
                sample_rate_hz: 4.0,
                data: BakedData::Number(Arc::from([
                    1.5_f64, 1.2, 0.8, 0.3, -0.2, -0.6, -0.9, -1.1, -1.2,
                ])),
            }),
        );
        env_b.baked_signals = Some(Arc::new(signals_b));
        let other_curve = build_presampled_parametric_curve(&core_plot, &env_b, 0.0, 2.0);
        assert!(
            !Arc::ptr_eq(&core_curve.samples, &other_curve.samples),
            "different BakedSeries data must never collide in presampled cache"
        );
    }
}
