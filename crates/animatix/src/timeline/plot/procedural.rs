//! Procedural plot data model and per-frame sampling.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use super::adaptive::{
    AdaptiveEvalContext, AdaptiveSampleConfig, CurvePathBuilder, PlotScreenTransform, PointSink,
    base_subdivision_depth, math_to_screen_padded, sample_recursive_cartesian,
    sample_recursive_cartesian_impl, sample_recursive_parametric, sample_recursive_parametric_impl,
    sample_recursive_polar, sample_recursive_polar_impl,
};
use super::{
    CapturedEnv, Environment, FuncBlendMode, FuncSource, FuncTransition, PlotCurveKind,
    PlotFuncRef, blend_depth, eval_scalar, eval_vec2,
};
use crate::primitives::RenderCommand;
use crate::renderer::types::VelloPath;
use crate::timeline::modifier_runtime::ir::numeric_closure::{
    FastScalarPlan, FastVec2Plan, compile_fast_scalar_plan_1, compile_fast_vec2_plan_1,
};
use crate::timeline::modifier_runtime::ir::{
    CompiledExpr, FastScalarExpr, compile_fast_scalar_with_env, compile_fast_vec2_with_env,
    fast_scalar_intrinsics_are_standard, resolve_slot_values,
};
use crate::timeline::{EntityId, Value};

const STATIC_HEATMAP_CACHE_CAP: usize = 32;

thread_local! {
    static PENDING_HEATMAP_RASTER: RefCell<Option<(EntityId, Vec<RenderCommand>)>> =
        const { RefCell::new(None) };
}

/// Stash raster commands computed for a `Heatmap` actor during `evaluate_node_vector_paths`
/// for immediate consumption by `evaluate_plot` on the same thread.
pub(crate) fn stash_pending_heatmap_raster(id: EntityId, commands: Vec<RenderCommand>) {
    PENDING_HEATMAP_RASTER.with(|slot| {
        *slot.borrow_mut() = Some((id, commands));
    });
}

/// Take stashed raster commands for `id` if present.
pub(crate) fn take_pending_heatmap_raster(id: EntityId) -> Option<Vec<RenderCommand>> {
    PENDING_HEATMAP_RASTER.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.as_ref().is_some_and(|(stored_id, _)| *stored_id == id) {
            guard.take().map(|(_, cmds)| cmds)
        } else {
            None
        }
    })
}

/// Cache key for frame-invariant `Heatmap` raster buffers during presentation rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StaticHeatmapRasterKey {
    pub instance_id: u64,
    pub shape_epoch: u64,
    pub node_id: EntityId,
    pub fill_color_bits: [u32; 4],
}

struct StaticHeatmapCacheEntry {
    stamp: u64,
    key: StaticHeatmapRasterKey,
    commands: Vec<RenderCommand>,
}

static STATIC_HEATMAP_CACHE: OnceLock<Mutex<Vec<StaticHeatmapCacheEntry>>> = OnceLock::new();
static STATIC_HEATMAP_STAMP: AtomicU64 = AtomicU64::new(1);

pub(crate) fn get_or_build_static_heatmap_raster(
    key: StaticHeatmapRasterKey,
    build: impl FnOnce() -> Vec<RenderCommand>,
) -> Vec<RenderCommand> {
    let cache = STATIC_HEATMAP_CACHE
        .get_or_init(|| Mutex::new(Vec::with_capacity(STATIC_HEATMAP_CACHE_CAP)));
    if let Ok(mut guard) = cache.lock()
        && let Some(entry) = guard.iter_mut().find(|e| e.key == key)
    {
        entry.stamp = STATIC_HEATMAP_STAMP.fetch_add(1, Ordering::Relaxed);
        return entry.commands.clone();
    }
    let commands = build();
    if let Ok(mut guard) = cache.lock() {
        let stamp = STATIC_HEATMAP_STAMP.fetch_add(1, Ordering::Relaxed);
        if let Some(existing) = guard.iter_mut().find(|e| e.key == key) {
            existing.stamp = stamp;
            existing.commands = commands.clone();
        } else {
            if guard.len() >= STATIC_HEATMAP_CACHE_CAP
                && let Some((idx, _)) = guard.iter().enumerate().min_by_key(|(_, e)| e.stamp)
            {
                guard.swap_remove(idx);
            }
            guard.push(StaticHeatmapCacheEntry {
                stamp,
                key,
                commands: commands.clone(),
            });
        }
    }
    commands
}

/// Pre-compiled fast plot expression kind.
#[derive(Clone, Debug)]
pub enum FastExprKind {
    Scalar(FastScalarExpr),
    Vec2(FastScalarExpr, FastScalarExpr),
}

/// A cached fast plot program, holding the fast expression tree and the slot names
/// for environment variable lookups.
#[derive(Clone, Debug)]
pub struct FastPlotProgram {
    pub expr: FastExprKind,
    pub slot_names: Vec<String>,
}

