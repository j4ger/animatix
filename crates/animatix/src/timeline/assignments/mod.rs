use super::lookup::parse_numeric_vec2_with_lookup_diagnostic;
use super::{
    DEFAULT_LAYOUT_HALF_SIZE, DEFAULT_WHITE, Diagnostic, Easing, Environment, ModifierHost,
    ParsedTimingModifiers, PositionBinding, ShapeType, Timeline, Value, VectorShapeState,
    VectorShapeStyle, assignment_target_key, best_path_suggestion, build_shape_vello_path,
    build_vector_shape_vello_path, evaluate_expr, evaluate_expr_with_lookup_diagnostic,
    mark_track_manual_position, parse_color_in_env_with_lookup_diagnostic,
    preserve_discrete_position_state_before, preserve_instant_delayed_value,
    push_unknown_target_path_diagnostic, resolve_position_binding_with_lookup_diagnostic,
    set_track_position_binding,
};
use crate::ast::TargetSegment;
use crate::diagnostics::{DiagnosticCode, DiagnosticPhase};
use crate::primitives::AssignmentCtx;
use crate::renderer::error::RenderError;
use crate::timeline::VelloPath;
use crate::timeline::build::build_graph_axis_paths;
use crate::timeline::property_engine::parse_property_value;
use crate::timeline::property_registry::{PropertyFlags, lookup_property};
use crate::timeline::property_track::TrackAccessor;

mod api;
mod effects;
mod position;
mod rebuild;

use effects::write_effect_stage_param;
use rebuild::{
    affects_shape_geometry, handle_size_assignment,
    push_unsupported_assignment_property_diagnostic, rebuild_vector_paths, scale_plot_curve_paths,
};

pub(super) fn relative_size_assignment_diagnostic(
    property: &str,
    value: &crate::ast::Expr,
    span: Option<crate::ast::Span>,
) -> Option<Diagnostic> {
    use crate::ast::Expr;
    let percent_axis = match value {
        Expr::Percent(_) => true,
        Expr::Tuple(axes) | Expr::List(axes) => {
            axes.iter().any(|axis| matches!(axis, Expr::Percent(_)))
        },
        _ => false,
    };
    (property == "size" && percent_axis).then(|| {
        Diagnostic::warning(
            DiagnosticCode::InvalidPropertyValue,
            DiagnosticPhase::Build,
            "Percent literals in size assignments are numeric fractions. Multiply by scene_width or scene_height to express a scene-relative size.",
        )
        .with_ast_span(span)
    })
}

/// Build-fixed inputs of one assignment statement, resolved once before any
/// mutable component borrow by [`Timeline::prepare_assignment`].
pub(crate) struct AssignmentPlan {
    pub(crate) target_key: String,
    property: String,
    pub(crate) subject: String,
    pub(crate) eval_env: Environment,
    /// Build time of the statement in milliseconds (the un-offset clock the
    /// primitive context carries alongside `t_start_ms`).
    time_ms: u64,
    func_blend_mode: crate::timeline::plot::FuncBlendMode,
    pub(crate) t_start_ms: u64,
    pub(crate) t_end_ms: u64,
    duration_ms: f64,
    instant_delayed: bool,
    pub(crate) easing: Easing,
    is_size_property: bool,
    child_labels: Vec<String>,
    coordinate_frame: Option<crate::timeline::CoordinateFrameComponent>,
    caps: animatix_core::caps::ActorCaps,
    pub(crate) actor_type: String,
    pub(crate) track_id: crate::timeline::EntityId,
}

// Helper: text / math / code assignments → text paths

mod special;
mod text;
pub(crate) use text::recompile_text_at_assignment;
