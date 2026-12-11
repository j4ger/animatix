//! Argument binding and result validation at the user-function call boundary.
//!
//! Kept beside [`super::evaluate_user_fn_named`] so every call path — ordinary
//! functions and actor-list auto-lifting — shares one binding and one return
//! contract.

use animatix_core::callable::{ArgumentParameter, ArgumentSlot, bind_arguments};

use crate::timeline::EvalError;
use crate::timeline::env::{Environment, Value};

/// Bind evaluated arguments into parameter order, keeping omissions so the
/// definition's default expressions still apply.
pub(super) fn bind_user_fn_arguments(
    name: &str,
    params: &[crate::ast::ParamDef],
    arguments: Vec<(Option<String>, Value)>,
) -> Result<Vec<Option<Value>>, EvalError> {
    let argument_parameters = params
        .iter()
        .map(|param| ArgumentParameter {
            name: &param.name,
            variadic: false,
        })
        .collect::<Vec<_>>();
    let slots =
        bind_arguments(name, &argument_parameters, arguments).map_err(EvalError::TypeMismatch)?;
    slots
        .into_iter()
        .map(|slot| match slot {
            ArgumentSlot::Single(value) => Ok(value),
            ArgumentSlot::Variadic(_) => Err(EvalError::UnsupportedConstruct(
                "user-function parameters do not support variadic arguments".into(),
            )),
        })
        .collect()
}

/// Reject values that cannot cross a function boundary and honour the declared
/// return type.
pub(super) fn validate_user_fn_result(
    name: &str,
    return_type: Option<&crate::ast::TypeAnnotation>,
    value: &Value,
    caller_env: &Environment,
) -> Result<(), EvalError> {
    if super::contains_private_actor(value) {
        return Err(EvalError::UnsupportedConstruct(format!(
            "plan-local actor reference cannot escape function '{name}' outside a timeline plan"
        )));
    }
    if caller_env.is_frame_phase() && matches!(value, Value::TimelinePlan(_)) {
        return Err(EvalError::UnsupportedConstruct(format!(
            "function '{name}' returned a timeline plan while sampling a frame"
        )));
    }
    if let Some(return_type) = return_type {
        let expected = crate::timeline::callable::type_annotation_to_callable(return_type);
        crate::timeline::callable::validate_value(
            &expected,
            value,
            &format!("return value of '{name}'"),
        )?;
    }
    Ok(())
}
