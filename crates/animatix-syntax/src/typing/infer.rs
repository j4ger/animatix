use super::*;
use crate::ast::CallArgument;

/// Compute the common supertype for a list of inferred types.
pub fn common_type(types: &[Type]) -> Type {
    if types.is_empty() {
        return Type::Any;
    }
    if types.iter().all(|t| *t == types[0]) {
        return types[0].clone();
    }
    if types.iter().all(|t| matches!(t, Type::Color | Type::Vec4)) {
        return Type::Vec4;
    }
    if types.iter().all(|t| matches!(t, Type::Num)) {
        return Type::Num;
    }
    if types
        .iter()
        .all(|t| matches!(t, Type::Actor(_) | Type::Component(_) | Type::Union(_)))
    {
        let mut variants = Vec::new();
        for ty in types {
            match ty {
                Type::Union(inner) => {
                    for item in inner {
                        if !variants.contains(item) {
                            variants.push(item.clone());
                        }
                    }
                },
                other => {
                    if !variants.contains(other) {
                        variants.push(other.clone());
                    }
                },
            }
        }
        return if variants.len() == 1 {
            variants.into_iter().next().unwrap_or(Type::Any)
        } else {
            Type::Union(variants)
        };
    }
    Type::Any
}

/// Check that an actual function parameter type is a supertype of the expected
/// parameter type (contravariance). `Any` is top on the actual side and cannot
/// be required by the expected side without also being provided by the actual
/// function.
fn is_param_supertype(actual: &Type, expected: &Type) -> bool {
    if actual == &Type::Any {
        return true;
    }
    if expected == &Type::Any {
        return false;
    }
    is_subtype(expected, actual)
}

/// Whether a parameter type accepts a single actor receiver.
///
/// Actor handles supply the first parameter to standard timeline callables and
/// to user timeline functions. A timeline target is declared as
/// `Actor | List<Actor>` so the receiver shorthand still typechecks even though
/// the same parameter also accepts an actor list.
pub fn type_accepts_single_actor(ty: &Type) -> bool {
    match ty {
        Type::Actor(_) => true,
        Type::Union(variants) => variants.iter().any(type_accepts_single_actor),
        _ => false,
    }
}

/// Check whether `actual` is a subtype of `expected`.
pub fn is_subtype(actual: &Type, expected: &Type) -> bool {
    match (actual, expected) {
        (_, Type::Any) => true,
        (Type::Any, _) => true,
        (a, b) if a == b => true,
        (Type::Color, Type::Vec4) | (Type::Vec4, Type::Color) => true,
        (Type::List(a), Type::List(b)) => is_subtype(a, b),
        (Type::Enum(a), Type::Enum(b)) => a == b,
        (Type::Enum(_), Type::Str) | (Type::Str, Type::Enum(_)) => true,
        (Type::Tuple(a), Type::Tuple(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|(actual, expected)| is_subtype(actual, expected))
        },
        // Tuple literals with `auto`/computed dimensions satisfy fixed-size
        // vectors (e.g. `size: (640, auto)`).
        (Type::Tuple(types), Type::Vec2)
        | (Type::Tuple(types), Type::Vec3)
        | (Type::Tuple(types), Type::Vec4) => {
            types.len() == expected_tuple_arity(expected)
                && types.iter().all(|t| matches!(t, Type::Num | Type::Any))
        },
        (Type::Function { params: a, ret: ar }, Type::Function { params: b, ret: br }) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|(actual, expected)| is_param_supertype(actual, expected))
                && is_subtype(ar, br)
        },
        (Type::Actor(_), Type::Actor(_)) => true,
        (Type::Component(_), Type::Actor(_)) => true,
        (Type::Union(actual_types), Type::Union(expected_types)) => actual_types
            .iter()
            .all(|actual| expected_types.iter().any(|expected| is_subtype(actual, expected))),
        (Type::Union(actual_types), expected) => {
            actual_types.iter().all(|actual| is_subtype(actual, expected))
        },
        (actual, Type::Union(expected_types)) => {
            expected_types.iter().any(|expected| is_subtype(actual, expected))
        },
        _ => false,
    }
}