pub fn compile_fast_plot_program(
    body: &CompiledExpr,
    leaf_arg: &str,
    kind: PlotCurveKind,
    env: &Environment,
) -> Option<FastPlotProgram> {
    let mut slot_names_raw = Vec::with_capacity(8);
    let expr = if kind == PlotCurveKind::Parametric {
        compile_fast_vec2_with_env(body, leaf_arg, &mut slot_names_raw, env)
            .map(|(x, y)| FastExprKind::Vec2(x, y))?
    } else {
        compile_fast_scalar_with_env(body, leaf_arg, &mut slot_names_raw, env)
            .map(FastExprKind::Scalar)?
    };
    Some(FastPlotProgram {
        expr,
        slot_names: slot_names_raw.into_iter().map(str::to_string).collect(),
    })
}

/// Discriminant for the procedural plot generator represented by
/// [`ProceduralPlot`]. Existing `PlotCurve` kinds remain on the curve variant
/// so sampling can reuse the adaptive curve code unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ProceduralPlotKind {
    /// `PlotCurve` with its existing sampling strategy.
    Curve(PlotCurveKind),
    /// Grid-sampled vector field.
    VectorField,
    /// Scalar field rendered as colored cells.
    Heatmap,
    /// Multiple level-set curves for a scalar field.
    ContourSet,
}

impl Default for ProceduralPlotKind {
    fn default() -> Self {
        Self::Curve(PlotCurveKind::Cartesian)
    }
}

/// All parameters needed to re-sample a plot curve at frame time.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ProceduralPlot {
    /// Which procedural renderer this plot uses.
    #[cfg_attr(feature = "serde", serde(default))]
    pub plot_type: ProceduralPlotKind,
    pub kind: PlotCurveKind,
    pub func_args: Vec<String>,
    pub func_body: CompiledExpr,
    /// Label of the actor that owns this procedural plot.
    pub actor_label: String,
    /// Declared parameter names (e.g. ["freq", "amp"]) for actor-local injection.
    pub param_names: Vec<String>,
    pub p_x_domain: [f64; 2],
    pub p_y_domain: [f64; 2],
    pub p_size: [f64; 2],
    /// Parent graph padding `[left, right, top, bottom]` in pixels.
    pub padding: [f64; 4],
    pub t_domain: [f64; 2],
    /// True when the declaration explicitly authored `domain` or `t_domain`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub has_authored_t_domain: bool,
    pub tolerance: f64,
    pub max_depth: usize,
    pub resolution: usize,
    #[cfg_attr(feature = "serde", serde(default))]
    pub density: usize,
    #[cfg_attr(feature = "serde", serde(default))]
    pub levels: Vec<f64>,
    pub stroke_width: f32,
    pub stroke_color: [f32; 4],
    /// Fill/heat color for plots that render filled cells.
    #[cfg_attr(feature = "serde", serde(default))]
    pub fill_color: [f32; 4],
    /// Custom numeric parameters that can be referenced by the func closure.
    /// Populated from declaration props like `freq: 2`, `amplitude: 1.5`.
    pub params: Vec<(String, f64)>,
    /// Captured environment variables (e.g., loop variables) needed at render time.
    /// Populated during build when the func closure is created inside a for loop.
    pub extra_captures: CapturedEnv,
}

impl ProceduralPlot {
    /// Returns `true` if the function references the timeline variable `t`, or
    /// if the plot has custom parameters that require per-frame environment
    /// injection, or if the closure captures a variable that an `always` block
    /// writes (the spec §14 "runtime parameters" pattern — the frame-env value
    /// shadows the build-time capture only when per-frame sampling actually
    /// runs). Used to decide whether to resample on every frame.
    ///
    /// `frame_written_vars` is the set of bare names any `always` block in the
    /// scene assigns (`freq = ...`); computed once per build from
    /// `Timeline::modifiers`.
    pub fn is_dynamic(&self, frame_written_vars: &std::collections::HashSet<String>) -> bool {
        self.func_body.references_ident("t")
            || !self.param_names.is_empty()
            || self.extra_captures.0.keys().any(|name| frame_written_vars.contains(name))
            || frame_written_vars
                .iter()
                .any(|name| !self.func_args.contains(name) && self.func_body.references_ident(name))
    }

    /// Returns `true` when this plot is a parametric curve whose `func` does not
    /// depend on frame-varying variables (only on its parameter `s`, constants,
    /// and/or baked `evolve` `pub state` time signals `state_var(s)`).
    pub fn is_frame_invariant_parametric(
        &self,
        frame_written_vars: &std::collections::HashSet<String>,
        baked_signals: Option<&HashMap<String, crate::timeline::evolve::BakedTrackState>>,
    ) -> bool {
        self.plot_type == ProceduralPlotKind::Curve(PlotCurveKind::Parametric)
            && self.param_names.is_empty()
            && !self.extra_captures.0.keys().any(|name| frame_written_vars.contains(name))
            && !super::presampled::expr_reads_frame_var(
                &self.func_body,
                &self.func_args,
                frame_written_vars,
                baked_signals,
            )
    }
}

