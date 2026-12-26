//! Effect-stage parameter assignment helpers.

use super::super::{Diagnostic, Easing, Environment, Timeline, Value};
use crate::ast::Expr;
use crate::diagnostics::{DiagnosticCode, DiagnosticPhase};

/// Write a keyframed assignment for an effect stage parameter
/// (`scope.stage.param = value`).
///
/// Reports a diagnostic (never silently drops) when the property is not a
/// declared parameter of the stage's effect.
pub(super) fn write_effect_stage_param(
    timeline: &mut Timeline,
    scope_label: &str,
    stage_label: &str,
    kind: crate::timeline::effects::EffectId,
    property: &str,
    value: &Expr,
    eval_env: &Environment,
    t_start_ms: u64,
    t_end_ms: u64,
    duration_ms: f64,
    easing: Easing,
    yoyo: bool,
    hold_ms: Option<u64>,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) {
    use crate::timeline::effects::{EffectParamKind, effect};
    use crate::timeline::property_engine::PropertyValue;

    let Some(effect) = effect(&kind) else {
        tracing::warn!("effect stage '{scope_label}.{stage_label}' has no registered descriptor");
        return;
    };
    if effect.scene_point_param() == Some(property) {
        let center = crate::timeline::actor_points::track::PointValue::parse(
            value,
            eval_env,
            diagnostics,
            subject,
        );
        if let Some(center) = center
            && let Some(scope_id) = timeline.world.get_id(scope_label)
            && let Some(stage) = std::sync::Arc::make_mut(&mut timeline.world)
                .ensure_effects(scope_id)
                .stage_mut(stage_label)
        {
            stage.write_center(center, t_start_ms, t_end_ms, easing);
        }
        return;
    }
    let (is_enabled, param_spec, param_kind, identity) = if property == "enabled" {
        (true, None, EffectParamKind::Bool, PropertyValue::Bool(true))
    } else if let Some(spec) = effect.params().iter().find(|param| param.name == property) {
        (
            false,
            Some(spec),
            spec.kind,
            crate::timeline::effects::identity_to_property(spec.identity),
        )
    } else {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!("Effect '{}' has no parameter '{}'", effect.type_name(), property),
            )
            .with_subject(subject),
        );
        return;
    };

    let parsed = if is_enabled {
        let Some(evaluated) = crate::timeline::lookup::evaluate_expr_with_lookup_diagnostic(
            value,
            eval_env,
            diagnostics,
            subject,
        ) else {
            return;
        };
        match evaluated {
            Value::Bool(enabled) => PropertyValue::Bool(enabled),
            other => {
                tracing::warn!("{subject}: 'enabled' expects a bool, got {other:?}; ignoring");
                return;
            },
        }
    } else {
        let spec = param_spec.expect("non-enabled branch carries EffectParamSpec");
        match crate::timeline::effects::parse_effect_param_expr(
            spec,
            value,
            eval_env,
            diagnostics,
            subject,
        ) {
            Some(v) => v,
            None => return,
        }
    };

    let Some(scope_id) = timeline.world.get_id(scope_label) else {
        return;
    };
    let Some(stage) = std::sync::Arc::make_mut(&mut timeline.world)
        .ensure_effects(scope_id)
        .stage_mut(stage_label)
    else {
        return;
    };
    let track = if is_enabled {
        &mut stage.enabled
    } else {
        stage.param_track_mut(property, param_kind)
    };
    if yoyo && duration_ms > 0.0 {
        let start = track.sample(t_start_ms).unwrap_or(identity);
        let (peak_start, peak_end, end) = crate::timeline::utils::yoyo_schedule(
            t_start_ms,
            t_end_ms.saturating_sub(t_start_ms),
            hold_ms,
        );
        track.add_keyframe_eased(t_start_ms, start.clone(), Easing::Linear);
        track.add_keyframe_eased(peak_start, parsed.clone(), easing);
        if peak_end > peak_start {
            track.add_keyframe_eased(peak_end, parsed, Easing::Linear);
        }
        track.add_keyframe_eased(end, start, easing.mirror());
    } else {
        if duration_ms > 0.0 {
            let start = track.sample(t_start_ms).unwrap_or(identity);
            track.add_keyframe_eased(t_start_ms, start, Easing::Linear);
        }
        track.add_keyframe_eased(t_end_ms, parsed, easing);
    }
}
