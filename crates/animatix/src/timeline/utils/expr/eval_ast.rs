//! Direct AST expression evaluator for non-const host, closure, plan, and
//! object expressions. Replaces the legacy `CompiledExpr` compilation and
//! interpretation path in `utils::expr`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use smallvec::SmallVec;

use super::call::{
    call_with_points, evaluate_call_arguments, evaluate_call_value, evaluate_method_arguments,
};
use super::closure_capture::capture_closure_env;
use crate::ast::{BinaryOp, CallArgument, Expr, MatchPattern, PlanBody, Property, Stmt, UnaryOp};
use crate::timeline::callout_geometry::env_anchor_point;
use crate::timeline::modifiers::geometry::{GeometryLookup, load_env};
use crate::timeline::{ActorPoint, Environment, EvalError, Value};

pub(super) fn eval_ast(
    expr: &Expr,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    match expr {
        Expr::Num(n) => Ok(Value::Num(*n)),
        Expr::Percent(n) => Ok(Value::Num(*n / 100.0)),
        Expr::Angle(n) => Ok(Value::Num(n.to_radians())),
        Expr::Str(s) => Ok(Value::Str(s.clone())),
        Expr::Color(rgba) => Ok(Value::Color(rgba.map(|c| f64::from(c) / 255.0))),
        Expr::Bool(b) => Ok(Value::Bool(*b)),
        Expr::Null => Ok(Value::Null),
        Expr::Duration(seconds) => Ok(Value::Duration(*seconds)),
        Expr::Unit => Ok(Value::Unit),
        Expr::Ident(name) => load_env(name, env),
        Expr::Path(parts) => eval_static_path(parts, env, geometry),
        Expr::QualifiedPath(parts) => load_env(&parts.join("::"), env),
        Expr::Field(receiver, field) => eval_field(receiver, field, env, geometry),
        Expr::Tuple(items) => eval_make_vec(items, env, geometry),
        Expr::List(items) => {
            let values = items
                .iter()
                .map(|item| eval_ast(item, env, geometry))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Value::List(values.into()))
        },
        Expr::Unary(op, inner) => eval_unary(op, inner, env, geometry),
        Expr::Binary(left, op, right) => eval_binary(left, op, right, env, geometry),
        Expr::Conditional(cond, then_expr, else_expr) => {
            if eval_ast(cond, env, geometry)?.is_truthy() {
                eval_ast(then_expr, env, geometry)
            } else {
                eval_ast(else_expr, env, geometry)
            }
        },
        Expr::Call(callee, args) => eval_call(callee, args, env, geometry),
        Expr::Index(container, index) => eval_index(container, index, env, geometry),
        Expr::Closure(params, body) => Ok(Value::Closure(
            params.clone(),
            Arc::new((**body).clone()),
            capture_closure_env(params, body, env),
        )),
        Expr::LetChain(bindings, tail) => eval_let_chain(bindings, tail, env, geometry),
        Expr::Match(scrutinee, arms) => eval_match(scrutinee, arms, env, geometry),
        Expr::Construct(name, props) => eval_construct(name, props, env, geometry),
        Expr::Timeline(plan_body) => eval_plan(plan_body, "timeline", env),
        Expr::Sequence(plan_body) => {
            let source = vec![Stmt::Sequence {
                body: plan_body.statements.clone(),
                span: None,
            }];
            let wrapped = PlanBody {
                statements: source,
                instance_methods: plan_body.instance_methods.clone(),
            };
            eval_plan(&wrapped, "sequence", env)
        },
        Expr::Stagger { modifiers, plan } => {
            let source = vec![Stmt::Stagger {
                modifiers: modifiers.clone(),
                body: plan.statements.clone(),
                span: None,
            }];
            let wrapped = PlanBody {
                statements: source,
                instance_methods: plan.instance_methods.clone(),
            };
            eval_plan(&wrapped, "stagger", env)
        },
    }
}

fn eval_plan(plan_body: &PlanBody, kind: &str, env: &Environment) -> Result<Value, EvalError> {
    if env.is_frame_phase() {
        return Err(EvalError::UnsupportedConstruct(format!(
            "{kind} plans can only be created during build"
        )));
    }
    Ok(Value::TimelinePlan(Arc::new(
        crate::timeline::plan_value::TimelinePlan::capture_plan_body(plan_body.clone(), env),
    )))
}

