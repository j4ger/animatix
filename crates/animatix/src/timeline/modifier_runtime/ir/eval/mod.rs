use super::types::{BuiltinFn, CompiledExpr};
use crate::ast::UnaryOp;
use crate::timeline::callout_geometry::env_anchor_point;
use crate::timeline::{ActorPoint, Environment, EvalError, Value};
use smallvec::SmallVec;

mod calls;
mod closure_capture;
mod indexing;

#[cfg(test)]
mod tests;

pub(crate) use indexing::make_vec_value;

pub(crate) type GeometryLookup<'a> = &'a FrameGeometry<'a>;

pub(crate) struct FrameGeometry<'a> {
    pub(super) timeline: &'a crate::timeline::Timeline,
    time_ms: u64,
    dimensions: crate::timeline::SceneDimensions,
    overrides: super::overrides::FrameOverridesRef<'a>,
}

impl<'a> FrameGeometry<'a> {
    pub(super) fn new(
        timeline: &'a crate::timeline::Timeline,
        time_ms: u64,
        dimensions: crate::timeline::SceneDimensions,
        overrides: super::overrides::FrameOverridesRef<'a>,
    ) -> Self {
        Self {
            timeline,
            time_ms,
            dimensions,
            overrides,
        }
    }

    fn render_frame(&self) -> crate::primitives::RenderFrame<'_> {
        crate::timeline::Timeline::point_query_frame(self.time_ms, self.dimensions, self.overrides)
    }

    fn actor_point(
        &self,
        actor: &crate::timeline::plan_value::ActorRef,
        point: ActorPoint,
    ) -> Option<kurbo::Point> {
        let frame = self.render_frame();
        self.timeline.actor_point(actor.entity_id()?, point, &frame, false)
    }
}

/// Evaluate a compiled expression against the given environment.
pub(crate) fn evaluate_compiled_expr(
    expr: &CompiledExpr,
    env: &Environment,
) -> Result<Value, EvalError> {
    evaluate_with_geometry(expr, env, None)
}

