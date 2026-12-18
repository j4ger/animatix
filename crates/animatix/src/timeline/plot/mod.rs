//! # Non-Interpolatable Property Transitions (Side-Channel Pattern)
//!
//! `func` on plot actors cannot use `PropertyTrack<T>` because closures cannot
//! implement [`crate::timeline::Interpolate`]. `FuncTransition` records the
//! range, easing, blend mode, and `from`/`to` sources in a parallel `Vec` on the
//! plot payload; frame sampling evaluates both sides and blends outputs (or
//! opacity). See `PlotPayload::func_transitions` for the checklist.

pub mod adaptive;
pub mod color_palettes;
pub mod color_scale;
pub mod implicit;
pub mod procedural;
pub(crate) mod vm_compile;
pub(crate) use crate::timeline::build::plot::format_axis_tick_label;
#[allow(unused_imports)]
pub use color_palettes::{
    ColorPalette, ColorPaletteStop, PaletteKind, lerp_oklab, oklab_to_srgb, srgb_to_oklab,
};
#[allow(unused_imports)]
pub use color_scale::{
    ColorDomainSpec, ColorScaleConfig, ColorScaleTracks, OutOfRangePolicy, ResolvedColorScale,
    parse_color_domain_expr, parse_out_of_range_expr, parse_palette_expr, resolve_domain,
};
pub(crate) use procedural::{CurveStroke, sample_frame_plot_with_scale_and_domain};

mod presampled;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use adaptive::{
    AdaptiveEvalContext, AdaptiveSampleConfig, CurvePathBuilder, PlotScreenTransform, PointSink,
    base_subdivision_depth, math_to_screen_padded, sample_recursive_cartesian,
    sample_recursive_cartesian_impl, sample_recursive_parametric, sample_recursive_parametric_impl,
    sample_recursive_polar, sample_recursive_polar_impl,
};
#[allow(unused_imports)]
pub use implicit::{
    FastImplicitEvaluator, build_implicit_plot_path_from_source,
    build_implicit_plot_path_from_source_cached, eval_implicit_source, implicit_intersection,
};
#[allow(unused_imports)]
pub use presampled::{
    PreSampledParametricCurve, build_presampled_parametric_curve, expr_reads_frame_var,
};
#[allow(unused_imports)]
pub use procedural::{
    FastExprKind, FastPlotProgram, ProceduralPlot, ProceduralPlotKind, sample_plot_source_cached,
    sample_procedural_plot_at, sample_procedural_plot_at_cached,
};

mod api;
pub(crate) use api::{bar_departures_visible, bar_transition_index};

// The frame-time evaluation helpers keep their `timeline::plot::*` paths; this
// module is the façade over them and the sibling sampling modules.
#[cfg(test)]
pub use api::resolve_func_source;
#[allow(unused_imports)]
pub use api::{
    bar_data_at, blend_depth, eval_compiled_parts_scalar, eval_compiled_parts_vec2, eval_scalar,
    eval_source_scalar, eval_source_vec2, eval_vec2, flatten_blend, interpolate_bar_data,
};

use super::modifier_runtime::ir::CompiledExpr;
use super::{CapturedEnv, Environment, Value};
use crate::easing::Easing;

pub(crate) const DEFAULT_AXIS_DOMAIN: [f64; 2] = [-10.0, 10.0];
pub(crate) const DEFAULT_PARAMETER_DOMAIN: [f64; 2] = [0.0, std::f64::consts::TAU];
pub(crate) const DEFAULT_PLOT_RESOLUTION: f64 = 96.0;
pub(crate) const DEFAULT_PLOT_TOLERANCE: f64 = 0.5;
pub(crate) const DEFAULT_PLOT_MAX_DEPTH: f64 = 10.0;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};
/// Discriminant for the four sampling strategies of `PlotCurve`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum PlotCurveKind {
    Cartesian,
    Polar,
    Parametric,
    Implicit,
}

/// Source of a function for a `PlotCurve` `func` transition.
///
/// Part of the side-channel pattern for non-interpolatable properties (see
/// [`PlotPayload::func_transitions`](crate::primitives::PlotPayload::func_transitions)
/// and the module docs). `Compiled` is the steady-state closure; `Blend` freezes
/// a mid-flight `(from, to, progress)` so cascading transitions do not jump.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum FuncSource {
    /// A closure defined by argument names, compiled body, and captured environment variables.
    /// The captures are build-time loop variable values needed at render time.
    Compiled(Vec<String>, Box<CompiledExpr>, CapturedEnv),
    /// A mid-transition snap: blends `from` and `to` at a frozen progress value.
    Blend {
        from: Box<FuncSource>,
        to: Box<FuncSource>,
        frozen_progress: f64,
    },
}

/// How a `FuncTransition` combines its two function sources.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum FuncBlendMode {
    /// Blend evaluated function outputs at every sample point (default).
    #[default]
    Output,
    /// Render the `from` and `to` visual outputs as separate opacity layers.
    Opacity,
}

/// One keyframe-driven transition between two `FuncSource` values.
///
/// The unit of the `func` side-channel: stored in a parallel
/// `Vec<FuncTransition>` on the plot payload instead of a `PropertyTrack<T>`.
/// The build appends one per `func = <expr> [easing, duration]` keyframe; frame
/// sampling calls [`active_at`] and blends by [`FuncBlendMode`];
/// [`is_complete_at`] identifies the baseline `to` between transitions.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct FuncTransition {
    pub start_ms: u64,
    pub end_ms: u64,
    pub easing: Easing,
    pub from: FuncSource,
    pub to: FuncSource,
    /// How `from` and `to` are combined while this transition is active.
    #[cfg_attr(feature = "serde", serde(default))]
    pub blend_mode: FuncBlendMode,
}

/// One `data = {…}` assignment on a `BarChart`: datasets before/after, the
/// window, and easing. Bars match by label, so the blend happens on each bar's
/// height (the outputs), not on the property.
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[derive(Clone, Debug, PartialEq)]
pub struct BarDataTransition {
    pub start_ms: u64,
    pub end_ms: u64,
    pub easing: Easing,
    pub from: Vec<(String, f32)>,
    pub to: Vec<(String, f32)>,
}

/// Function reference used during per-frame adaptive sampling. `Single` reuses
/// the one-function path; `Blended` lerps both outputs at `progress`.
pub enum PlotFuncRef<'a> {
    /// Direct declaration function from [`ProceduralPlot`] (args, body, captures).
    Declaration(&'a [String], &'a CompiledExpr, &'a CapturedEnv),
    /// Evaluate a single function source.
    Single(&'a FuncSource),
    /// Lerp between two function sources at `progress` ∈ \[0, 1\].
    Blended {
        from: &'a FuncSource,
        to: &'a FuncSource,
        progress: f64,
    },
}

#[cfg(test)]
pub(crate) use procedural::compile_fast_plot_program;