/// Number of dimensions a fixed-size vector type expects (used to accept
/// tuple literals with `auto`/computed dimensions for `size`-like props).
fn expected_tuple_arity(expected: &Type) -> usize {
    match expected {
        Type::Vec2 => 2,
        Type::Vec3 => 3,
        Type::Vec4 | Type::Color => 4,
        _ => 0,
    }
}

/// Infer the type of an expression against a type environment.
pub fn infer_expr_type(expr: &Expr, env: &TypeEnv) -> Type {
    match expr {
        Expr::Num(_) | Expr::Percent(_) => Type::Num,
        Expr::Duration(_) => Type::Duration,
        Expr::Unit => Type::Unit,
        Expr::Str(_) => Type::Str,
        Expr::Color(_) => Type::Color,
        Expr::Bool(_) => Type::Bool,
        Expr::Null => Type::Any,
        Expr::Ident(name) => env
            .lookup_ident(name)
            .or_else(|| crate::easing::parse_easing_name(name).map(|_| Type::Easing))
            .or_else(|| env.function_type(name))
            .unwrap_or(Type::Any),
        Expr::Path(parts) => env.lookup_path(parts).unwrap_or(Type::Any),
        Expr::QualifiedPath(parts) => env
            .function_type(&parts.join("::"))
            .or_else(|| env.lookup_path(parts))
            .unwrap_or(Type::Any),
        Expr::Field(receiver, field) => {
            if let Some(root) = field_chain_root(expr) {
                let is_scene_or_theme = matches!(root, "scene" | "theme");
                let is_color_ns = COLOR_NAMESPACES.contains(&root);
                if (is_scene_or_theme || is_color_ns)
                    && let Some(parts) = field_ident_chain(expr)
                {
                    if is_scene_or_theme && let Some(ty) = env.lookup_path(&parts) {
                        return ty;
                    }
                    if is_color_ns && parts.len() >= 2 && env.lookup_ident(&parts[0]).is_none() {
                        return Type::Color;
                    }
                }
            }
            if matches!(field.as_str(), "azimuth_deg" | "pitch_deg" | "distance") {
                let is_space3d_view = match receiver.as_ref() {
                    Expr::Field(space, view_field) if view_field == "view" => {
                        matches!(infer_expr_type(space, env), Type::Actor(ref ty) if ty == "Space3D")
                    },
                    Expr::Path(parts)
                        if parts.len() >= 2 && parts.last().is_some_and(|p| p == "view") =>
                    {
                        matches!(
                            env.lookup_path(&parts[..parts.len() - 1]),
                            Some(Type::Actor(ref ty)) if ty == "Space3D"
                        )
                    },
                    _ => false,
                };
                if is_space3d_view {
                    return Type::Num;
                }
            }
            let receiver_ty = infer_expr_type(receiver, env);
            infer_field_with_receiver(receiver, field, &receiver_ty, env)
        },
        Expr::Index(base, _) => match infer_expr_type(base, env) {
            Type::List(element) => *element,
            Type::Vec2 | Type::Vec3 | Type::Vec4 | Type::Color => Type::Num,
            Type::Str => Type::Str,
            _ => Type::Any,
        },
        Expr::Tuple(items) => {
            let types = items.iter().map(|item| infer_expr_type(item, env)).collect::<Vec<_>>();
            let all_num = types.iter().all(|ty| *ty == Type::Num);
            match types.as_slice() {
                [_, _] if all_num => Type::Vec2,
                [_, _, _] if all_num => Type::Vec3,
                [_, _, _, _] if all_num => Type::Vec4,
                _ => Type::Tuple(types),
            }
        },
        Expr::List(items) => {
            let types = items.iter().map(|item| infer_expr_type(item, env)).collect::<Vec<_>>();
            Type::List(Box::new(common_type(&types)))
        },
        Expr::Binary(left, op, right) => {
            let left_ty = infer_expr_type(left, env);
            let right_ty = infer_expr_type(right, env);
            match op {
                BinaryOp::Add
                | BinaryOp::Sub
                | BinaryOp::Mul
                | BinaryOp::Div
                | BinaryOp::Mod
                | BinaryOp::Pow => {
                    if left_ty == Type::Str && *op == BinaryOp::Add {
                        Type::Str
                    } else if left_ty == Type::Num && right_ty == Type::Num {
                        Type::Num
                    } else if left_ty == Type::Color && right_ty == Type::Color {
                        Type::Color
                    } else {
                        Type::Any
                    }
                },
                BinaryOp::Eq
                | BinaryOp::Neq
                | BinaryOp::Lt
                | BinaryOp::Gt
                | BinaryOp::Lte
                | BinaryOp::Gte
                | BinaryOp::And
                | BinaryOp::Or => Type::Bool,
            }
        },
        Expr::Unary(_, inner) => match infer_expr_type(inner, env) {
            Type::Num => Type::Num,
            Type::Bool => Type::Bool,
            other => other,
        },
        Expr::Call(callee, args) => {
            if let Some(name) = callee_name(callee) {
                if (name == "prev" || name == "std::prev") && args.len() == 1 {
                    return infer_expr_type(&args[0].value, env);
                }
                let binding = env.lookup_ident(&name);
                if let Some(Type::Function { ret, .. }) = binding {
                    return *ret;
                }
                if let Some(state_ty) = env.lookup_state_signal(&name) {
                    return state_ty;
                }
                if binding.is_none()
                    && !env.functions.contains_key(&name)
                    && let Some(ret) = infer_sequence_call(&name, args, env)
                {
                    return ret;
                }
                if let Some(ret) = env.function_return_type(&name) {
                    return ret;
                }
            }
            if let Expr::Field(receiver, method) = callee.as_ref() {
                let receiver_ty = infer_expr_type(receiver, env);
                if let Type::Function { ret, .. } =
                    infer_field_with_receiver(receiver, method, &receiver_ty, env)
                {
                    return *ret;
                }
                if let Type::Component(component) = &receiver_ty
                    && let Some(Type::Function { ret, .. }) =
                        env.function_type(&format!("{component}.{method}"))
                {
                    return *ret;
                }
                if (type_accepts_single_actor(&receiver_ty)
                    || matches!(receiver_ty, Type::Component(_)))
                    && let Some(Type::Function { params, ret }) = env.function_type(method)
                    && params.first().is_some_and(type_accepts_single_actor)
                {
                    return *ret;
                }
                return match (method.as_str(), receiver_ty) {
                    ("get", Type::List(element)) => *element,
                    ("split", Type::Str) => Type::List(Box::new(Type::Str)),
                    ("trim", Type::Str) => Type::Str,
                    ("face", Type::Actor(ty))
                        if !animatix_core::spatial::role_for_type(&ty).face_slots().is_empty() =>
                    {
                        Type::Actor("Plane".into())
                    },
                    ("contains", Type::Str | Type::List(_))
                    | ("starts_with" | "ends_with", Type::Str) => Type::Bool,
                    ("abs" | "floor" | "ceil" | "round", Type::Num) => Type::Num,
                    _ => Type::Any,
                };
            }
            if let Type::Function { ret, .. } = infer_expr_type(callee, env) {
                return *ret;
            }
            if let Some(name) = callee_name(callee) {
                return env.function_return_type(&name).unwrap_or(Type::Any);
            }
            Type::Any
        },
        Expr::Closure(params, body) => Type::Function {
            params: params.iter().map(|_| Type::Any).collect(),
            ret: Box::new(infer_expr_type(body, env)),
        },
        Expr::LetChain(_, tail) => {
            // Consistent with the Closure arm above: let-bound names are not
            // bound into the type scope (closure params are not either), so
            // the chain's type is its tail's type.
            infer_expr_type(tail, env)
        },
        Expr::Conditional(_, then_expr, else_expr) => common_type(&[
            infer_expr_type(then_expr, env),
            infer_expr_type(else_expr, env),
        ]),
        Expr::Match(_, arms) => {
            let types = arms.iter().map(|(_, arm)| infer_expr_type(arm, env)).collect::<Vec<_>>();
            common_type(&types)
        },
        Expr::Construct(name, _) => env.construct_type(name).unwrap_or(Type::Any),
        Expr::Timeline(_) | Expr::Sequence(_) | Expr::Stagger { .. } => Type::Timeline,
    }
}

