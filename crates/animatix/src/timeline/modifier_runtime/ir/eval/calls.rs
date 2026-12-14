use super::{CompiledExpr, GeometryLookup, evaluate_with_geometry, load_env};
use crate::timeline::{Environment, EvalError, Value};

pub(super) fn evaluate_named_call_arguments(
    name: &str,
    arguments: &[(Option<String>, CompiledExpr)],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Vec<(Option<String>, Value)>, EvalError> {
    evaluate_named_call_arguments_with_offset(name, arguments, env, geometry, 0)
}

fn evaluate_named_call_arguments_with_offset(
    name: &str,
    arguments: &[(Option<String>, CompiledExpr)],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
    positional_offset: usize,
) -> Result<Vec<(Option<String>, Value)>, EvalError> {
    let unqualified = name.strip_prefix("std::").unwrap_or(name);
    let function = if name.starts_with("std::") {
        env.get(name)
    } else {
        env.get(name).or_else(|| env.get(unqualified))
    };
    if let Some(Value::UserFn { params, .. }) = function {
        let params = params
            .iter()
            .map(|param| {
                (
                    param.name.clone(),
                    param
                        .param_type
                        .as_ref()
                        .map(crate::timeline::callable::type_annotation_to_callable),
                    false,
                )
            })
            .collect::<Vec<_>>();
        return evaluate_arguments_with_params_offset(
            arguments,
            &params,
            env,
            geometry,
            positional_offset,
        );
    }
    let descriptor = env.callable_descriptor(name).or_else(|| env.callable_descriptor(unqualified));
    let params: Vec<(String, Option<animatix_core::callable::CallableType>, bool)> = descriptor
        .map(|descriptor| {
            descriptor
                .params
                .iter()
                .map(|param| (param.name.clone(), Some(param.ty.clone()), param.variadic))
                .collect()
        })
        .unwrap_or_default();
    evaluate_arguments_with_params_offset(arguments, &params, env, geometry, positional_offset)
}

pub(super) fn evaluate_member_call(
    receiver: Value,
    name: &str,
    arguments: &[(Option<String>, CompiledExpr)],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    if let Value::FluentResources(messages) = &receiver {
        let arguments = evaluate_named_call_arguments("<message>", arguments, env, geometry)?;
        return messages.format(name, &arguments);
    }
    if let Value::ActorRef(actor) = &receiver {
        if let Some(method) = env.component_method_for_actor(actor, name) {
            if !component_method_is_visible(&method, name, env) {
                return Err(EvalError::UnsupportedMethod(format!(
                    "component method '{name}' is private"
                )));
            }
            let method = if env.is_frame_phase() {
                method
            } else {
                crate::timeline::fn_eval::bind_component_method_receiver(method, actor)
            };
            let values = evaluate_value_call_arguments(&method, arguments, env, geometry)?;
            return crate::timeline::utils::call_with_points(method, values, name, env, geometry);
        }

        if callable_has_actor_receiver(name, env) {
            let mut values =
                evaluate_named_call_arguments_with_offset(name, arguments, env, geometry, 1)?;
            values.insert(0, (None, Value::ActorRef(actor.clone())));
            return crate::timeline::utils::evaluate_call_arguments(name, values, env, geometry);
        }
    }

    if let Value::Object(_, fields) = &receiver
        && let Some(callable) = fields.get(name)
    {
        if !matches!(
            callable,
            Value::NativeFn(_)
                | Value::RegisteredFn { .. }
                | Value::UserFn { .. }
                | Value::Closure(..)
        ) {
            return Err(EvalError::TypeMismatch(format!(
                "'{name}' is a property; read it without parentheses"
            )));
        }
        let values = evaluate_value_call_arguments(callable, arguments, env, geometry)?;
        return crate::timeline::utils::call_with_points(
            callable.clone(),
            values,
            name,
            env,
            geometry,
        );
    }

    let values = evaluate_named_call_arguments("<method>", arguments, env, geometry)?;
    // The two-argument native helpers also serve actor positions inside Graph.
    // Scene space is explicit so those positions are still transformed once.
    if matches!(name, "map" | "map_inverse")
        && values.iter().any(|(name, _)| name.as_deref() == Some("space"))
        && let Some(geometry) = geometry
        && let Value::ActorRef(actor) = &receiver
        && let Some(id) = actor.entity_id()
    {
        let frame = geometry.render_frame();
        if let Some(result) = geometry.timeline.map_graph_point(id, name, &values, &frame) {
            return result;
        }
    }
    crate::timeline::utils::evaluate_method_arguments(receiver, name, values, env)
}

fn component_method_is_visible(method: &Value, name: &str, env: &Environment) -> bool {
    let Value::UserFn {
        component_scope: Some(scope),
        ..
    } = method
    else {
        return true;
    };
    if scope.methods.get(name).is_none_or(|template| template.is_pub) {
        return true;
    }
    env.active_component_scope
        .as_ref()
        .is_some_and(|active| std::sync::Arc::ptr_eq(active, scope))
}

fn callable_has_actor_receiver(name: &str, env: &Environment) -> bool {
    use animatix_core::callable::CallableType;

    fn accepts_actor(ty: &CallableType) -> bool {
        match ty {
            CallableType::Actor => true,
            CallableType::Union(types) => types.iter().any(accepts_actor),
            _ => false,
        }
    }

    let unqualified = name.strip_prefix("std::").unwrap_or(name);
    let callable = if name.starts_with("std::") {
        env.get(name)
    } else {
        env.get(name).or_else(|| env.get(unqualified))
    };
    match callable {
        Some(Value::UserFn { params, .. }) => params
            .first()
            .and_then(|param| param.param_type.as_ref())
            .map(crate::timeline::callable::type_annotation_to_callable)
            .is_some_and(|ty| accepts_actor(&ty)),
        Some(Value::RegisteredFn { descriptor, .. }) => {
            descriptor.params.first().is_some_and(|param| accepts_actor(&param.ty))
        },
        _ => env
            .callable_descriptor(name)
            .or_else(|| env.callable_descriptor(unqualified))
            .and_then(|descriptor| descriptor.params.first())
            .is_some_and(|param| accepts_actor(&param.ty)),
    }
}

pub(super) fn evaluate_value_call_arguments(
    callee: &Value,
    arguments: &[(Option<String>, CompiledExpr)],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Vec<(Option<String>, Value)>, EvalError> {
    if let Value::UserFn { params, .. } = callee {
        let params = params
            .iter()
            .map(|param| {
                (
                    param.name.clone(),
                    param
                        .param_type
                        .as_ref()
                        .map(crate::timeline::callable::type_annotation_to_callable),
                    false,
                )
            })
            .collect::<Vec<_>>();
        evaluate_arguments_with_params(arguments, &params, env, geometry)
    } else if let Value::RegisteredFn { descriptor, .. } = callee {
        let params = descriptor
            .params
            .iter()
            .map(|param| (param.name.clone(), Some(param.ty.clone()), param.variadic))
            .collect::<Vec<_>>();
        evaluate_arguments_with_params(arguments, &params, env, geometry)
    } else {
        evaluate_arguments_with_params(arguments, &[], env, geometry)
    }
}

fn evaluate_arguments_with_params(
    arguments: &[(Option<String>, CompiledExpr)],
    params: &[(String, Option<animatix_core::callable::CallableType>, bool)],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Vec<(Option<String>, Value)>, EvalError> {
    evaluate_arguments_with_params_offset(arguments, params, env, geometry, 0)
}

fn evaluate_arguments_with_params_offset(
    arguments: &[(Option<String>, CompiledExpr)],
    params: &[(String, Option<animatix_core::callable::CallableType>, bool)],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
    positional_offset: usize,
) -> Result<Vec<(Option<String>, Value)>, EvalError> {
    let mut positional_index = positional_offset;
    arguments
        .iter()
        .map(|(name, expression)| {
            let param_index = if let Some(name) = name {
                params.iter().position(|(param_name, _, _)| param_name == name)
            } else {
                let index = (positional_index < params.len()).then_some(positional_index);
                if index.is_some() && !params[positional_index].2 {
                    positional_index += 1;
                }
                index
            };
            let expected = param_index
                .and_then(|index| params.get(index))
                .and_then(|(_, ty, _)| ty.as_ref());
            let value = evaluate_argument(expression, expected, env, geometry)?;
            Ok((name.clone(), value))
        })
        .collect()
}

fn evaluate_argument(
    expression: &CompiledExpr,
    expected: Option<&animatix_core::callable::CallableType>,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    use animatix_core::callable::CallableType as T;
    if let CompiledExpr::LoadEnv(symbol) = expression
        && expected.is_some_and(argument_accepts_color)
        && env.get_path(symbol).is_none()
        && let Some(color) = animatix_syntax::typing::named_color_rgba(symbol)
    {
        return Ok(Value::Color(color));
    }
    match (expected, expression) {
        (Some(expected), CompiledExpr::LoadEnv(label)) if argument_accepts_actor(expected) => {
            if actor_list_element(expected).is_some()
                && let Ok(Value::List(items)) = load_env(label, env)
            {
                return Ok(Value::List(items));
            }
            return actor_reference_value(label, env);
        },
        (Some(expected), CompiledExpr::MakeList(items))
            if actor_list_element(expected).is_some() =>
        {
            let inner = actor_list_element(expected).expect("guard checked");
            let items = items
                .iter()
                .map(|item| evaluate_argument(item, Some(inner), env, geometry))
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(Value::List(items.into()));
        },
        (Some(T::Enum(_)), CompiledExpr::LoadEnv(symbol)) if env.get_path(symbol).is_none() => {
            return Ok(Value::Str(symbol.clone()));
        },
        (Some(T::Union(types)), CompiledExpr::LoadEnv(symbol))
            if types.iter().any(|ty| matches!(ty, T::Enum(_)))
                && env.get_path(symbol).is_none() =>
        {
            return Ok(Value::Str(symbol.clone()));
        },
        (Some(T::Easing), CompiledExpr::LoadEnv(symbol)) => match env.get_path(symbol) {
            Some(Value::Easing(easing)) => return Ok(Value::Easing(easing)),
            Some(Value::NativeFn(_) | Value::RegisteredFn { .. }) | None => {
                if let Some(easing) = crate::easing::parse_easing_name(symbol) {
                    return Ok(Value::Easing(easing));
                }
            },
            Some(_) => {}, // Explicit lexical values keep their own type.
        },
        _ => {},
    }
    evaluate_with_geometry(expression, env, geometry)
}

fn argument_accepts_color(ty: &animatix_core::callable::CallableType) -> bool {
    use animatix_core::callable::CallableType as T;
    match ty {
        T::Color => true,
        T::Union(types) => types.iter().any(argument_accepts_color),
        _ => false, // Other parameter kinds do not interpret color literals.
    }
}

/// Whether a parameter accepts an actor reference, directly or through a union
/// such as the timeline `Actor | List<Actor>` target contract.
fn argument_accepts_actor(ty: &animatix_core::callable::CallableType) -> bool {
    use animatix_core::callable::CallableType as T;
    match ty {
        T::Actor => true,
        T::Union(types) => types.iter().any(argument_accepts_actor),
        _ => false, // Other parameter kinds are not actor references.
    }
}

/// The element type of an accepted actor list, if the parameter takes one.
fn actor_list_element(
    ty: &animatix_core::callable::CallableType,
) -> Option<&animatix_core::callable::CallableType> {
    use animatix_core::callable::CallableType as T;
    match ty {
        T::List(inner) if matches!(inner.as_ref(), T::Actor) => Some(inner),
        T::Union(types) => types.iter().find_map(actor_list_element),
        _ => None, // Other parameter kinds do not take an actor list.
    }
}

fn actor_reference_value(label: &str, env: &Environment) -> Result<Value, EvalError> {
    match load_env(label, env) {
        Ok(Value::ActorRef(reference)) => Ok(Value::ActorRef(reference)),
        Ok(value) => Err(EvalError::TypeMismatch(format!(
            "actor parameter expects an actor reference, got {value:?} for '{label}'"
        ))),
        Err(_) => Ok(Value::ActorRef(crate::timeline::plan_value::ActorRef::caller(label))),
    }
}