fn eval_unary(
    op: &UnaryOp,
    inner: &Expr,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    if *op == UnaryOp::Ref {
        if let Some(parts) = static_access_parts(inner)
            && let [label, prop] = parts.as_slice()
        {
            return Ok(Value::PropRef {
                label: label.clone(),
                prop: prop.clone(),
            });
        }
        return Err(EvalError::TypeMismatch(
            "& expects a two-segment path: &actor.prop".to_string(),
        ));
    }
    let value = eval_ast(inner, env, geometry)?;
    match (op, value) {
        (UnaryOp::Neg, Value::Num(n)) => Ok(Value::Num(-n)),
        (UnaryOp::Neg, Value::Duration(s)) => Ok(Value::Duration(-s)),
        (UnaryOp::Neg, Value::Vec2([x, y])) => Ok(Value::Vec2([-x, -y])),
        (UnaryOp::Neg, Value::Vec3([x, y, z])) => Ok(Value::Vec3([-x, -y, -z])),
        (UnaryOp::Not, value) => Ok(Value::Bool(!value.is_truthy())),
        (UnaryOp::Neg, value) => Err(EvalError::TypeMismatch(format!(
            "unary '-' expects Num, Duration, Vec2, or Vec3, got {value:?}"
        ))),
        (UnaryOp::Ref, _) => unreachable!("handled above"),
    }
}

fn eval_binary(
    left: &Expr,
    op: &BinaryOp,
    right: &Expr,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let left_val = eval_ast(left, env, geometry)?;
    match op {
        BinaryOp::And if !left_val.is_truthy() => return Ok(Value::Bool(false)),
        BinaryOp::Or if left_val.is_truthy() => return Ok(Value::Bool(true)),
        _ => {},
    }
    let right_val = eval_ast(right, env, geometry)?;
    crate::timeline::eval_shared::eval_binary_op(left_val, op, right_val)
}

fn eval_field(
    receiver: &Expr,
    field: &str,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    if let Some(mut parts) = static_access_parts(receiver) {
        parts.push(field.to_string());
        return eval_static_path(&parts, env, geometry);
    }
    let base = eval_ast(receiver, env, geometry)?;
    read_value_field(base, field, env, geometry)
}

fn read_value_field(
    base: Value,
    field: &str,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    match base {
        Value::FluentResources(messages) => messages.format(field, &[]),
        Value::ActorRef(actor) => {
            if let Some(point) = ActorPoint::named(field)
                && let Some(position) = geometry.and_then(|g| g.actor_point(&actor, point))
            {
                return Ok(Value::Vec2([position.x, position.y]));
            }
            if env.is_frame_phase() {
                actor.child_resolved(field).map(Value::ActorRef).ok_or_else(|| {
                    EvalError::UnsupportedConstruct(format!(
                        "actor member '{field}' was not resolved during build"
                    ))
                })
            } else {
                let child = actor.child(field);
                Ok(env.get_path(child.label()).unwrap_or(Value::ActorRef(child)))
            }
        },
        value => value
            .read_field(field)
            .ok_or_else(|| EvalError::TypeMismatch(format!("value has no field '{field}'"))),
    }
}

fn split_anchor_path(parts: &[String]) -> Option<(String, ActorPoint)> {
    let (field, actor) = parts.split_last()?;
    if actor.is_empty() || actor[0] == "scene" {
        return None;
    }
    let anchor = ActorPoint::named(field)?;
    Some((actor.join("."), anchor))
}

fn eval_static_path(
    parts: &[String],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    if let Some((actor, anchor)) = split_anchor_path(parts) {
        return eval_actor_point(&actor, anchor, env, geometry);
    }
    if let Some((field, receiver)) = parts.split_last()
        && matches!(field.as_str(), "x" | "y")
        && let Some((actor, anchor)) = split_anchor_path(receiver)
    {
        let point = eval_actor_point(&actor, anchor, env, geometry)?;
        return read_value_field(point, field, env, geometry);
    }
    load_env(&parts.join("."), env)
}