fn infer_sequence_call(name: &str, args: &[CallArgument], env: &TypeEnv) -> Option<Type> {
    let arg = |index, name| {
        args.iter()
            .find(|arg| arg.name.as_deref() == Some(name))
            .or_else(|| args.iter().filter(|arg| arg.name.is_none()).nth(index))
            .map(|arg| &arg.value)
    };
    let item_type = |expr| match infer_expr_type(expr, env) {
        Type::List(item) => *item,
        _ => Type::Any,
    };
    let item = match name.strip_prefix("std::").unwrap_or(name) {
        "tabulate" => infer_callback_return(arg(1, "function")?, &[Type::Num], env),
        "list_map" => {
            let item = item_type(arg(0, "list")?);
            infer_callback_return(arg(1, "function")?, &[item], env)
        },
        "zip" => {
            let left = item_type(arg(0, "left")?);
            let right = item_type(arg(1, "right")?);
            if left == Type::Num && right == Type::Num {
                Type::Vec2
            } else {
                Type::Tuple(vec![left, right])
            }
        },
        "scan" => {
            let initial = infer_expr_type(arg(0, "initial")?, env);
            let item = item_type(arg(1, "list")?);
            let result = infer_callback_return(arg(2, "function")?, &[initial.clone(), item], env);
            common_type(&[initial, result])
        },
        _ => return None,
    };
    Some(Type::List(Box::new(item)))
}

