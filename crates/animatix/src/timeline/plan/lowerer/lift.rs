//! Actor-list auto-lifting for user-defined timeline functions.

use super::{ActorRef, Environment, EvalError, PlanDuration, PlanOp, Stmt, TimelinePlan, Value};

/// Auto-lift a user-defined timeline function over a list bound to its first
/// `Actor` parameter.
///
/// A timeline function (no return annotation, or `-> Timeline`) whose first
/// parameter is a single `Actor` runs once per list element when it receives a
/// list. Declaring the parameter as `List<Actor>` opts out and passes the list
/// through unchanged; so does any non-timeline function.
///
/// Returns `None` when the call is not a lift, so the ordinary call path keeps
/// its semantics.
#[allow(clippy::too_many_arguments)]
pub(crate) fn auto_lift_timeline_fn(
    name: &str,
    params: &[crate::ast::ParamDef],
    return_type: Option<&crate::ast::TypeAnnotation>,
    body: &[Stmt],
    bound: &[Option<Value>],
    caller_env: &Environment,
    function_context: Option<&std::sync::Arc<crate::module::FunctionContext>>,
    definition_path: Option<&std::path::Path>,
    component_scope: Option<&std::sync::Arc<crate::timeline::env::ComponentMethodScope>>,
    points: Option<crate::timeline::modifier_runtime::ir::GeometryLookup<'_>>,
) -> Result<Option<Value>, EvalError> {
    let Some(targets) = actor_lift_targets(name, params, return_type, bound)? else {
        return Ok(None);
    };
    if targets.is_empty() {
        return Ok(Some(Value::TimelinePlan(std::sync::Arc::new(TimelinePlan::from_ops(
            Vec::new(),
        )))));
    }
    let mut children = Vec::with_capacity(targets.len());
    for target in &targets {
        let mut per_target = bound.to_vec();
        per_target[0] = Some(Value::ActorRef(target.clone()));
        let value = crate::timeline::fn_eval::evaluate_user_fn_body(
            name,
            params,
            body,
            per_target,
            caller_env,
            function_context,
            definition_path,
            component_scope,
            points,
        )?;
        let Value::TimelinePlan(plan) = value else {
            return Err(EvalError::TypeMismatch(format!(
                "auto-lifted timeline function '{name}' must return a timeline, got {value:?}"
            )));
        };
        children.push(plan);
    }
    // Parallel composition reuses the stagger primitive with a zero interval:
    // every child mounts at the same local offset and `infer_ops_extent` /
    // `mount_plan_operations` report the maximum child extent.
    let plan = TimelinePlan::from_ops(vec![PlanOp::Stagger {
        interval: PlanDuration::default(),
        children: children.into(),
    }]);
    Ok(Some(Value::TimelinePlan(std::sync::Arc::new(plan))))
}

/// Whether this call lifts, and the actor targets it would run for.
fn actor_lift_targets(
    name: &str,
    params: &[crate::ast::ParamDef],
    return_type: Option<&crate::ast::TypeAnnotation>,
    bound: &[Option<Value>],
) -> Result<Option<Vec<ActorRef>>, EvalError> {
    let Some(first) = params.first() else {
        return Ok(None);
    };
    let returns_timeline = match return_type {
        None => true,
        Some(annotation) => {
            crate::timeline::callable::type_annotation_to_callable(annotation)
                == animatix_core::callable::CallableType::Timeline
        },
    };
    if !returns_timeline {
        return Ok(None);
    }
    let Some(declared) = &first.param_type else {
        return Ok(None);
    };
    if crate::timeline::callable::type_annotation_to_callable(declared)
        != animatix_core::callable::CallableType::Actor
    {
        return Ok(None);
    }
    let Some(Some(Value::List(items))) = bound.first() else {
        return Ok(None);
    };
    let subject = format!("auto-lifted target of '{name}'");
    let mut targets = Vec::with_capacity(items.len());
    for item in items.iter() {
        let value = crate::timeline::callable::coerce_value(
            &animatix_core::callable::CallableType::Actor,
            item.clone(),
            &subject,
        )?;
        let Value::ActorRef(actor) = value else {
            return Err(EvalError::TypeMismatch(format!(
                "{subject} expects an actor reference, got {value:?}"
            )));
        };
        targets.push(actor);
    }
    Ok(Some(targets))
}