pub(crate) fn evaluate_with_geometry(
    expr: &CompiledExpr,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    match expr {
        CompiledExpr::Const(Value::Num(n)) => Ok(Value::Num(*n)),
        CompiledExpr::Const(value) => Ok(value.clone()),
        CompiledExpr::LoadEnv(name) => load_env(name, env),
        CompiledExpr::ModifierLocal(slot, name) => {
            match env.modifier_locals.get(*slot).and_then(Option::as_ref) {
                Some(value) => Ok(value.clone()),
                None => load_env(name, env),
            }
        },
        CompiledExpr::Field(base, field) => {
            let base = evaluate_with_geometry(base, env, geometry)?;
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
                value => value.read_field(field).ok_or_else(|| {
                    EvalError::TypeMismatch(format!("value has no field '{field}'"))
                }),
            }
        },
        CompiledExpr::MakeVec(items) => indexing::eval_make_vec(items, env, geometry),
        CompiledExpr::MakeList(items) => {
            let values = items
                .iter()
                .map(|item| evaluate_with_geometry(item, env, geometry))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Value::List(values.into()))
        },
        CompiledExpr::Unary(op, expr) => {
            if *op == crate::ast::UnaryOp::Ref {
                // lowering compiles Unary(Ref, two-segment path) into
                // CompiledExpr::PropRef; reaching this arm means the operand
                // was not a path.
                return Err(EvalError::TypeMismatch(
                    "& expects a two-segment path: &actor.prop".to_string(),
                ));
            }
            let value = evaluate_with_geometry(expr, env, geometry)?;
            match (op, value) {
                (UnaryOp::Neg, Value::Num(number)) => Ok(Value::Num(-number)),
                (UnaryOp::Neg, Value::Duration(seconds)) => Ok(Value::Duration(-seconds)),
                (UnaryOp::Neg, Value::Vec2([x, y])) => Ok(Value::Vec2([-x, -y])),
                (UnaryOp::Neg, Value::Vec3([x, y, z])) => Ok(Value::Vec3([-x, -y, -z])),
                (UnaryOp::Not, value) => Ok(Value::Bool(!value.is_truthy())),
                (UnaryOp::Neg, value) => Err(EvalError::TypeMismatch(format!(
                    "unary '-' expects Num, Duration, Vec2, or Vec3, got {value:?}"
                ))),
                (UnaryOp::Ref, _) => unreachable!("handled above"),
            }
        },
        CompiledExpr::Binary(left, op, right) => {
            let left = evaluate_with_geometry(left, env, geometry)?;
            match op {
                crate::ast::BinaryOp::And if !left.is_truthy() => return Ok(Value::Bool(false)),
                crate::ast::BinaryOp::Or if left.is_truthy() => return Ok(Value::Bool(true)),
                _ => {},
            }
            let right = evaluate_with_geometry(right, env, geometry)?;
            crate::timeline::eval_shared::eval_binary_op(left, op, right)
        },
        CompiledExpr::Select(condition, then_expr, else_expr) => {
            let cond = evaluate_with_geometry(condition, env, geometry)?;
            if cond.is_truthy() {
                evaluate_with_geometry(then_expr, env, geometry)
            } else {
                evaluate_with_geometry(else_expr, env, geometry)
            }
        },
        CompiledExpr::CallBuiltin(builtin, args) => {
            eval_call_builtin(builtin.clone(), args, env, geometry)
        },
        CompiledExpr::CallNamed(name, args) => {
            if let Some((root, key)) = name.split_once('.')
                && let Some(Value::FluentResources(messages)) = env.get(root)
            {
                let arguments =
                    calls::evaluate_named_call_arguments("<message>", args, env, geometry)?;
                return messages.format(key, &arguments);
            }
            if let Some(result) = super::numeric_closure::try_named_call(env, name, args, geometry)
            {
                return result;
            }
            let arg_values = calls::evaluate_named_call_arguments(name, args, env, geometry)?;
            crate::timeline::utils::evaluate_call_arguments(name, arg_values, env, geometry)
        },
        CompiledExpr::CallMember(receiver, name, args) => {
            let receiver = evaluate_with_geometry(receiver, env, geometry)?;
            calls::evaluate_member_call(receiver, name, args, env, geometry)
        },
        CompiledExpr::CallValue(callee, args) => {
            let callee = if let CompiledExpr::Index(container, index) = callee.as_ref() {
                let (container, index) =
                    indexing::evaluate_index_operands(container, index, env, geometry)?;
                if let (Value::FluentResources(messages), Value::Str(key)) = (&container, &index) {
                    let arguments =
                        calls::evaluate_named_call_arguments("<message>", args, env, geometry)?;
                    return messages.format(key, &arguments);
                }
                indexing::index_value(container, index, env)?
            } else {
                evaluate_with_geometry(callee, env, geometry)?
            };
            let arg_values = calls::evaluate_value_call_arguments(&callee, args, env, geometry)?;
            crate::timeline::utils::call_with_points(callee, arg_values, "<call>", env, geometry)
        },
        CompiledExpr::Timeline(plan_body) => {
            if env.is_frame_phase() {
                return Err(EvalError::UnsupportedConstruct(
                    "timeline plans can only be created during build".into(),
                ));
            }
            Ok(Value::TimelinePlan(std::sync::Arc::new(
                crate::timeline::plan_value::TimelinePlan::capture_plan_body(
                    plan_body.clone(),
                    env,
                ),
            )))
        },
        CompiledExpr::SequencePlan(plan_body) => {
            if env.is_frame_phase() {
                return Err(EvalError::UnsupportedConstruct(
                    "sequence plans can only be created during build".into(),
                ));
            }
            let source = vec![crate::ast::Stmt::Sequence {
                body: plan_body.statements.clone(),
                span: None,
            }];
            Ok(Value::TimelinePlan(std::sync::Arc::new(
                crate::timeline::plan_value::TimelinePlan::capture_plan_body(
                    crate::ast::PlanBody {
                        statements: source,
                        instance_methods: plan_body.instance_methods.clone(),
                    },
                    env,
                ),
            )))
        },
        CompiledExpr::StaggerPlan(modifiers, plan_body) => {
            if env.is_frame_phase() {
                return Err(EvalError::UnsupportedConstruct(
                    "stagger plans can only be created during build".into(),
                ));
            }
            let source = vec![crate::ast::Stmt::Stagger {
                modifiers: modifiers.clone(),
                body: plan_body.statements.clone(),
                span: None,
            }];
            Ok(Value::TimelinePlan(std::sync::Arc::new(
                crate::timeline::plan_value::TimelinePlan::capture_plan_body(
                    crate::ast::PlanBody {
                        statements: source,
                        instance_methods: plan_body.instance_methods.clone(),
                    },
                    env,
                ),
            )))
        },
        CompiledExpr::Index(container, index) => {
            indexing::eval_index(container, index, env, geometry)
        },
        CompiledExpr::Closure(params, body) => Ok(Value::Closure(
            params.clone(),
            body.clone(),
            closure_capture::capture_closure_env(params, body, env),
        )),
        CompiledExpr::PropRef { label, prop } => Ok(Value::PropRef {
            label: label.clone(),
            prop: prop.clone(),
        }),
        CompiledExpr::LetChain(bindings, tail) => eval_let_chain(bindings, tail, env, geometry),
        CompiledExpr::Construct(name, fields) => eval_construct(name, fields, env, geometry),
        CompiledExpr::AnchorLookup { actor, anchor } => {
            eval_actor_point(actor, *anchor, env, geometry)
        },
    }
}