/// Re-sample a procedural plot at frame time, blending between function sources
/// driven by `transitions` at `time_ms`.
#[allow(dead_code)] // Public plot sampling API without cache, exercised by tests
pub fn sample_procedural_plot_at(
    plot: &ProceduralPlot,
    env: &Environment,
    time_ms: u64,
    transitions: &[FuncTransition],
) -> Vec<VelloPath> {
    sample_procedural_plot_at_cached(plot, env, time_ms, transitions, None)
}

/// Re-sample a procedural plot at frame time, reusing compiled fast expressions from
/// `cache` across frames when available.
pub fn sample_procedural_plot_at_cached(
    plot: &ProceduralPlot,
    env: &Environment,
    time_ms: u64,
    transitions: &[FuncTransition],
    cache: Option<&crate::timeline::EvalCaches>,
) -> Vec<VelloPath> {
    sample_frame_plot(plot, env, time_ms, transitions, cache, None)
}

/// A change to a curve's declaration paint. Applied before function crossfades
/// so both branches inherit the frame color and retain their individual opacity.
#[derive(Clone, Copy)]
pub(crate) struct CurveStroke {
    pub color: [f32; 4],
    pub width: f32,
}

impl CurveStroke {
    pub(crate) fn apply(self, paths: &mut [VelloPath]) {
        let stroke = curve_stroke(self.color, self.width);
        for path in paths {
            path.stroke = stroke;
        }
    }
}

pub(crate) fn sample_frame_plot(
    plot: &ProceduralPlot,
    env: &Environment,
    time_ms: u64,
    transitions: &[FuncTransition],
    cache: Option<&crate::timeline::EvalCaches>,
    stroke: Option<CurveStroke>,
) -> Vec<VelloPath> {
    sample_frame_plot_with_scale(plot, env, time_ms, transitions, cache, stroke, None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sample_frame_plot_with_scale_and_domain(
    plot: &ProceduralPlot,
    env: &Environment,
    time_ms: u64,
    transitions: &[FuncTransition],
    cache: Option<&crate::timeline::EvalCaches>,
    stroke: Option<CurveStroke>,
    color_scale: Option<&super::ResolvedColorScale>,
    domain_override: Option<[f64; 2]>,
) -> Vec<VelloPath> {
    if let Some([lo, hi]) = domain_override {
        if !lo.is_finite() || !hi.is_finite() || hi <= lo {
            return Vec::new();
        }
        let mut overridden = plot.clone();
        overridden.t_domain = [lo, hi];
        return sample_frame_plot_with_scale(
            &overridden,
            env,
            time_ms,
            transitions,
            cache,
            stroke,
            color_scale,
        );
    }
    sample_frame_plot_with_scale(plot, env, time_ms, transitions, cache, stroke, color_scale)
}

struct LetScopeGuard<'a>(&'a Environment, bool);
impl<'a> Drop for LetScopeGuard<'a> {
    fn drop(&mut self) {
        if self.1 {
            self.0.pop_let_scope();
        }
    }
}

fn push_plot_param_defaults<'a>(plot: &ProceduralPlot, env: &'a Environment) -> LetScopeGuard<'a> {
    let mut param_scope = Vec::new();
    for (name, val) in &plot.params {
        if env.get(name).is_none() {
            param_scope.push((name.clone(), crate::timeline::Value::Num(*val)));
        }
    }
    let has_param_scope = !param_scope.is_empty();
    if has_param_scope {
        env.push_let_scope(param_scope);
    }
    LetScopeGuard(env, has_param_scope)
}

