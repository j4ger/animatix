//! Evaluation of ordinary user functions (`fn f(...) -> T`).
//!
//! Function bodies use their defining module's lexical environment with host
//! globals and frame inputs shared explicitly, while caller-local bindings stay
//! out of scope. Returned timeline plans remain inert until their caller mounts
//! them into a timeline.
//!
//! A timeline function whose first parameter is a single `Actor` auto-lifts
//! over an actor list; see
//! [`crate::timeline::plan_lowerer::auto_lift_timeline_fn`].

use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;

use block::{Flow, exec_block};
use call_boundary::{bind_user_fn_arguments, validate_user_fn_result};
use component_methods::seed_component_methods;
use module_env::function_module_environment;

use crate::ast::Stmt;
use crate::timeline::env::{Environment, Value};
use crate::timeline::{EvalError, utils};

mod block;
mod call_boundary;
mod component_methods;
mod ident_refs;
mod module_env;

pub(crate) use component_methods::{
    bind_component_method_receiver, bind_component_method_values, component_method_scope,
    component_user_function_value,
};
pub(crate) use module_env::{
    collect_user_fns, context_from_ast, context_from_ast_at, user_function_value,
};

thread_local! {
    static USER_FN_DEPTH: Cell<usize> = const { Cell::new(0) };
}

struct UserFnDepthGuard;

const MAX_USER_FN_DEPTH: usize = 32;

impl UserFnDepthGuard {
    fn enter(name: &str) -> Result<Self, EvalError> {
        USER_FN_DEPTH.with(|depth| {
            let current = depth.get();
            if current >= MAX_USER_FN_DEPTH {
                return Err(EvalError::UnsupportedConstruct(format!(
                    "user function call depth exceeded {MAX_USER_FN_DEPTH} while evaluating '{name}'"
                )));
            }
            depth.set(current + 1);
            Ok(Self)
        })
    }
}

impl Drop for UserFnDepthGuard {
    fn drop(&mut self) {
        USER_FN_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// Evaluate a user function with ordered positional and named arguments.
pub(crate) fn evaluate_user_fn_named(
    name: &str,
    params: &[crate::ast::ParamDef],
    return_type: Option<&crate::ast::TypeAnnotation>,
    body: &[Stmt],
    arguments: Vec<(Option<String>, Value)>,
    caller_env: &Environment,
    function_context: Option<&Arc<crate::module::FunctionContext>>,
    definition_path: Option<&Path>,
    component_scope: Option<&Arc<crate::timeline::env::ComponentMethodScope>>,
    points: Option<crate::timeline::modifier_runtime::ir::GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let _depth = UserFnDepthGuard::enter(name)?;
    let bound = bind_user_fn_arguments(name, params, arguments)?;
    let value = match crate::timeline::plan_lowerer::auto_lift_timeline_fn(
        name,
        params,
        return_type,
        body,
        &bound,
        caller_env,
        function_context,
        definition_path,
        component_scope,
        points,
    )? {
        Some(value) => value,
        None => evaluate_user_fn_body(
            name,
            params,
            body,
            bound,
            caller_env,
            function_context,
            definition_path,
            component_scope,
            points,
        )?,
    };
    validate_user_fn_result(name, return_type, &value, caller_env)?;
    Ok(value)
}

/// Execute one user-function body with pre-bound arguments.
#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_user_fn_body(
    name: &str,
    params: &[crate::ast::ParamDef],
    body: &[Stmt],
    mut bound: Vec<Option<Value>>,
    caller_env: &Environment,
    function_context: Option<&Arc<crate::module::FunctionContext>>,
    definition_path: Option<&Path>,
    component_scope: Option<&Arc<crate::timeline::env::ComponentMethodScope>>,
    points: Option<crate::timeline::modifier_runtime::ir::GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let mut local = if let (Some(context), Some(path)) = (function_context, definition_path) {
        function_module_environment(context, path, caller_env, params, body, component_scope)?
    } else {
        let mut local = caller_env.clone();
        local.set_function_context(
            function_context.cloned().or_else(|| caller_env.function_context.clone()),
        );
        seed_component_methods(&mut local, component_scope, function_context.cloned());
        local.set_active_component_scope(component_scope.cloned());
        local
    };
    local.push_let_scope([]);
    if let Some(scope) = component_scope
        && let Some(captures) = scope.component_captures.get(name)
    {
        for capture in captures {
            if let Some(value) = scope
                .captured_values
                .get(name)
                .and_then(|values| values.get(capture))
                .cloned()
                .or_else(|| caller_env.get(capture))
            {
                local.set_let_binding(capture, value);
            }
        }
    }
    if let Some((name, index)) = component_scope.and_then(|scope| scope.bound_index.as_ref()) {
        local.set_let_binding(name, Value::Num(*index as f64));
    }
    let eval_result = (|| {
        for (index, param) in params.iter().enumerate() {
            let mut value = if let Some(value) = bound[index].take() {
                value
            } else if let Some(default) = &param.default {
                utils::evaluate_expr_with_points(default, &local, points)?
            } else {
                return Err(EvalError::TypeMismatch(format!(
                    "function '{name}' is missing argument for parameter '{}'",
                    param.name
                )));
            };
            if let Some(expected) = &param.param_type {
                let expected = crate::timeline::callable::type_annotation_to_callable(expected);
                value = crate::timeline::callable::coerce_value(
                    &expected,
                    value,
                    &format!("parameter '{}' of '{name}'", param.name),
                )?;
            }
            local.set_let_binding(&param.name, value);
            if param.name == "t" {
                local.set_authored_t_binding(true);
            }
        }

        if let Some(actor) = component_scope.and_then(|scope| scope.bound_actor.as_ref())
            && !params.iter().any(|param| param.name == "self")
        {
            local.set_let_binding("self", Value::ActorRef(actor.clone()));
        }

        match exec_block(body, &mut local, points)? {
            Flow::Return(value) => Ok(value),
            Flow::Continue => Ok(Value::Unit),
        }
    })();
    local.pop_let_scope();
    eval_result
}

fn contains_private_actor(value: &Value) -> bool {
    match value {
        Value::ActorRef(reference) => !reference.is_caller(),
        Value::List(items) => items.iter().any(contains_private_actor),
        Value::Object(_, fields) => fields.values().any(contains_private_actor),
        _ => false,
    }
}