fn eval_actor_point(
    actor: &str,
    anchor: ActorPoint,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    if let Some(geometry) = geometry
        && let Ok(Value::ActorRef(reference)) = load_env(actor, env)
        && let Some(position) = geometry.actor_point(&reference, anchor)
    {
        return Ok(Value::Vec2([position.x, position.y]));
    }
    if let Some(Value::FluentResources(messages)) = env.get(actor) {
        return messages.format(anchor.as_str(), &[]);
    }
    let name = format!("{actor}.{}", anchor.as_str());
    if let Some(value) = env.get_path(&name) {
        return Ok(value);
    }
    if let ActorPoint::Bounds(bounds) = anchor
        && let Some(point) = env_anchor_point(env, actor, bounds)
    {
        return Ok(Value::Vec2(point));
    }
    Err(EvalError::UndefinedVariable(name))
}

fn eval_construct(
    name: &str,
    props: &[Property],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let fields = props
        .iter()
        .map(|prop| eval_ast(&prop.value, env, geometry).map(|v| (prop.name.clone(), v)))
        .collect::<Result<HashMap<_, _>, _>>()?;
    Ok(Value::Object(name.to_string(), fields.into()))
}

fn eval_call(
    callee: &Expr,
    args: &[CallArgument],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    if let Expr::Field(receiver, field) = callee {
        let receiver = eval_ast(receiver, env, geometry)?;
        return evaluate_member_call(receiver, field, args, env, geometry);
    }
    if let Some(name) = static_callee_name(callee) {
        if args.iter().all(|a| a.name.is_none())
            && let Some(builtin) = canonical_builtin_name(&name)
        {
            return eval_call_builtin(&name, builtin, args, env, geometry);
        }
        if let Some((root, key)) = name.split_once('.')
            && let Some(Value::FluentResources(messages)) = env.get(root)
        {
            let arguments = evaluate_named_call_arguments("<message>", args, env, geometry)?;
            return messages.format(key, &arguments);
        }
        let arg_values = evaluate_named_call_arguments(&name, args, env, geometry)?;
        return evaluate_call_arguments(&name, arg_values, env, geometry);
    }
    let callee_val = if let Expr::Index(container, index) = callee {
        let (container, index) = evaluate_index_operands(container, index, env, geometry)?;
        if let (Value::FluentResources(messages), Value::Str(key)) = (&container, &index) {
            let arguments = evaluate_named_call_arguments("<message>", args, env, geometry)?;
            return messages.format(key, &arguments);
        }
        index_value(container, index, env)?
    } else {
        eval_ast(callee, env, geometry)?
    };
    let arg_values = evaluate_value_call_arguments(&callee_val, args, env, geometry)?;
    call_with_points(callee_val, arg_values, "<call>", env, geometry)
}

fn eval_call_builtin(
    raw_name: &str,
    builtin: &'static str,
    args: &[CallArgument],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let vals: SmallVec<[Value; 4]> = args
        .iter()
        .map(|arg| eval_ast(&arg.value, env, geometry))
        .collect::<Result<_, _>>()?;
    let shadowed = !raw_name.starts_with("std::")
        && env.get(builtin).is_some()
        && !crate::timeline::builtins::is_standard_callable(builtin, env);
    if vals.iter().any(|v| !matches!(v, Value::Num(_))) || shadowed {
        return evaluate_call_value(raw_name, vals.into_vec(), env);
    }
    crate::timeline::eval_shared::eval_builtin_fn(builtin, &vals)
}

fn evaluate_member_call(
    receiver: Value,
    name: &str,
    arguments: &[CallArgument],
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
            return call_with_points(method, values, name, env, geometry);
        }
        if callable_has_actor_receiver(name, env) {
            let mut values =
                evaluate_named_call_arguments_with_offset(name, arguments, env, geometry, 1)?;
            values.insert(0, (None, Value::ActorRef(actor.clone())));
            return evaluate_call_arguments(name, values, env, geometry);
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
        return call_with_points(callable.clone(), values, name, env, geometry);
    }
    let values = evaluate_named_call_arguments("<method>", arguments, env, geometry)?;
    if matches!(name, "map" | "map_inverse")
        && values.iter().any(|(n, _)| n.as_deref() == Some("space"))
        && let Some(geometry) = geometry
        && let Value::ActorRef(actor) = &receiver
        && let Some(id) = actor.entity_id()
    {
        let frame = geometry.render_frame();
        if let Some(result) = geometry.timeline.map_graph_point(id, name, &values, &frame) {
            return result;
        }
    }
    evaluate_method_arguments(receiver, name, values, env)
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
        .is_some_and(|active| Arc::ptr_eq(active, scope))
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