/// Sample a `Heatmap` actor at frame time into 1 (or 2 during `Opacity` crossfade)
/// nearest-neighbor `RenderCommand::RasterGrid` draw commands.
pub(crate) fn sample_frame_heatmap_raster(
    plot: &ProceduralPlot,
    env: &Environment,
    time_ms: u64,
    transitions: &[FuncTransition],
    fill_color: [f32; 4],
    color_scale: Option<&super::ResolvedColorScale>,
) -> Vec<RenderCommand> {
    let _guard = push_plot_param_defaults(plot, env);
    let build_cmd = |func_ref: PlotFuncRef<'_>, quality_factor: f64, color: [f32; 4]| {
        let (_, _, resolution) = scaled_plot_quality(plot, quality_factor);
        let source = func_ref.to_func_source();
        let (image, rect) =
            plot.sample_heatmap_raster(env, &source, resolution.max(4), color, color_scale);
        RenderCommand::RasterGrid {
            image,
            rect,
            quality: peniko::ImageQuality::Low,
        }
    };

    let active_transition = transitions.iter().find(|t| t.active_at(time_ms).is_some());
    let active = active_transition.and_then(|t| t.active_at(time_ms));

    if let Some((progress, from, to, _)) = active {
        let transition = active_transition.expect("active transition must exist");
        if transition.blend_mode == FuncBlendMode::Opacity {
            let qf = opacity_quality_factor(from, to);
            let p = (progress as f32).clamp(0.0, 1.0);
            let mut c_from = fill_color;
            c_from[3] *= 1.0 - p;
            let mut c_to = fill_color;
            c_to[3] *= p;
            return vec![
                build_cmd(PlotFuncRef::Single(from), qf, c_from),
                build_cmd(PlotFuncRef::Single(to), qf, c_to),
            ];
        }
    }

    let func_ref: PlotFuncRef<'_> = if let Some((progress, from, to, _)) = active {
        PlotFuncRef::Blended { from, to, progress }
    } else {
        let last_complete = transitions.iter().rev().find(|t| t.is_complete_at(time_ms));
        match last_complete {
            Some(t) => PlotFuncRef::Single(&t.to),
            None => {
                PlotFuncRef::Declaration(&plot.func_args, &plot.func_body, &plot.extra_captures)
            },
        }
    };
    let quality_factor = if let PlotFuncRef::Blended { from, to, .. } = &func_ref {
        opacity_quality_factor(from, to)
    } else {
        1.0
    };
    vec![build_cmd(func_ref, quality_factor, fill_color)]
}

pub(crate) fn sample_frame_plot_with_scale(
    plot: &ProceduralPlot,
    env: &Environment,
    time_ms: u64,
    transitions: &[FuncTransition],
    cache: Option<&crate::timeline::EvalCaches>,
    stroke: Option<CurveStroke>,
    color_scale: Option<&super::ResolvedColorScale>,
) -> Vec<VelloPath> {
    let sample = |func_ref, quality_factor| {
        let (depth, tolerance, resolution) = scaled_plot_quality(plot, quality_factor);
        let mut paths = sample_plot_source_cached_with_scale(
            plot,
            env,
            func_ref,
            depth,
            tolerance,
            resolution,
            cache,
            color_scale,
        );
        if let Some(stroke) = stroke {
            stroke.apply(&mut paths);
        }
        paths
    };
    let _guard = push_plot_param_defaults(plot, env);

    let active_transition = transitions.iter().find(|t| t.active_at(time_ms).is_some());
    let active = active_transition.and_then(|t| t.active_at(time_ms));

    if let Some((progress, from, to, _)) = active {
        let transition = active_transition.expect("active transition must exist");
        if transition.blend_mode == FuncBlendMode::Opacity {
            let quality_factor = opacity_quality_factor(from, to);
            let from_paths = sample(PlotFuncRef::Single(from), quality_factor);
            let to_paths = sample(PlotFuncRef::Single(to), quality_factor);
            return crate::timeline::morph::interpolate_vello_paths(
                &from_paths,
                &to_paths,
                progress as f32,
                crate::timeline::morph::MorphOptions {
                    strategy: crate::timeline::morph::MorphStrategy::Fade,
                    ..Default::default()
                },
            );
        }
    }

    // Resolve the active function reference for this frame without cloning.
    let func_ref: PlotFuncRef<'_> = if let Some((progress, from, to, _)) = active {
        PlotFuncRef::Blended { from, to, progress }
    } else {
        // Use the last completed transition's target, or the declaration func.
        let last_complete = transitions.iter().rev().find(|t| t.is_complete_at(time_ms));
        match last_complete {
            Some(t) => PlotFuncRef::Single(&t.to),
            None => {
                PlotFuncRef::Declaration(&plot.func_args, &plot.func_body, &plot.extra_captures)
            },
        }
    };

    let quality_factor = if let PlotFuncRef::Blended { from, to, .. } = &func_ref {
        opacity_quality_factor(from, to)
    } else {
        1.0
    };
    sample(func_ref, quality_factor)
}

fn opacity_quality_factor(from: &FuncSource, to: &FuncSource) -> f64 {
    let depth = blend_depth(from).max(blend_depth(to)) + 1;
    // depth 1: 1.0, depth 2: 0.75, depth 3: 0.5, etc.
    0.75_f64.powi(depth as i32 - 1)
}

fn scaled_plot_quality(plot: &ProceduralPlot, quality_factor: f64) -> (usize, f64, usize) {
    (
        (plot.max_depth as f64 * quality_factor).max(2.0) as usize,
        plot.tolerance / quality_factor,
        (plot.resolution as f64 * quality_factor).max(8.0) as usize,
    )
}