pub(crate) fn load_env(name: &str, env: &Environment) -> Result<Value, EvalError> {
    if name == crate::timeline::env::FRAME_TIME_IDENT {
        env.frame_time_seconds
            .map(Value::Num)
            .ok_or_else(|| EvalError::UndefinedVariable(name.to_owned()))
    } else if let Some(value) = env.get_path(name) {
        Ok(wrap_registered_callable(name, value, env))
    } else if let Some((root, key)) = name.split_once('.')
        && let Some(Value::FluentResources(messages)) = env.get(root)
    {
        messages.format(key, &[])
    } else if let Some((root, suffix)) = name.split_once('.')
        && let Some(Value::ActorRef(actor)) = env.get_path(root)
    {
        let actor = if env.is_frame_phase() {
            suffix.split('.').try_fold(actor, |actor, field| {
                actor.child_resolved(field).ok_or_else(|| {
                    EvalError::UnsupportedConstruct(format!(
                        "actor member '{field}' was not resolved during build"
                    ))
                })
            })?
        } else {
            suffix.split('.').fold(actor, |actor, field| actor.child(field))
        };
        Ok(Value::ActorRef(actor))
    } else if !env.is_frame_phase() && env.has_component_methods(name) {
        Ok(Value::ActorRef(crate::timeline::plan_value::ActorRef::caller(name)))
    } else if let Some(descriptor) = env.callable_descriptor(name) {
        Ok(Value::RegisteredFn {
            name: descriptor.qualified_name(),
            descriptor: std::sync::Arc::new(descriptor.clone()),
            native: None,
        })
    } else if let Some(easing) = crate::easing::parse_easing_name(name) {
        Ok(Value::Easing(easing))
    } else {
        Err(EvalError::UndefinedVariable(name.to_owned()))
    }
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
    fields: &[(String, CompiledExpr)],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let fields = fields
        .iter()
        .map(|(name, expr)| {
            evaluate_with_geometry(expr, env, geometry).map(|value| (name.clone(), value))
        })
        .collect::<Result<std::collections::HashMap<_, _>, _>>()?;
    Ok(Value::Object(name.to_string(), fields.into()))
}

fn wrap_registered_callable(name: &str, value: Value, env: &Environment) -> Value {
    let Value::NativeFn(native) = value else {
        return value;
    };
    let Some(descriptor) = env.callable_descriptor(name) else {
        return Value::NativeFn(native);
    };
    Value::RegisteredFn {
        name: descriptor.qualified_name(),
        descriptor: std::sync::Arc::new(descriptor.clone()),
        native: Some(native),
    }
}

fn eval_call_builtin(
    builtin: BuiltinFn,
    args: &[CompiledExpr],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let args: SmallVec<[Value; 4]> = args
        .iter()
        .map(|arg| evaluate_with_geometry(arg, env, geometry))
        .collect::<Result<_, _>>()?;
    let name = builtin_name(&builtin);
    if args.iter().any(|value| !matches!(value, Value::Num(_)))
        || env.get(name).is_some() && !crate::timeline::builtins::is_standard_callable(name, env)
    {
        return crate::timeline::utils::evaluate_call_value(name, args.into_vec(), env);
    }
    crate::timeline::eval_shared::eval_builtin_fn(name, &args)
}

pub(crate) fn builtin_name(builtin: &BuiltinFn) -> &'static str {
    match builtin {
        BuiltinFn::Sin => "sin",
        BuiltinFn::Cos => "cos",
        BuiltinFn::Lerp => "lerp",
        BuiltinFn::Format => "format",
        BuiltinFn::Tan => "tan",
        BuiltinFn::Sqrt => "sqrt",
        BuiltinFn::Exp => "exp",
        BuiltinFn::Log => "ln",
        BuiltinFn::Atan2 => "atan2",
        BuiltinFn::Clamp => "clamp",
        BuiltinFn::Abs => "abs",
        BuiltinFn::Min => "min",
        BuiltinFn::Max => "max",
        BuiltinFn::Floor => "floor",
        BuiltinFn::Ceil => "ceil",
        BuiltinFn::Deg => "deg",
        BuiltinFn::Rad => "rad",
        BuiltinFn::ListSwap => "list_swap",
        BuiltinFn::ListSet => "list_set",
        BuiltinFn::Signum => "signum",
        BuiltinFn::Fract => "fract",
        BuiltinFn::Hypot => "hypot",
        BuiltinFn::Pow => "pow",
        BuiltinFn::Rem => "rem",
        BuiltinFn::Step => "step",
        BuiltinFn::Round => "round",
        BuiltinFn::Factorial => "factorial",
        BuiltinFn::SumList => "sum",
        BuiltinFn::CurveAt => "curve_at",
        BuiltinFn::CurveSmooth => "curve_smooth",
        BuiltinFn::SeededRand => "seeded_rand",
    }
}

fn eval_let_chain(
    bindings: &[(String, CompiledExpr)],
    tail: &CompiledExpr,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    // Bindings evaluate in order; each becomes a let-scope entry so
    // later bindings and the tail see it. Scoped lookup lives in
    // `env.get`; pops restore the caller env exactly (the plot
    // sampler shares one env across sample points).
    let mut pushed = 0;
    let mut result = Ok(Value::Num(0.0));
    for (name, value) in bindings {
        match evaluate_with_geometry(value, env, geometry) {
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
        result = evaluate_with_geometry(tail, env, geometry);
    }
    for _ in 0..pushed {
        env.pop_let_scope();
    }
    result
}
