//! Plot family evaluation and build systems (Graph, PlotCurve, VectorField, Heatmap, ContourSet, NumberPlane, BarChart).

use crate::ast::{InlineItem, Modifier, Property};
use crate::diagnostics::Diagnostic;
use crate::primitives::styling::sample_stroke_range;
use crate::primitives::{EvaluateCtx, RenderCommand, TextCompileCtx};
use crate::renderer::error::RenderError;
use crate::timeline::path_progress::trim_path_by_range;
use crate::timeline::{Timeline, TrackAccessor};

// ── Evaluate function ────────────────────────────────────────────────────────

/// Unified evaluation for all plot-family actors.
///
/// Evaluates plot vector paths (or consumes pre-rasterized `Heatmap` `RasterGrid`
/// commands) and trims stroke-only paths by `[stroke_start, stroke_end.min(stroke_progress)]`.
pub fn evaluate_plot(
    ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    if let Some(commands) = crate::timeline::plot::procedural::take_pending_heatmap_raster(ctx.id) {
        return Ok(Some(commands));
    }
    if ctx.vector_paths.is_empty() {
        return Ok(None);
    }

    let style = ctx.style;
    let (stroke_start, stroke_end) = sample_stroke_range(ctx);

    let paths: Vec<_> = if stroke_start > 0.0 || stroke_end < 1.0 {
        ctx.vector_paths
            .iter()
            .map(|vp| {
                if vp.fill.is_none() && vp.stroke.is_some() {
                    let mut trimmed = vp.clone();
                    trimmed.path =
                        std::sync::Arc::new(trim_path_by_range(&vp.path, stroke_start, stroke_end));
                    if stroke_start >= stroke_end {
                        trimmed.stroke = None;
                    }
                    trimmed
                } else {
                    vp.clone()
                }
            })
            .collect()
    } else {
        ctx.vector_paths.to_vec()
    };

    let mut commands = vec![RenderCommand::Paths { paths }];

    let (wants_dash, wants_gradient) = match style.extras() {
        Some(extras) => (
            !extras.dash_pattern.get(ctx.time_ms, Vec::new()).is_empty(),
            extras.fill_gradient.is_some() || extras.stroke_gradient.is_some(),
        ),
        None => (false, false),
    };
    if wants_dash
        || wants_gradient
        || crate::primitives::styling::sample_stylize_spec(ctx).is_some()
    {
        crate::primitives::stamp_stroke_decoration(&mut commands, ctx);
    }

    Ok(Some(commands))
}

// ── Build extra functions ────────────────────────────────────────────────────

/// Shared custom build logic for plot-family actors.
pub fn build_extra_plot_named(
    timeline: &mut Timeline,
    label: &str,
    ty: &'static str,
    props: &[Property],
    modifiers: &[Modifier],
    children: &[InlineItem],
    time_ms: f64,
    parent_label: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), Vec<Diagnostic>> {
    timeline.process_plot_actor_dispatch(
        label,
        ty,
        props,
        modifiers,
        children,
        time_ms,
        parent_label,
        diagnostics,
    );
    Ok(())
}