/// Re-sample one concrete `FuncSource` with optional cache for compiled fast programs.
#[allow(dead_code)]
pub fn sample_plot_source_cached(
    plot: &ProceduralPlot,
    env: &Environment,
    func_ref: PlotFuncRef<'_>,
    actual_max_depth: usize,
    actual_tolerance: f64,
    actual_resolution: usize,
    cache: Option<&crate::timeline::EvalCaches>,
) -> Vec<VelloPath> {
    sample_plot_source_cached_with_scale(
        plot,
        env,
        func_ref,
        actual_max_depth,
        actual_tolerance,
        actual_resolution,
        cache,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sample_plot_source_cached_with_scale(
    plot: &ProceduralPlot,
    env: &Environment,
    func_ref: PlotFuncRef<'_>,
    actual_max_depth: usize,
    actual_tolerance: f64,
    actual_resolution: usize,
    cache: Option<&crate::timeline::EvalCaches>,
    color_scale: Option<&super::ResolvedColorScale>,
) -> Vec<VelloPath> {
    match plot.plot_type {
        ProceduralPlotKind::Curve(_) => sample_curve_plot_source(
            plot,
            env,
            func_ref,
            actual_max_depth,
            actual_tolerance,
            actual_resolution,
            cache,
        ),
        ProceduralPlotKind::VectorField => {
            let full_size = [plot.p_size[0] * 2.0, plot.p_size[1] * 2.0];
            let mut local_env = env.clone();
            let source = func_ref.to_func_source();
            super::super::build::plot::build_vector_field_paths_with_scale(
                &mut local_env,
                &source,
                plot.p_x_domain,
                plot.p_y_domain,
                full_size,
                plot.density.max(4),
                plot.stroke_color,
                plot.stroke_width,
                color_scale,
            )
        },
        ProceduralPlotKind::Heatmap => {
            let full_size = [plot.p_size[0] * 2.0, plot.p_size[1] * 2.0];
            let mut local_env = env.clone();
            let source = func_ref.to_func_source();
            super::super::build::plot::build_heatmap_paths_with_scale(
                &mut local_env,
                &source,
                plot.p_x_domain,
                plot.p_y_domain,
                full_size,
                actual_resolution.max(4),
                plot.fill_color,
                color_scale,
            )
        },
        ProceduralPlotKind::ContourSet => {
            let full_size = [plot.p_size[0] * 2.0, plot.p_size[1] * 2.0];
            let mut local_env = env.clone();
            let source = func_ref.to_func_source();
            super::super::build::plot::build_contour_set_paths_with_scale(
                &mut local_env,
                &source,
                &plot.levels,
                plot.p_x_domain,
                plot.p_y_domain,
                full_size,
                actual_resolution.max(8),
                plot.stroke_color,
                plot.stroke_width,
                color_scale,
            )
        },
    }
}

fn setup_curve_domain(plot: &ProceduralPlot) -> (String, f64, f64) {
    let arg_name = if !plot.func_args.is_empty() {
        plot.func_args[0].clone()
    } else {
        "x".to_string()
    };

    let (min_t, max_t) = if plot.kind == PlotCurveKind::Cartesian {
        (plot.p_x_domain[0], plot.p_x_domain[1])
    } else if plot.kind == PlotCurveKind::Implicit {
        (0.0, 0.0)
    } else {
        (plot.t_domain[0], plot.t_domain[1])
    };

    (arg_name, min_t, max_t)
}

fn curve_stroke(color: [f32; 4], width: f32) -> Option<(peniko::Color, f32)> {
    (width > 0.).then(|| {
        let [r, g, b, a] = color.map(|channel| (channel * 255.) as u8);
        (peniko::Color::from_rgba8(r, g, b, a), width)
    })
}

pub(super) fn make_curve_vello_path(
    path: std::sync::Arc<kurbo::BezPath>,
    stroke_width: f32,
    stroke_color: [f32; 4],
) -> VelloPath {
    VelloPath {
        path,
        fill: None,
        stroke: curve_stroke(stroke_color, stroke_width),
        line_cap: 0,
        line_join: 0,
        dash_pattern: None,
        dash_offset: 0.0,
        fill_gradient: None,
        stroke_gradient: None,
    }
}

fn sample_implicit_curve(
    plot: &ProceduralPlot,
    env: &Environment,
    func_ref: &PlotFuncRef<'_>,
    actual_resolution: usize,
    cache: Option<&crate::timeline::EvalCaches>,
) -> Vec<VelloPath> {
    let mut local_env = env.clone();
    let source = func_ref.to_func_source();
    let path = super::implicit::build_implicit_plot_path_from_source_cached(
        &mut local_env,
        &source,
        &plot.p_x_domain,
        &plot.p_y_domain,
        &plot.p_size,
        actual_resolution,
        &plot.padding,
        cache,
    );
    vec![make_curve_vello_path(
        std::sync::Arc::new(path),
        plot.stroke_width,
        plot.stroke_color,
    )]
}

pub(crate) struct FuncLeaf<'a> {
    pub(crate) weight: f64,
    pub(crate) args: &'a [String],
    pub(crate) body: &'a CompiledExpr,
    pub(crate) captures: &'a CapturedEnv,
}

fn collect_src_leaves<'a>(weight: f64, src: &'a FuncSource, out: &mut Vec<FuncLeaf<'a>>) {
    match src {
        FuncSource::Compiled(args, body, captures) => {
            out.push(FuncLeaf {
                weight,
                args,
                body,
                captures,
            });
        },
        FuncSource::Blend {
            from,
            to,
            frozen_progress,
        } => {
            collect_src_leaves(weight * (1.0 - frozen_progress), from, out);
            collect_src_leaves(weight * frozen_progress, to, out);
        },
    }
}