pub(crate) fn infer_callback_return(callback: &Expr, input: &[Type], env: &TypeEnv) -> Type {
    if let Expr::Closure(params, body) = callback
        && params.len() == input.len()
    {
        let mut local = env.clone();
        local.push_scope();
        for (param, ty) in params.iter().zip(input) {
            local.bind(param, ty.clone());
        }
        return infer_expr_type(body, &local);
    }
    match infer_expr_type(callback, env) {
        Type::Function { ret, .. } => *ret,
        _ => Type::Any,
    }
}

fn infer_field_with_receiver(
    receiver: &Expr,
    field: &str,
    receiver_ty: &Type,
    env: &TypeEnv,
) -> Type {
    let authored_child = matches!(receiver_ty, Type::Actor(_) | Type::Component(_))
        .then(|| callee_name(receiver))
        .flatten()
        .and_then(|path| env.declared_actor_paths.get(&format!("{path}.{field}")).cloned());
    authored_child
        .or_else(|| {
            (matches!(field, "from" | "to"))
                .then(|| callee_name(receiver))
                .flatten()
                .and_then(|path| env.endpoint_types.get(&path, field))
                .or_else(|| env.lookup_property(receiver_ty, field))
        })
        .unwrap_or(Type::Any)
}

fn field_chain_root(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Ident(name) => Some(name.as_str()),
        Expr::Path(parts) => parts.first().map(String::as_str),
        Expr::Field(receiver, _) => field_chain_root(receiver),
        _ => None,
    }
}

fn field_ident_chain(expr: &Expr) -> Option<Vec<String>> {
    match expr {
        Expr::Ident(name) => Some(vec![name.clone()]),
        Expr::Path(parts) => Some(parts.clone()),
        Expr::Field(receiver, field) => {
            let mut parts = field_ident_chain(receiver)?;
            parts.push(field.clone());
            Some(parts)
        },
        _ => None,
    }
}

fn callee_name(callee: &Expr) -> Option<String> {
    match callee {
        Expr::Ident(name) => Some(name.clone()),
        Expr::Path(parts) => Some(parts.join(".")),
        Expr::QualifiedPath(parts) => Some(parts.join("::")),
        Expr::Field(receiver, field) => {
            callee_name(receiver).map(|prefix| format!("{prefix}.{field}"))
        },
        _ => None,
    }
}
