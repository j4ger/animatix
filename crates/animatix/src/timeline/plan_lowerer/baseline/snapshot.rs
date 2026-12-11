//! Target resolution and mount-time property snapshotting helpers for
//! reusable-plan baseline anchoring.

use animatix_syntax::ast::TargetSegment;

use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::env::{Environment, Value};
use crate::timeline::property_engine::PropertyValue;
use crate::timeline::property_registry::ActorField;
use crate::timeline::{Timeline, evaluate_expr};

use super::{PendingField, Snapshot};

pub(super) fn snapshot_field(
    timeline: &Timeline,
    pending: PendingField,
    time_ms: u64,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Snapshot> {
    if timeline
        .world
        .property_has_keyframe_at(pending.key.entity, pending.key.field, time_ms)
    {
        // An explicit keyframe already fences the mount clock. This commonly
        // occurs for a native property/action writer's authored delay start.
        return None;
    }

    let value = timeline
        .world
        .read_property_value(pending.key.entity, pending.key.field, time_ms)
        .or_else(|| {
            // These two fields have actor-specific defaults. Other field
            // defaults are needed for aliases such as a numeric width backed
            // by a two-component size track.
            match pending.key.field {
                ActorField::StrokeWidth | ActorField::FontSize => None,
                field => field.default_value(),
            }
        })
        .or_else(|| Some((pending.schema.default_value)(&timeline.world.caps(pending.key.entity))));
    let Some(value) = value else {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!(
                    "no current value is available to preserve {}.{} before reusable-plan writes",
                    pending.label, pending.property
                ),
            )
            .with_ast_span(pending.span),
        );
        return None;
    };
    if !is_interpolated_value(&value) {
        // Discrete strings, booleans, enums and resource payloads take effect
        // at their own authored keyframe and do not need a numeric hold.
        return None;
    }
    Some(Snapshot { pending, value })
}

fn is_interpolated_value(value: &PropertyValue) -> bool {
    matches!(
        value,
        PropertyValue::F32(_)
            | PropertyValue::Vec2(_)
            | PropertyValue::Vec4(_)
            | PropertyValue::Color(_)
            | PropertyValue::Transform(_)
            | PropertyValue::PointList(_)
            | PropertyValue::F32List(_)
            | PropertyValue::Gradient(_)
    )
}

pub(super) fn resolve_target_label(
    timeline: &Timeline,
    target: &[TargetSegment],
    env: &Environment,
) -> Option<String> {
    let mut resolved = Vec::with_capacity(target.len());
    for segment in target {
        match segment {
            TargetSegment::Static(label) => resolved.push(label.clone()),
            TargetSegment::Indexed { base, index } => {
                let Ok(Value::Num(index)) = evaluate_expr(index, env) else {
                    // The ordinary build path diagnoses a non-constant or
                    // invalid index; a dynamic modifier target is not a
                    // compile-time keyframe and needs no mount hold here.
                    return None;
                };
                if !index.is_finite() || index < 0.0 || index != index.floor() {
                    return None;
                }
                let index = index as usize;
                let indexed = match env.get_path(base) {
                    Some(Value::ActorRef(actor)) => Some(actor.indexed(index)),
                    Some(Value::List(items)) => items.get(index).and_then(|item| match item {
                        Value::ActorRef(actor) => Some(actor.clone()),
                        _ => None,
                    }),
                    _ => None,
                };
                if let Some(actor) = indexed {
                    let authored_prefix = resolved.join(".");
                    if !authored_prefix.is_empty()
                        && actor
                            .label()
                            .strip_prefix(&authored_prefix)
                            .is_some_and(|suffix| suffix.starts_with('.'))
                    {
                        resolved.clear();
                    }
                    resolved.extend(actor.label().split('.').map(str::to_string));
                } else {
                    resolved.push(animatix_syntax::ast::array_actor_label(base, index));
                }
            },
            // A broadcast target addresses many elements and is rejected inside
            // `always`; no single compile-time label exists for a mount hold.
            TargetSegment::Wildcard { .. } | TargetSegment::Slice { .. } => return None,
        }
    }

    if resolved.is_empty() {
        return None;
    }
    let authored = resolved.join(".");
    if let Some(Value::ActorRef(actor)) = env.get_path(&authored) {
        return Some(actor.label().to_string());
    }
    let segments = resolved.iter().map(String::as_str).collect::<Vec<_>>();
    timeline.world.resolve_path(&segments).or_else(|| {
        timeline
            .world
            .get_id(&authored)
            .and_then(|id| timeline.world.label(id).map(str::to_string))
    })
}

pub(super) fn is_plan_local_label(label: &str, local_roots: &[&str]) -> bool {
    local_roots.iter().any(|root| {
        if label == *root {
            return true;
        }
        let Some(suffix) = label.strip_prefix(root) else {
            return false;
        };
        suffix.starts_with('.') || is_array_suffix(suffix)
    })
}

pub(super) fn is_array_suffix(suffix: &str) -> bool {
    let Some(suffix) = suffix.strip_prefix("__") else {
        return false;
    };
    let digits = suffix.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && (digits == suffix.len() || suffix[digits..].starts_with('.'))
}