fn collect_func_leaves<'a>(func_ref: &PlotFuncRef<'a>) -> Vec<FuncLeaf<'a>> {
    let mut func_leaves = Vec::with_capacity(2);
    match func_ref {
        PlotFuncRef::Declaration(args, body, captures) => {
            func_leaves.push(FuncLeaf {
                weight: 1.0,
                args,
                body,
                captures,
            });
        },
        PlotFuncRef::Single(src) => {
            collect_src_leaves(1.0, src, &mut func_leaves);
        },
        PlotFuncRef::Blended { from, to, progress } => {
            collect_src_leaves(1.0 - progress, from, &mut func_leaves);
            collect_src_leaves(*progress, to, &mut func_leaves);
        },
    }
    func_leaves
}

enum FastLeafEval {
    SlotExpr { expr: FastExprKind, slots: Vec<f64> },
    ScalarPlan(FastScalarPlan),
    Vec2Plan(FastVec2Plan),
}

struct FastLeaf {
    weight: f64,
    eval: FastLeafEval,
}

impl FastLeaf {
    #[inline]
    fn eval_scalar(&self, t: f64, scratch: &mut SmallVec<[f64; 16]>) -> f64 {
        match &self.eval {
            FastLeafEval::SlotExpr {
                expr: FastExprKind::Scalar(e),
                slots,
            } => e.eval(t, slots),
            FastLeafEval::ScalarPlan(plan) => plan.eval_1(t, scratch),
            _ => 0.0,
        }
    }

    #[inline]
    fn eval_vec2(&self, t: f64, scratch: &mut SmallVec<[f64; 16]>) -> [f64; 2] {
        match &self.eval {
            FastLeafEval::SlotExpr {
                expr: FastExprKind::Vec2(x, y),
                slots,
            } => [x.eval(t, slots), y.eval(t, slots)],
            FastLeafEval::Vec2Plan(plan) => plan.eval_1(t, scratch),
            _ => [0.0, 0.0],
        }
    }
}

fn try_resolve_slot_fast_leaf(
    leaf: &FuncLeaf<'_>,
    leaf_arg: &str,
    plot_kind: PlotCurveKind,
    kind_id: usize,
    env: &Environment,
    cache: Option<&crate::timeline::EvalCaches>,
) -> Option<FastLeafEval> {
    let body_ptr = leaf.body as *const CompiledExpr as usize;
    let key = (body_ptr, kind_id);
    let program = if let Some(cache) = cache {
        cache.get_or_compile_fast_plot(key, || {
            compile_fast_plot_program(leaf.body, leaf_arg, plot_kind, env)
        })?
    } else {
        std::sync::Arc::new(compile_fast_plot_program(leaf.body, leaf_arg, plot_kind, env)?)
    };

    let slot_names_refs: Vec<&str> = program.slot_names.iter().map(String::as_str).collect();
    let mut slots = Vec::with_capacity(program.slot_names.len());
    if !resolve_slot_values(&slot_names_refs, env, leaf.captures, &mut slots) {
        return None;
    }

    let folded_expr = match program.expr {
        FastExprKind::Scalar(ref s) => FastExprKind::Scalar(s.fold_slots(&slots)),
        FastExprKind::Vec2(ref x, ref y) => {
            FastExprKind::Vec2(x.fold_slots(&slots), y.fold_slots(&slots))
        },
    };
    Some(FastLeafEval::SlotExpr {
        expr: folded_expr,
        slots,
    })
}