fn evaluate_named_call_arguments(
    name: &str,
    arguments: &[CallArgument],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Vec<(Option<String>, Value)>, EvalError> {
    evaluate_named_call_arguments_with_offset(name, arguments, env, geometry, 0)
}

fn evaluate_named_call_arguments_with_offset(
    name: &str,
    arguments: &[CallArgument],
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
        let params: Vec<_> = params
            .iter()
            .map(|p| {
                (
                    p.name.clone(),
                    p.param_type
                        .as_ref()
                        .map(crate::timeline::callable::type_annotation_to_callable),
                    false,
                )
            })
            .collect();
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
        .map(|d| {
            d.params
                .iter()
                .map(|p| (p.name.clone(), Some(p.ty.clone()), p.variadic))
                .collect()
        })
        .unwrap_or_default();
    evaluate_arguments_with_params_offset(arguments, &params, env, geometry, positional_offset)
}

fn evaluate_value_call_arguments(
    callee: &Value,
    arguments: &[CallArgument],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Vec<(Option<String>, Value)>, EvalError> {
    if let Value::UserFn { params, .. } = callee {
        let params: Vec<_> = params
            .iter()
            .map(|p| {
                (
                    p.name.clone(),
                    p.param_type
                        .as_ref()
                        .map(crate::timeline::callable::type_annotation_to_callable),
                    false,
                )
            })
            .collect();
        evaluate_arguments_with_params_offset(arguments, &params, env, geometry, 0)
    } else if let Value::RegisteredFn { descriptor, .. } = callee {
        let params: Vec<_> = descriptor
            .params
            .iter()
            .map(|p| (p.name.clone(), Some(p.ty.clone()), p.variadic))
            .collect();
        evaluate_arguments_with_params_offset(arguments, &params, env, geometry, 0)
    } else {
        evaluate_arguments_with_params_offset(arguments, &[], env, geometry, 0)
    }
}

fn evaluate_arguments_with_params_offset(
    arguments: &[CallArgument],
    params: &[(String, Option<animatix_core::callable::CallableType>, bool)],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
    positional_offset: usize,
) -> Result<Vec<(Option<String>, Value)>, EvalError> {
    let mut positional_index = positional_offset;
    arguments
        .iter()
        .map(|arg| {
            let param_index = if let Some(name) = &arg.name {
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
            let value = evaluate_argument(&arg.value, expected, env, geometry)?;
            Ok((arg.name.clone(), value))
        })
        .collect()
}

pub(crate) fn matches_enum_variant(
    ty: Option<&animatix_core::callable::CallableType>,
    name: &str,
) -> bool {
    use animatix_core::callable::CallableType as T;
    match ty {
        Some(T::Enum(variants)) => variants.iter().any(|v| v == name),
        Some(T::Union(types)) => types.iter().any(|part| matches_enum_variant(Some(part), name)),
        _ => false,
    }
}

fn strict_enum_variants(ty: Option<&animatix_core::callable::CallableType>) -> Option<Vec<&str>> {
    use animatix_core::callable::CallableType as T;
    match ty {
        Some(T::Enum(variants)) => Some(variants.iter().map(String::as_str).collect()),
        Some(T::Union(types)) => {
            if types.iter().any(|part| matches!(part, T::Str)) {
                return None;
            }
            let collected: Vec<&str> = types
                .iter()
                .filter_map(|part| strict_enum_variants(Some(part)))
                .flatten()
                .collect();
            (!collected.is_empty()).then_some(collected)
        },
        _ => None,
    }
}

fn enum_str_literal_error(raw: &str, variants: &[&str]) -> EvalError {
    let normalized = raw.replace('-', "_");
    let detail = if variants.contains(&normalized.as_str()) {
        format!("write `{normalized}` instead of \"{raw}\"")
    } else {
        format!("expected one of {}", variants.join(" | "))
    };
    EvalError::TypeMismatch(format!("enum value expects a bare identifier ({detail})"))
}

pub(crate) fn eval_enum_expr(
    expression: &Expr,
    variants: &[&str],
    env: &Environment,
) -> Result<Value, EvalError> {
    match expression {
        Expr::Str(s) => Err(enum_str_literal_error(s, variants)),
        Expr::Ident(name) => {
            if variants.contains(&name.as_str()) {
                return Ok(Value::Str(name.clone()));
            }
            if let Some(bound) = env.get_ref_excluding_canvas(name) {
                Ok(bound.clone())
            } else {
                Err(EvalError::UndefinedVariable(name.clone()))
            }
        },
        Expr::Conditional(cond, then_expr, else_expr) => {
            if eval_ast(cond, env, None)?.is_truthy() {
                eval_enum_expr(then_expr, variants, env)
            } else {
                eval_enum_expr(else_expr, variants, env)
            }
        },
        Expr::Match(scrutinee, arms) => {
            let val = eval_ast(scrutinee, env, None)?;
            for (pat, arm_expr) in arms {
                if match_pattern(&val, pat, env)? {
                    return eval_enum_expr(arm_expr, variants, env);
                }
            }
            Ok(Value::Num(0.0))
        },
        Expr::LetChain(bindings, tail) => {
            let mut pushed = 0;
            let mut result = Ok(Value::Num(0.0));
            for (name, value) in bindings {
                match eval_ast(value, env, None) {
                    Ok(v) => {
                        env.push_let_scope([(name.clone(), v)]);
                        pushed += 1;
                    },
                    Err(e) => {
                        result = Err(e);
                        break;
                    },
                }
            }
            if result.is_ok() {
                result = eval_enum_expr(tail, variants, env);
            }
            for _ in 0..pushed {
                env.pop_let_scope();
            }
            result
        },
        _ => eval_ast(expression, env, None),
    }
}

pub(crate) fn evaluate_argument(
    expression: &Expr,
    expected: Option<&animatix_core::callable::CallableType>,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    use animatix_core::callable::CallableType as T;
    if expected.is_some() {
        match expression {
            Expr::Str(s) => {
                if let Some(variants) = strict_enum_variants(expected) {
                    return Err(enum_str_literal_error(s, &variants));
                }
            },
            Expr::Conditional(cond, then_expr, else_expr) => {
                return if eval_ast(cond, env, geometry)?.is_truthy() {
                    evaluate_argument(then_expr, expected, env, geometry)
                } else {
                    evaluate_argument(else_expr, expected, env, geometry)
                };
            },
            Expr::Match(scrutinee, arms) => {
                let val = eval_ast(scrutinee, env, geometry)?;
                for (pat, arm_expr) in arms {
                    if match_pattern(&val, pat, env)? {
                        return evaluate_argument(arm_expr, expected, env, geometry);
                    }
                }
                return Ok(Value::Num(0.0));
            },
            Expr::LetChain(bindings, tail) => {
                let mut pushed = 0;
                let mut result = Ok(Value::Num(0.0));
                for (name, value) in bindings {
                    match eval_ast(value, env, geometry) {
                        Ok(v) => {
                            env.push_let_scope([(name.clone(), v)]);
                            pushed += 1;
                        },
                        Err(e) => {
                            result = Err(e);
                            break;
                        },
                    }
                }
                if result.is_ok() {
                    result = evaluate_argument(tail, expected, env, geometry);
                }
                for _ in 0..pushed {
                    env.pop_let_scope();
                }
                return result;
            },
            _ => {},
        }
    }
    if let Some(symbol) = expr_as_load_symbol(expression) {
        if expected.is_some_and(argument_accepts_color)
            && env.get_path(&symbol).is_none()
            && let Some(color) = animatix_syntax::typing::named_color_rgba(&symbol)
        {
            return Ok(Value::Color(color));
        }
        if matches_enum_variant(expected, &symbol) {
            return Ok(Value::Str(symbol.into_owned()));
        }
        match expected {
            Some(expected) if argument_accepts_actor(expected) => {
                if actor_list_element(expected).is_some()
                    && let Ok(Value::List(items)) = load_env(&symbol, env)
                {
                    return Ok(Value::List(items));
                }
                return actor_reference_value(&symbol, env);
            },
            Some(T::Easing) => match env.get_path(&symbol) {
                Some(Value::Easing(easing)) => return Ok(Value::Easing(easing)),
                Some(Value::NativeFn(_) | Value::RegisteredFn { .. }) | None => {
                    if let Some(easing) = crate::easing::parse_easing_name(&symbol) {
                        return Ok(Value::Easing(easing));
                    }
                },
                Some(_) => {},
            },
            _ => {},
        }
    }
    if let (Some(expected), Expr::List(items)) = (expected, expression)
        && let Some(inner) = actor_list_element(expected)
    {
        let items = items
            .iter()
            .map(|item| evaluate_argument(item, Some(inner), env, geometry))
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(Value::List(items.into()));
    }
    eval_ast(expression, env, geometry)
}

fn argument_accepts_color(ty: &animatix_core::callable::CallableType) -> bool {
    use animatix_core::callable::CallableType as T;
    match ty {
        T::Color => true,
        T::Union(types) => types.iter().any(argument_accepts_color),
        _ => false,
    }
}

fn argument_accepts_actor(ty: &animatix_core::callable::CallableType) -> bool {
    use animatix_core::callable::CallableType as T;
    match ty {
        T::Actor => true,
        T::Union(types) => types.iter().any(argument_accepts_actor),
        _ => false,
    }
}

fn actor_list_element(
    ty: &animatix_core::callable::CallableType,
) -> Option<&animatix_core::callable::CallableType> {
    use animatix_core::callable::CallableType as T;
    match ty {
        T::List(inner) if matches!(inner.as_ref(), T::Actor) => Some(inner),
        T::Union(types) => types.iter().find_map(actor_list_element),
        _ => None,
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

fn eval_make_vec(
    items: &[Expr],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    match items.len() {
        2 => {
            let v0 = eval_ast(&items[0], env, geometry)?;
            let v1 = eval_ast(&items[1], env, geometry)?;
            if matches!((&v0, &v1), (Value::Num(_), Value::Num(_))) {
                Ok(Value::Vec2([v0.as_num(), v1.as_num()]))
            } else {
                make_vec_value(vec![v0, v1])
            }
        },
        3 => {
            let v0 = eval_ast(&items[0], env, geometry)?;
            let v1 = eval_ast(&items[1], env, geometry)?;
            let v2 = eval_ast(&items[2], env, geometry)?;
            if matches!((&v0, &v1, &v2), (Value::Num(_), Value::Num(_), Value::Num(_))) {
                Ok(Value::Vec3([v0.as_num(), v1.as_num(), v2.as_num()]))
            } else {
                make_vec_value(vec![v0, v1, v2])
            }
        },
        4 => {
            let v0 = eval_ast(&items[0], env, geometry)?;
            let v1 = eval_ast(&items[1], env, geometry)?;
            let v2 = eval_ast(&items[2], env, geometry)?;
            let v3 = eval_ast(&items[3], env, geometry)?;
            if matches!(
                (&v0, &v1, &v2, &v3),
                (Value::Num(_), Value::Num(_), Value::Num(_), Value::Num(_))
            ) {
                Ok(Value::Vec4([v0.as_num(), v1.as_num(), v2.as_num(), v3.as_num()]))
            } else {
                make_vec_value(vec![v0, v1, v2, v3])
            }
        },
        _ => {
            let values = items
                .iter()
                .map(|item| eval_ast(item, env, geometry))
                .collect::<Result<Vec<_>, _>>()?;
            make_vec_value(values)
        },
    }
}

pub(crate) fn make_vec_value(values: Vec<Value>) -> Result<Value, EvalError> {
    let all_num = values.iter().all(|v| matches!(v, Value::Num(_)));
    if all_num {
        match values.len() {
            2 => Ok(Value::Vec2([values[0].as_num(), values[1].as_num()])),
            3 => Ok(Value::Vec3([values[0].as_num(), values[1].as_num(), values[2].as_num()])),
            4 => Ok(Value::Vec4([
                values[0].as_num(),
                values[1].as_num(),
                values[2].as_num(),
                values[3].as_num(),
            ])),
            _ => Ok(Value::List(values.into())),
        }
    } else {
        Ok(Value::List(values.into()))
    }
}

fn eval_index(
    container: &Expr,
    index: &Expr,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let (container, index) = evaluate_index_operands(container, index, env, geometry)?;
    index_value(container, index, env)
}

fn evaluate_index_operands(
    container: &Expr,
    index: &Expr,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<(Value, Value), EvalError> {
    let index_val = eval_ast(index, env, geometry)?;
    let container_val = if let Some(name) = expr_as_load_symbol(container)
        && env.get_path(&name).is_none()
    {
        Value::ActorRef(crate::timeline::plan_value::ActorRef::caller(name.as_ref()))
    } else {
        eval_ast(container, env, geometry)?
    };
    Ok((container_val, index_val))
}

fn index_value(
    container_val: Value,
    index_val: Value,
    env: &Environment,
) -> Result<Value, EvalError> {
    if let (Value::FluentResources(messages), Value::Str(key)) = (&container_val, &index_val) {
        return messages.format(key, &[]);
    }
    let raw_index = match index_val {
        Value::Num(value) => value,
        other => {
            return Err(EvalError::TypeMismatch(format!("index must be Num, got {other:?}")));
        },
    };
    if let Value::ActorRef(reference) = &container_val {
        if !raw_index.is_finite() || raw_index < 0.0 || raw_index.fract() != 0.0 {
            return Err(EvalError::InvalidActorIndex(raw_index));
        }
        let index = raw_index as usize;
        if env.is_frame_phase() {
            return reference
                .indexed_resolved(index)
                .map(Value::ActorRef)
                .ok_or(EvalError::InvalidActorIndex(raw_index));
        }
        return Ok(Value::ActorRef(reference.indexed(index)));
    }
    if let Value::List(items) = &container_val {
        let idx = crate::timeline::env::checked_list_index(raw_index, items.len())?;
        return Ok(items[idx].clone());
    }
    if !raw_index.is_finite() || raw_index < 0.0 || raw_index.fract() != 0.0 {
        return Err(EvalError::TypeMismatch(format!(
            "index must be a non-negative integer, got {raw_index}"
        )));
    }
    let idx = raw_index as usize;
    match container_val {
        Value::Str(s) => s.chars().nth(idx).map(|c| Value::Str(c.to_string())).ok_or_else(|| {
            EvalError::TypeMismatch(format!(
                "Index {} out of bounds for string of length {}",
                idx,
                s.chars().count()
            ))
        }),
        Value::Vec2(v) => match idx {
            0 => Ok(Value::Num(v[0])),
            1 => Ok(Value::Num(v[1])),
            _ => Err(EvalError::TypeMismatch(format!("Index {} out of bounds for Vec2", idx))),
        },
        Value::Vec3(v) => match idx {
            0 => Ok(Value::Num(v[0])),
            1 => Ok(Value::Num(v[1])),
            2 => Ok(Value::Num(v[2])),
            _ => Err(EvalError::TypeMismatch(format!("Index {} out of bounds for Vec3", idx))),
        },
        Value::Vec4(v) => match idx {
            0 => Ok(Value::Num(v[0])),
            1 => Ok(Value::Num(v[1])),
            2 => Ok(Value::Num(v[2])),
            3 => Ok(Value::Num(v[3])),
            _ => Err(EvalError::TypeMismatch(format!("Index {} out of bounds for Vec4", idx))),
        },
        Value::Color(c) => match idx {
            0 => Ok(Value::Num(c[0])),
            1 => Ok(Value::Num(c[1])),
            2 => Ok(Value::Num(c[2])),
            3 => Ok(Value::Num(c[3])),
            _ => Err(EvalError::TypeMismatch(format!("Index {} out of bounds for Color", idx))),
        },
        other => Err(EvalError::TypeMismatch(format!("Cannot index into {:?}", other))),
    }
}

fn eval_let_chain(
    bindings: &[(String, Expr)],
    tail: &Expr,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let mut pushed = 0;
    let mut result = Ok(Value::Num(0.0));
    for (name, value) in bindings {
        match eval_ast(value, env, geometry) {
            Ok(v) => {
                env.push_let_scope([(name.clone(), v)]);
                pushed += 1;
            },
            Err(e) => {
                result = Err(e);
                break;
            },
        }
    }
    if result.is_ok() {
        result = eval_ast(tail, env, geometry);
    }
    for _ in 0..pushed {
        env.pop_let_scope();
    }
    result
}

fn eval_match(
    scrutinee: &Expr,
    arms: &[(MatchPattern, Box<Expr>)],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let val = eval_ast(scrutinee, env, geometry)?;
    for (pat, arm_expr) in arms {
        if match_pattern(&val, pat, env)? {
            return eval_ast(arm_expr, env, geometry);
        }
    }
    Ok(Value::Num(0.0))
}

fn match_pattern(val: &Value, pat: &MatchPattern, env: &Environment) -> Result<bool, EvalError> {
    match pat {
        MatchPattern::Wildcard => Ok(true),
        MatchPattern::Num(n) => Ok(crate::timeline::eval_shared::eval_binary_op(
            val.clone(),
            &BinaryOp::Eq,
            Value::Num(*n),
        )?
        .is_truthy()),
        MatchPattern::Str(s) => Ok(crate::timeline::eval_shared::eval_binary_op(
            val.clone(),
            &BinaryOp::Eq,
            Value::Str(s.clone()),
        )?
        .is_truthy()),
        MatchPattern::Bool(b) => Ok(crate::timeline::eval_shared::eval_binary_op(
            val.clone(),
            &BinaryOp::Eq,
            Value::Bool(*b),
        )?
        .is_truthy()),
        MatchPattern::Range(lo, hi) => {
            let (MatchPattern::Num(lo_val), MatchPattern::Num(hi_val)) = (lo.as_ref(), hi.as_ref())
            else {
                return Ok(false);
            };
            let ge = crate::timeline::eval_shared::eval_binary_op(
                val.clone(),
                &BinaryOp::Gte,
                Value::Num(*lo_val),
            )?
            .is_truthy();
            if !ge {
                return Ok(false);
            }
            Ok(crate::timeline::eval_shared::eval_binary_op(
                val.clone(),
                &BinaryOp::Lte,
                Value::Num(*hi_val),
            )?
            .is_truthy())
        },
        MatchPattern::Or(pats) => {
            for p in pats {
                if match_pattern(val, p, env)? {
                    return Ok(true);
                }
            }
            Ok(false)
        },
        MatchPattern::Tuple(pats) => {
            for (i, elem_pat) in pats.iter().enumerate() {
                if matches!(elem_pat, MatchPattern::Wildcard) {
                    continue;
                }
                let elem = index_value(val.clone(), Value::Num(i as f64), env)?;
                if !match_pattern(&elem, elem_pat, env)? {
                    return Ok(false);
                }
            }
            Ok(true)
        },
    }
}

fn static_callee_name(callee: &Expr) -> Option<String> {
    match callee {
        Expr::Ident(name) => Some(name.clone()),
        Expr::Path(parts) => Some(parts.join(".")),
        Expr::QualifiedPath(parts) => Some(parts.join("::")),
        Expr::Field(receiver, field) => {
            let receiver = static_callee_name(receiver)?;
            Some(format!("{receiver}.{field}"))
        },
        _ => None,
    }
}

fn static_access_parts(expression: &Expr) -> Option<Vec<String>> {
    match expression {
        Expr::Ident(name) => Some(vec![name.clone()]),
        Expr::Path(parts) => Some(parts.clone()),
        Expr::Field(receiver, field) => {
            let mut parts = static_access_parts(receiver)?;
            parts.push(field.clone());
            Some(parts)
        },
        _ => None,
    }
}

fn expr_as_load_symbol(expr: &Expr) -> Option<Cow<'_, str>> {
    match expr {
        Expr::Ident(name) => Some(Cow::Borrowed(name.as_str())),
        Expr::QualifiedPath(parts) => Some(Cow::Owned(parts.join("::"))),
        Expr::Path(parts) => {
            if split_anchor_path(parts).is_some() {
                return None;
            }
            if let Some((field, receiver)) = parts.split_last()
                && matches!(field.as_str(), "x" | "y")
                && split_anchor_path(receiver).is_some()
            {
                return None;
            }
            Some(Cow::Owned(parts.join(".")))
        },
        Expr::Field(receiver, field) => {
            let mut parts = static_access_parts(receiver)?;
            parts.push(field.clone());
            if split_anchor_path(&parts).is_some() {
                return None;
            }
            if matches!(field.as_str(), "x" | "y")
                && split_anchor_path(&parts[..parts.len() - 1]).is_some()
            {
                return None;
            }
            Some(Cow::Owned(parts.join(".")))
        },
        _ => None,
    }
}

fn canonical_builtin_name(name: &str) -> Option<&'static str> {
    animatix_core::builtins::scalar::canonical_fast_builtin_name(name)
}
