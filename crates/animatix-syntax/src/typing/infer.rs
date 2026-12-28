use super::*;
use crate::ast::CallArgument;

/// Compute the common supertype for a list of inferred types.
pub fn common_type(types: &[Type]) -> Type {
    if types.is_empty() {
        return Type::Any;
    }
    if types.contains(&Type::Error) {
        return Type::Error;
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
        return merge_actor_union(types);
    }
    Type::Any
}

fn merge_actor_union(types: &[Type]) -> Type {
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
    if variants.len() == 1 {
        variants.into_iter().next().unwrap_or(Type::Any)
    } else {
        Type::Union(variants)
    }
}

/// Strictly unify the `then` and `else` branch types of a conditional expression.
///
/// Allows whitelisted conversions (`Num -> Vec2/Vec3` splat, `Actor -> List<Actor>`,
/// `Component -> Actor`, `Color <-> Vec4`, `Tuple(Num, ...) -> VecN`). Returns
/// `None` when the two branches are incompatible.
pub fn unify_branch_types(then_ty: &Type, else_ty: &Type) -> Option<Type> {
    match (then_ty, else_ty) {
        (Type::Error, _) | (_, Type::Error) => Some(Type::Error),
        (Type::Any, other) | (other, Type::Any) => Some(other.clone()),
        (a, b) if a == b => Some(a.clone()),
        (a, b) if is_subtype(a, b) => Some(b.clone()),
        (a, b) if is_subtype(b, a) => Some(a.clone()),
        (Type::Num, Type::Vec2) | (Type::Vec2, Type::Num) => Some(Type::Vec2),
        (Type::Num, Type::Vec3) | (Type::Vec3, Type::Num) => Some(Type::Vec3),
        (Type::Actor(_) | Type::Component(_), Type::Actor(_) | Type::Component(_)) => {
            Some(Type::Actor("Actor".into()))
        },
        (Type::Actor(_) | Type::Component(_), Type::List(inner))
        | (Type::List(inner), Type::Actor(_) | Type::Component(_))
            if matches!(inner.as_ref(), Type::Actor(_) | Type::Component(_)) =>
        {
            Some(Type::List(Box::new(Type::Actor("Actor".into()))))
        },
        (Type::List(a), Type::List(b)) => {
            unify_branch_types(a, b).map(|inner| Type::List(Box::new(inner)))
        },
        (Type::Tuple(a), Type::Tuple(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .map(|(left, right)| unify_branch_types(left, right))
            .collect::<Option<Vec<_>>>()
            .map(Type::Tuple),
        _ => None,
    }
}

/// Unify element types of a list literal, returning `None` if elements are
/// heterogeneous.
pub fn unify_list_element_types(types: &[Type]) -> Option<Type> {
    if types.is_empty() {
        return Some(Type::Any);
    }
    if types.contains(&Type::Error) {
        return Some(Type::Error);
    }
    if types.iter().all(|t| matches!(t, Type::Color | Type::Vec4)) {
        return Some(if types.iter().all(|t| *t == Type::Color) {
            Type::Color
        } else {
            Type::Vec4
        });
    }
    if types
        .iter()
        .all(|t| matches!(t, Type::Actor(_) | Type::Component(_) | Type::Union(_)))
    {
        return Some(merge_actor_union(types));
    }
    let mut acc = types[0].clone();
    for ty in &types[1..] {
        acc = unify_homogeneous_pair(&acc, ty)?;
    }
    Some(acc)
}

fn unify_homogeneous_pair(left: &Type, right: &Type) -> Option<Type> {
    match (left, right) {
        (Type::Error, _) | (_, Type::Error) => Some(Type::Error),
        (Type::Any, other) | (other, Type::Any) => Some(other.clone()),
        (a, b) if a == b => Some(a.clone()),
        (a, b) if is_subtype(a, b) => Some(b.clone()),
        (a, b) if is_subtype(b, a) => Some(a.clone()),
        (Type::List(a), Type::List(b)) => {
            unify_homogeneous_pair(a, b).map(|inner| Type::List(Box::new(inner)))
        },
        (Type::Tuple(a), Type::Tuple(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .map(|(x, y)| unify_homogeneous_pair(x, y))
            .collect::<Option<Vec<_>>>()
            .map(Type::Tuple),
        _ => None,
    }
}

/// Check that an actual function parameter type is a supertype of the expected
/// parameter type (contravariance). `Any` is top on the actual side and cannot
/// be required by the expected side without also being provided by the actual
/// function. `Error` is silent to avoid cascading diagnostics.
fn is_param_supertype(actual: &Type, expected: &Type) -> bool {
    if actual == &Type::Error || expected == &Type::Error {
        return true;
    }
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
        (Type::Error, _) | (_, Type::Error) => true,
        (_, Type::Any) => true,
        (Type::Any, _) => true,
        (a, b) if a == b => true,
        (Type::Color, Type::Vec4) | (Type::Vec4, Type::Color) => true,
        (Type::List(a), Type::List(b)) => is_subtype(a, b),
        (Type::Enum(a), Type::Enum(b)) => a.iter().all(|v| b.contains(v)),
        (Type::Enum(_), Type::Str) => true,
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
                && types.iter().all(|t| matches!(t, Type::Num | Type::Any | Type::Error))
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

/// Extract an expected `(params, ret)` function signature matching `arity` from
/// an expected type (including unions containing a function type).
pub fn expected_function_parts(expected: &Type, arity: usize) -> Option<(&[Type], &Type)> {
    match expected {
        Type::Function { params, ret } if params.len() == arity => {
            Some((params.as_slice(), ret.as_ref()))
        },
        Type::Union(variants) => {
            variants.iter().find_map(|variant| expected_function_parts(variant, arity))
        },
        _ => None,
    }
}

/// Extract an expected list element type from an expected type.
pub fn expected_list_element(expected: &Type) -> Option<&Type> {
    match expected {
        Type::List(inner) => Some(inner.as_ref()),
        Type::Union(variants) => {
            let mut list_elems = variants.iter().filter_map(|variant| match variant {
                Type::List(inner) => Some(inner.as_ref()),
                _ => None,
            });
            let first = list_elems.next()?;
            list_elems.next().is_none().then_some(first)
        },
        _ => None,
    }
}

/// Infer the type of an expression against a type environment.
pub fn infer_expr_type(expr: &Expr, env: &TypeEnv) -> Type {
    infer_expr_type_with_expected(expr, None, env)
}

/// Bidirectional expression type inference: uses `expected` when available to
/// bind unannotated closure parameters and infer empty list literals `{}`.
pub fn infer_expr_type_with_expected(expr: &Expr, expected: Option<&Type>, env: &TypeEnv) -> Type {
    match expr {
        Expr::Num(_) | Expr::Percent(_) | Expr::Angle(_) => Type::Num,
        Expr::Duration(_) => Type::Duration,
        Expr::Unit => Type::Unit,
        Expr::Str(_) => Type::Str,
        Expr::Color(_) => Type::Color,
        Expr::Bool(_) => Type::Bool,
        Expr::Null => Type::Any,
        Expr::Ident(name) => {
            if let Some(enum_ty) = expected.and_then(|exp| matching_enum_variant_type(exp, name)) {
                return enum_ty;
            }
            env.lookup_ident(name)
                .or_else(|| crate::easing::parse_easing_name(name).map(|_| Type::Easing))
                .or_else(|| env.function_type(name))
                .unwrap_or(Type::Any)
        },
        Expr::Path(parts) => env.lookup_path(parts).unwrap_or(Type::Any),
        Expr::QualifiedPath(parts) => env
            .function_type(&parts.join("::"))
            .or_else(|| env.lookup_path(parts))
            .or_else(|| (parts.len() == 2 && parts[0] == "icons").then_some(Type::Str))
            .unwrap_or(Type::Any),
        Expr::Field(receiver, field) => infer_field_expr(expr, receiver, field, env),
        Expr::Index(base, _) => match infer_expr_type(base, env) {
            Type::List(element) => *element,
            Type::Vec2 | Type::Vec3 | Type::Vec4 | Type::Color => Type::Num,
            Type::Str => Type::Str,
            Type::Error => Type::Error,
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
            if items.is_empty() {
                let elem = expected.and_then(expected_list_element).cloned().unwrap_or(Type::Any);
                return Type::List(Box::new(elem));
            }
            let expected_elem = expected.and_then(expected_list_element);
            let types = items
                .iter()
                .map(|item| infer_expr_type_with_expected(item, expected_elem, env))
                .collect::<Vec<_>>();
            Type::List(Box::new(unify_list_element_types(&types).unwrap_or(Type::Error)))
        },
        Expr::Binary(left, op, right) => infer_binary_expr(left, op, right, env),
        Expr::Unary(_, inner) => match infer_expr_type(inner, env) {
            Type::Num => Type::Num,
            Type::Bool => Type::Bool,
            other => other,
        },
        Expr::Call(callee, args) => infer_call_expr(callee, args, env),
        Expr::Closure(params, body) => infer_closure_expr(params, body, expected, env),
        Expr::LetChain(bindings, tail) => {
            let mut local = env.clone();
            local.push_scope();
            for (name, value) in bindings {
                let ty = infer_expr_type(value, &local);
                local.bind(name, ty);
            }
            infer_expr_type_with_expected(tail, expected, &local)
        },
        Expr::Conditional(_, then_expr, else_expr) => {
            let then_ty = infer_expr_type_with_expected(then_expr, expected, env);
            let else_ty = infer_expr_type_with_expected(else_expr, expected, env);
            unify_branch_types(&then_ty, &else_ty).unwrap_or(Type::Error)
        },
        Expr::Match(_, arms) => {
            let types = arms
                .iter()
                .map(|(_, arm)| infer_expr_type_with_expected(arm, expected, env))
                .collect::<Vec<_>>();
            common_type(&types)
        },
        Expr::Construct(name, _) => env.construct_type(name).unwrap_or(Type::Any),
        Expr::Timeline(_) | Expr::Sequence(_) | Expr::Stagger { .. } => Type::Timeline,
    }
}

fn infer_field_expr(expr: &Expr, receiver: &Expr, field: &str, env: &TypeEnv) -> Type {
    if let Some(root) = field_chain_root(expr)
        && matches!(root, "scene" | "theme")
        && let Some(parts) = field_ident_chain(expr)
        && let Some(ty) = env.lookup_path(&parts)
    {
        return ty;
    }
    if animatix_core::property::SPACE3D_VIEW_KWARGS.contains(&field) {
        let is_space_ty = |ty: &str| {
            animatix_core::spatial::role_for_type(ty) == animatix_core::spatial::SpatialRole::Space
        };
        let is_space3d_view = match receiver {
            Expr::Field(space, view_field) if view_field == "view" => {
                matches!(infer_expr_type(space, env), Type::Actor(ref ty) if is_space_ty(ty))
            },
            Expr::Path(parts) if parts.len() >= 2 && parts.last().is_some_and(|p| p == "view") => {
                matches!(
                    env.lookup_path(&parts[..parts.len() - 1]),
                    Some(Type::Actor(ref ty)) if is_space_ty(ty)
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
}

fn infer_binary_expr(left: &Expr, op: &BinaryOp, right: &Expr, env: &TypeEnv) -> Type {
    let left_ty = infer_expr_type(left, env);
    let right_ty = infer_expr_type(right, env);
    if left_ty == Type::Error || right_ty == Type::Error {
        return Type::Error;
    }
    match op {
        BinaryOp::Add
        | BinaryOp::Sub
        | BinaryOp::Mul
        | BinaryOp::Div
        | BinaryOp::Mod
        | BinaryOp::Pow => match (&left_ty, &right_ty) {
            (Type::Str, _) if *op == BinaryOp::Add => Type::Str,
            (Type::Num, Type::Num) => Type::Num,
            (Type::Color, Type::Color) => Type::Color,
            (Type::Vec2, Type::Vec2) | (Type::Vec2, Type::Num) | (Type::Num, Type::Vec2) => {
                Type::Vec2
            },
            (Type::Vec3, Type::Vec3) | (Type::Vec3, Type::Num) | (Type::Num, Type::Vec3) => {
                Type::Vec3
            },
            (Type::Vec4, Type::Vec4) | (Type::Vec4, Type::Num) | (Type::Num, Type::Vec4) => {
                Type::Vec4
            },
            (Type::Duration, Type::Duration) if *op == BinaryOp::Div => Type::Num,
            (Type::Duration, Type::Duration)
            | (Type::Duration, Type::Num)
            | (Type::Num, Type::Duration) => Type::Duration,
            _ => Type::Any,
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
}

fn infer_closure_expr(
    params: &[String],
    body: &Expr,
    expected: Option<&Type>,
    env: &TypeEnv,
) -> Type {
    if let Some((expected_params, expected_ret)) =
        expected.and_then(|exp| expected_function_parts(exp, params.len()))
    {
        let mut local = env.clone();
        local.push_scope();
        for (param, ty) in params.iter().zip(expected_params) {
            local.bind(param, ty.clone());
        }
        let ret = infer_expr_type_with_expected(body, Some(expected_ret), &local);
        return Type::Function {
            params: expected_params.to_vec(),
            ret: Box::new(ret),
        };
    }
    Type::Function {
        params: params.iter().map(|_| Type::Any).collect(),
        ret: Box::new(infer_expr_type(body, env)),
    }
}

fn infer_call_expr(callee: &Expr, args: &[CallArgument], env: &TypeEnv) -> Type {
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
        let arg_types = args.iter().map(|arg| infer_expr_type(&arg.value, env)).collect::<Vec<_>>();
        if let Some(ret) = env.lookup_monomorphized_return(&name, &arg_types) {
            return ret;
        }
        if let Some(ret) = env.function_return_type(&name) {
            return ret;
        }
    }
    if let Expr::Field(receiver, method) = callee {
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
        if (type_accepts_single_actor(&receiver_ty) || matches!(receiver_ty, Type::Component(_)))
            && let Some(Type::Function { params, ret }) = env.function_type(method)
            && params.first().is_some_and(type_accepts_single_actor)
        {
            return *ret;
        }
        if method == "face"
            && let Type::Actor(ty) = &receiver_ty
            && !animatix_core::spatial::role_for_type(ty).face_slots().is_empty()
        {
            return Type::Actor("Plane".into());
        }
        if let Some(recv) = receiver_ty.value_receiver()
            && let Some(op) =
                animatix_core::builtins::value_members::ValueMethod::resolve(recv, method)
        {
            return match op.return_rule() {
                animatix_core::builtins::value_members::MethodReturn::Fixed(ty) => {
                    Type::from_callable_type(&ty)
                },
                animatix_core::builtins::value_members::MethodReturn::ListElement => {
                    match receiver_ty {
                        Type::List(element) => *element,
                        _ => Type::Any,
                    }
                },
            };
        }
        return Type::Any;
    }
    if let Type::Function { ret, .. } = infer_expr_type(callee, env) {
        return *ret;
    }
    if let Some(name) = callee_name(callee) {
        return env.function_return_type(&name).unwrap_or(Type::Any);
    }
    Type::Any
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
    use animatix_core::builtins::value_members::CollectionOp;
    let op = CollectionOp::from_name(name)?;
    if matches!(op, CollectionOp::ListReduce) {
        let initial = infer_expr_type(arg(0, "initial")?, env);
        let item = item_type(arg(1, "list")?);
        let result = infer_callback_return(arg(2, "function")?, &[initial.clone(), item], env);
        return Some(common_type(&[initial, result]));
    }
    let item = match op {
        CollectionOp::Tabulate => infer_callback_return(arg(1, "function")?, &[Type::Num], env),
        CollectionOp::ListMap => {
            let item = item_type(arg(0, "list")?);
            infer_callback_return(arg(1, "function")?, &[item], env)
        },
        CollectionOp::Zip => {
            let left = item_type(arg(0, "left")?);
            let right = item_type(arg(1, "right")?);
            if left == Type::Num && right == Type::Num {
                Type::Vec2
            } else {
                Type::Tuple(vec![left, right])
            }
        },
        CollectionOp::Scan => {
            let initial = infer_expr_type(arg(0, "initial")?, env);
            let item = item_type(arg(1, "list")?);
            let result = infer_callback_return(arg(2, "function")?, &[initial.clone(), item], env);
            common_type(&[initial, result])
        },
        CollectionOp::Repeat => infer_expr_type(arg(0, "value")?, env),
        CollectionOp::ListSlice
        | CollectionOp::ListReverse
        | CollectionOp::ListSwap
        | CollectionOp::ListFilter => item_type(arg(0, "list")?),
        CollectionOp::ListConcat => {
            let left = item_type(arg(0, "left")?);
            let right = item_type(arg(1, "right")?);
            common_type(&[left, right])
        },
        CollectionOp::ListPush => {
            let elem = item_type(arg(0, "list")?);
            let added = infer_expr_type(arg(1, "item")?, env);
            common_type(&[elem, added])
        },
        CollectionOp::ListSet => {
            let elem = item_type(arg(0, "list")?);
            let val = infer_expr_type(arg(2, "value")?, env);
            common_type(&[elem, val])
        },
        CollectionOp::ListReduce => unreachable!("handled above"),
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

fn matching_enum_variant_type(expected: &Type, name: &str) -> Option<Type> {
    match expected {
        Type::Enum(variants) if variants.iter().any(|v| v == name) => {
            Some(Type::Enum(variants.clone()))
        },
        Type::Union(parts) => parts.iter().find_map(|part| match part {
            Type::Enum(variants) if variants.iter().any(|v| v == name) => {
                Some(Type::Enum(variants.clone()))
            },
            _ => None,
        }),
        _ => None,
    }
}