fn resolve_fast_leaves(
    func_leaves: &[FuncLeaf<'_>],
    plot_kind: PlotCurveKind,
    arg_name: &str,
    env: &Environment,
    cache: Option<&crate::timeline::EvalCaches>,
) -> Option<Vec<FastLeaf>> {
    if func_leaves.is_empty() {
        return None;
    }
    let kind_id = usize::from(plot_kind == PlotCurveKind::Parametric);
    let mut fast_leaves = Vec::with_capacity(func_leaves.len());

    for leaf in func_leaves {
        if !fast_scalar_intrinsics_are_standard(leaf.body, env) {
            return None;
        }
        let leaf_arg = leaf.args.first().map(String::as_str).unwrap_or(arg_name);
        let eval = if let Some(slot_eval) =
            try_resolve_slot_fast_leaf(leaf, leaf_arg, plot_kind, kind_id, env, cache)
        {
            slot_eval
        } else if plot_kind == PlotCurveKind::Parametric {
            FastLeafEval::Vec2Plan(compile_fast_vec2_plan_1(
                leaf.body,
                leaf_arg,
                env,
                Some(leaf.captures),
            )?)
        } else {
            FastLeafEval::ScalarPlan(compile_fast_scalar_plan_1(
                leaf.body,
                leaf_arg,
                env,
                Some(leaf.captures),
            )?)
        };

        fast_leaves.push(FastLeaf {
            weight: leaf.weight,
            eval,
        });
    }

    Some(fast_leaves)
}

fn eval_fast_leaves_endpoint(
    kind: PlotCurveKind,
    fast_leaves: &[FastLeaf],
    t: f64,
    scratch: &mut SmallVec<[f64; 16]>,
) -> (f64, f64) {
    match kind {
        PlotCurveKind::Cartesian => {
            let mut y = 0.0;
            for leaf in fast_leaves {
                y += leaf.weight * leaf.eval_scalar(t, scratch);
            }
            (t, y)
        },
        PlotCurveKind::Parametric => {
            let mut x_sum = 0.0;
            let mut y_sum = 0.0;
            for leaf in fast_leaves {
                let [x, y] = leaf.eval_vec2(t, scratch);
                x_sum += leaf.weight * x;
                y_sum += leaf.weight * y;
            }
            (x_sum, y_sum)
        },
        _ => {
            let mut r = 0.0;
            for leaf in fast_leaves {
                r += leaf.weight * leaf.eval_scalar(t, scratch);
            }
            (r * t.cos(), r * t.sin())
        },
    }
}

fn sample_curve_fast_path(
    plot: &ProceduralPlot,
    fast_leaves: &[FastLeaf],
    min_t: f64,
    max_t: f64,
    actual_max_depth: usize,
    actual_tolerance: f64,
    actual_resolution: usize,
) -> Vec<VelloPath> {
    let mut scratch = SmallVec::<[f64; 16]>::new();
    let (start_math_x, start_math_y) =
        eval_fast_leaves_endpoint(plot.kind, fast_leaves, min_t, &mut scratch);
    let (end_math_x, end_math_y) =
        eval_fast_leaves_endpoint(plot.kind, fast_leaves, max_t, &mut scratch);

    let transform =
        PlotScreenTransform::new(&plot.p_x_domain, &plot.p_y_domain, &plot.p_size, &plot.padding);

    let (start_screen_x, start_screen_y) = transform.map(start_math_x, start_math_y);
    let (end_screen_x, end_screen_y) = transform.map(end_math_x, end_math_y);

    let p0 = kurbo::Point::new(start_screen_x, start_screen_y);
    let p1 = kurbo::Point::new(end_screen_x, end_screen_y);

    let mut builder = CurvePathBuilder::new();
    builder.push(p0);

    let subdivision_depth = base_subdivision_depth(actual_resolution, actual_max_depth);

    match plot.kind {
        PlotCurveKind::Cartesian => {
            let mut eval = |t: f64| {
                let mut y = 0.0;
                for leaf in fast_leaves {
                    y += leaf.weight * leaf.eval_scalar(t, &mut scratch);
                }
                y
            };
            sample_recursive_cartesian_impl(
                min_t,
                max_t,
                p0,
                p1,
                0,
                actual_max_depth,
                subdivision_depth,
                actual_tolerance,
                &transform,
                &mut builder,
                &mut eval,
            );
        },
        PlotCurveKind::Polar => {
            let mut eval = |t: f64| {
                let mut r = 0.0;
                for leaf in fast_leaves {
                    r += leaf.weight * leaf.eval_scalar(t, &mut scratch);
                }
                r
            };
            sample_recursive_polar_impl(
                min_t,
                max_t,
                p0,
                p1,
                0,
                actual_max_depth,
                subdivision_depth,
                actual_tolerance,
                &transform,
                &mut builder,
                &mut eval,
            );
        },
        PlotCurveKind::Parametric => {
            let mut eval = |t: f64| {
                let mut x_sum = 0.0;
                let mut y_sum = 0.0;
                for leaf in fast_leaves {
                    let [x, y] = leaf.eval_vec2(t, &mut scratch);
                    x_sum += leaf.weight * x;
                    y_sum += leaf.weight * y;
                }
                [x_sum, y_sum]
            };
            sample_recursive_parametric_impl(
                min_t,
                max_t,
                p0,
                p1,
                0,
                actual_max_depth,
                subdivision_depth,
                actual_tolerance,
                &transform,
                &mut builder,
                &mut eval,
            );
        },
        PlotCurveKind::Implicit => unreachable!(),
    }

    vec![make_curve_vello_path(
        std::sync::Arc::new(builder.path),
        plot.stroke_width,
        plot.stroke_color,
    )]
}

fn eval_slow_endpoint(
    kind: PlotCurveKind,
    func_ref: &PlotFuncRef<'_>,
    env: &mut Environment,
    arg_name: &str,
    t: f64,
    from_cache: &mut HashMap<u64, Value>,
    to_cache: &mut HashMap<u64, Value>,
) -> (f64, f64) {
    match kind {
        PlotCurveKind::Cartesian => {
            let y = eval_scalar(func_ref, env, arg_name, t, from_cache, to_cache);
            (t, y)
        },
        PlotCurveKind::Parametric => {
            let [x, y] = eval_vec2(func_ref, env, arg_name, t, from_cache, to_cache);
            (x, y)
        },
        _ => {
            let r = eval_scalar(func_ref, env, arg_name, t, from_cache, to_cache);
            (r * t.cos(), r * t.sin())
        },
    }
}

fn sample_curve_slow_path(
    plot: &ProceduralPlot,
    env: &Environment,
    func_ref: &PlotFuncRef<'_>,
    arg_name: &str,
    min_t: f64,
    max_t: f64,
    actual_max_depth: usize,
    actual_tolerance: f64,
    actual_resolution: usize,
) -> Vec<VelloPath> {
    let mut local_env = env.clone();
    let mut from_cache = HashMap::<u64, Value>::with_capacity(256);
    let mut to_cache = HashMap::<u64, Value>::with_capacity(256);

    let (start_math_x, start_math_y) = eval_slow_endpoint(
        plot.kind,
        func_ref,
        &mut local_env,
        arg_name,
        min_t,
        &mut from_cache,
        &mut to_cache,
    );
    let (end_math_x, end_math_y) = eval_slow_endpoint(
        plot.kind,
        func_ref,
        &mut local_env,
        arg_name,
        max_t,
        &mut from_cache,
        &mut to_cache,
    );

    let (start_screen_x, start_screen_y) = math_to_screen_padded(
        start_math_x,
        start_math_y,
        &plot.p_x_domain,
        &plot.p_y_domain,
        &plot.p_size,
        &plot.padding,
    );
    let (end_screen_x, end_screen_y) = math_to_screen_padded(
        end_math_x,
        end_math_y,
        &plot.p_x_domain,
        &plot.p_y_domain,
        &plot.p_size,
        &plot.padding,
    );

    let p0 = kurbo::Point::new(start_screen_x, start_screen_y);
    let p1 = kurbo::Point::new(end_screen_x, end_screen_y);
    let mut pts = vec![p0];
    let subdivision_depth = base_subdivision_depth(actual_resolution, actual_max_depth);

    let config = AdaptiveSampleConfig {
        min_t,
        max_t,
        p0,
        p1,
        depth: 0,
        max_depth: actual_max_depth,
        min_depth: subdivision_depth,
        tolerance: actual_tolerance,
    };
    let transform =
        PlotScreenTransform::new(&plot.p_x_domain, &plot.p_y_domain, &plot.p_size, &plot.padding);
    let mut eval_ctx = AdaptiveEvalContext {
        env: &mut local_env,
        arg_name,
        func: func_ref,
        from_cache: &mut from_cache,
        to_cache: &mut to_cache,
    };

    match plot.kind {
        PlotCurveKind::Cartesian => {
            sample_recursive_cartesian(&config, &transform, &mut eval_ctx, &mut pts);
        },
        PlotCurveKind::Polar => {
            sample_recursive_polar(&config, &transform, &mut eval_ctx, &mut pts);
        },
        PlotCurveKind::Parametric => {
            sample_recursive_parametric(&config, &transform, &mut eval_ctx, &mut pts);
        },
        PlotCurveKind::Implicit => unreachable!(),
    }

    let mut path = kurbo::BezPath::new();
    let mut first = true;
    for pt in pts {
        if pt.x.is_nan() || pt.y.is_nan() {
            first = true;
        } else if first {
            path.move_to((pt.x, pt.y));
            first = false;
        } else {
            path.line_to((pt.x, pt.y));
        }
    }
    vec![make_curve_vello_path(
        std::sync::Arc::new(path),
        plot.stroke_width,
        plot.stroke_color,
    )]
}

fn sample_curve_plot_source(
    plot: &ProceduralPlot,
    env: &Environment,
    func_ref: PlotFuncRef<'_>,
    actual_max_depth: usize,
    actual_tolerance: f64,
    actual_resolution: usize,
    cache: Option<&crate::timeline::EvalCaches>,
) -> Vec<VelloPath> {
    if plot.kind == PlotCurveKind::Implicit {
        return sample_implicit_curve(plot, env, &func_ref, actual_resolution, cache);
    }

    let (arg_name, min_t, max_t) = setup_curve_domain(plot);
    let func_leaves = collect_func_leaves(&func_ref);

    if let Some(fast_leaves) = resolve_fast_leaves(&func_leaves, plot.kind, &arg_name, env, cache) {
        return sample_curve_fast_path(
            plot,
            &fast_leaves,
            min_t,
            max_t,
            actual_max_depth,
            actual_tolerance,
            actual_resolution,
        );
    }

    sample_curve_slow_path(
        plot,
        env,
        &func_ref,
        &arg_name,
        min_t,
        max_t,
        actual_max_depth,
        actual_tolerance,
        actual_resolution,
    )
}
