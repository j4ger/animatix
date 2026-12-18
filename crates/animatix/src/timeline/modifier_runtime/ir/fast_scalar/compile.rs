use super::super::types::{BuiltinFn, CompiledExpr};
use super::FastScalarExpr;
use crate::ast::{BinaryOp, UnaryOp};
use crate::timeline::env::CapturedEnv;
use crate::timeline::{Environment, Value};

pub(crate) fn boolean_result(expr: &CompiledExpr) -> bool {
    match expr {
        CompiledExpr::Const(Value::Bool(_)) | CompiledExpr::Unary(UnaryOp::Not, _) => true,
        CompiledExpr::Binary(_, op, _) => matches!(
            op,
            BinaryOp::Eq
                | BinaryOp::Neq
                | BinaryOp::Lt
                | BinaryOp::Gt
                | BinaryOp::Lte
                | BinaryOp::Gte
                | BinaryOp::And
                | BinaryOp::Or
        ),
        CompiledExpr::Select(_, yes, no) => boolean_result(yes) && boolean_result(no),
        CompiledExpr::LetChain(_, tail) => boolean_result(tail),
        _ => false, // Remaining scalar leaves are numeric or use generic evaluation.
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FastSlotKey<'a> {
    Env(&'a str),
    Local(usize, &'a str),
}

pub(super) fn build_unary_expr(op: &UnaryOp, inner: FastScalarExpr) -> Option<FastScalarExpr> {
    match op {
        UnaryOp::Neg => Some(FastScalarExpr::Neg(Box::new(inner))),
        UnaryOp::Not => Some(FastScalarExpr::Not(Box::new(inner))),
        UnaryOp::Ref => None,
    }
}

pub(super) fn build_binary_expr(
    op: &BinaryOp,
    l: FastScalarExpr,
    r: FastScalarExpr,
    fuse_mul_add: bool,
) -> FastScalarExpr {
    match op {
        BinaryOp::Add if fuse_mul_add => match (l, r) {
            (FastScalarExpr::Mul(a, b), r) => FastScalarExpr::MulAdd(a, b, Box::new(r)),
            (l, FastScalarExpr::Mul(a, b)) => FastScalarExpr::MulAdd(a, b, Box::new(l)),
            (l, r) => FastScalarExpr::Add(Box::new(l), Box::new(r)),
        },
        BinaryOp::Add => FastScalarExpr::Add(Box::new(l), Box::new(r)),
        BinaryOp::Sub => FastScalarExpr::Sub(Box::new(l), Box::new(r)),
        BinaryOp::Mul => FastScalarExpr::Mul(Box::new(l), Box::new(r)),
        BinaryOp::Div => FastScalarExpr::Div(Box::new(l), Box::new(r)),
        BinaryOp::Mod => FastScalarExpr::Mod(Box::new(l), Box::new(r)),
        BinaryOp::Pow => FastScalarExpr::Pow(Box::new(l), Box::new(r)),
        BinaryOp::Eq => FastScalarExpr::Eq(Box::new(l), Box::new(r)),
        BinaryOp::Neq => FastScalarExpr::Neq(Box::new(l), Box::new(r)),
        BinaryOp::Lt => FastScalarExpr::Lt(Box::new(l), Box::new(r)),
        BinaryOp::Gt => FastScalarExpr::Gt(Box::new(l), Box::new(r)),
        BinaryOp::Lte => FastScalarExpr::Lte(Box::new(l), Box::new(r)),
        BinaryOp::Gte => FastScalarExpr::Gte(Box::new(l), Box::new(r)),
        BinaryOp::And => FastScalarExpr::And(Box::new(l), Box::new(r)),
        BinaryOp::Or => FastScalarExpr::Or(Box::new(l), Box::new(r)),
    }
}

pub(super) fn compile_builtin_call<'a, F>(
    builtin: &BuiltinFn,
    args: &'a [CompiledExpr],
    compile: &mut F,
) -> Option<FastScalarExpr>
where
    F: FnMut(&'a CompiledExpr) -> Option<FastScalarExpr>,
{
    match (builtin, args) {
        (BuiltinFn::Sin, [a]) => Some(FastScalarExpr::Sin(Box::new(compile(a)?))),
        (BuiltinFn::Cos, [a]) => Some(FastScalarExpr::Cos(Box::new(compile(a)?))),
        (BuiltinFn::Tan, [a]) => Some(FastScalarExpr::Tan(Box::new(compile(a)?))),
        (BuiltinFn::Sqrt, [a]) => Some(FastScalarExpr::Sqrt(Box::new(compile(a)?))),
        (BuiltinFn::Exp, [a]) => Some(FastScalarExpr::Exp(Box::new(compile(a)?))),
        (BuiltinFn::Log, [a]) => Some(FastScalarExpr::Log(Box::new(compile(a)?))),
        (BuiltinFn::Abs, [a]) => Some(FastScalarExpr::Abs(Box::new(compile(a)?))),
        (BuiltinFn::Floor, [a]) => Some(FastScalarExpr::Floor(Box::new(compile(a)?))),
        (BuiltinFn::Ceil, [a]) => Some(FastScalarExpr::Ceil(Box::new(compile(a)?))),
        (BuiltinFn::Round, [a]) => Some(FastScalarExpr::Round(Box::new(compile(a)?))),
        (BuiltinFn::Signum, [a]) => Some(FastScalarExpr::Signum(Box::new(compile(a)?))),
        (BuiltinFn::Fract, [a]) => Some(FastScalarExpr::Fract(Box::new(compile(a)?))),
        (BuiltinFn::Deg, [a]) => Some(FastScalarExpr::Deg(Box::new(compile(a)?))),
        (BuiltinFn::Rad, [a]) => Some(FastScalarExpr::Rad(Box::new(compile(a)?))),
        (BuiltinFn::Min, [a, b]) => {
            let lhs = compile(a)?;
            let rhs = compile(b)?;
            Some(FastScalarExpr::Min(Box::new(lhs), Box::new(rhs)))
        },
        (BuiltinFn::Max, [a, b]) => {
            let lhs = compile(a)?;
            let rhs = compile(b)?;
            Some(FastScalarExpr::Max(Box::new(lhs), Box::new(rhs)))
        },
        (BuiltinFn::Clamp, [a, b, c]) => {
            let val = compile(a)?;
            let lo = compile(b)?;
            let hi = compile(c)?;
            Some(FastScalarExpr::Clamp(Box::new(val), Box::new(lo), Box::new(hi)))
        },
        (BuiltinFn::Lerp, [a, b, c]) => {
            let start = compile(a)?;
            let end = compile(b)?;
            let t = compile(c)?;
            Some(FastScalarExpr::Lerp(Box::new(start), Box::new(end), Box::new(t)))
        },
        (BuiltinFn::Hypot, [a, b]) => {
            let lhs = compile(a)?;
            let rhs = compile(b)?;
            Some(FastScalarExpr::Hypot(Box::new(lhs), Box::new(rhs)))
        },
        (BuiltinFn::Pow, [a, b]) => {
            let lhs = compile(a)?;
            let rhs = compile(b)?;
            Some(FastScalarExpr::Pow(Box::new(lhs), Box::new(rhs)))
        },
        (BuiltinFn::Rem, [a, b]) => {
            let lhs = compile(a)?;
            let rhs = compile(b)?;
            Some(FastScalarExpr::Mod(Box::new(lhs), Box::new(rhs)))
        },
        (BuiltinFn::Step, [a, b]) => {
            let edge = compile(a)?;
            let x = compile(b)?;
            Some(FastScalarExpr::Step(Box::new(edge), Box::new(x)))
        },
        (BuiltinFn::Atan2, [a, b]) => {
            let y = compile(a)?;
            let x = compile(b)?;
            Some(FastScalarExpr::Atan2(Box::new(y), Box::new(x)))
        },
        (BuiltinFn::Atan, [a]) => Some(FastScalarExpr::Atan(Box::new(compile(a)?))),
        (BuiltinFn::SeededRand, [a]) => Some(FastScalarExpr::SeededRand(Box::new(compile(a)?))),
        (BuiltinFn::SeededNoise, [a, b]) => {
            let seed = compile(a)?;
            let val = compile(b)?;
            Some(FastScalarExpr::SeededNoise(Box::new(seed), Box::new(val)))
        },
        _ => None,
    }
}

fn intern_slot<'a>(slots: &mut Vec<FastSlotKey<'a>>, key: FastSlotKey<'a>) -> usize {
    if let Some(idx) = slots.iter().position(|k| *k == key) {
        idx
    } else {
        let idx = slots.len();
        slots.push(key);
        idx
    }
}

pub(crate) fn compile_fast_scalar<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slot_names: &mut Vec<&'a str>,
) -> Option<FastScalarExpr> {
    let mut keys: Vec<FastSlotKey<'a>> = slot_names.iter().copied().map(FastSlotKey::Env).collect();
    let compiled = compile_fast_scalar_slots(expr, arg_name, &mut keys)?;
    if keys.iter().any(|k| matches!(k, FastSlotKey::Local(..))) {
        return None;
    }
    *slot_names = keys
        .into_iter()
        .map(|k| match k {
            FastSlotKey::Env(name) => name,
            FastSlotKey::Local(..) => unreachable!(),
        })
        .collect();
    Some(compiled)
}

pub(crate) fn compile_fast_scalar_slots<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slots: &mut Vec<FastSlotKey<'a>>,
) -> Option<FastScalarExpr> {
    match expr {
        CompiledExpr::Const(Value::Num(n)) => Some(FastScalarExpr::Const(*n)),
        CompiledExpr::Const(Value::Bool(b)) => {
            Some(FastScalarExpr::Const(if *b { 1.0 } else { 0.0 }))
        },
        CompiledExpr::LoadEnv(name) => {
            if name == arg_name {
                Some(FastScalarExpr::Arg)
            } else {
                let slot = intern_slot(slots, FastSlotKey::Env(name.as_str()));
                Some(FastScalarExpr::Slot(slot))
            }
        },
        CompiledExpr::ModifierLocal(local_idx, name) => {
            let slot = intern_slot(slots, FastSlotKey::Local(*local_idx, name.as_str()));
            Some(FastScalarExpr::Slot(slot))
        },
        CompiledExpr::Unary(op, inner) => {
            if matches!(op, UnaryOp::Ref) || (*op == UnaryOp::Neg && boolean_result(inner)) {
                return None;
            }
            let inner_fast = compile_fast_scalar_slots(inner, arg_name, slots)?;
            build_unary_expr(op, inner_fast)
        },
        CompiledExpr::Binary(left, op, right) => {
            if matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::Mod
                    | BinaryOp::Pow
            ) && (boolean_result(left) || boolean_result(right))
            {
                return None;
            }
            let l = compile_fast_scalar_slots(left, arg_name, slots)?;
            let r = compile_fast_scalar_slots(right, arg_name, slots)?;
            Some(build_binary_expr(op, l, r, true))
        },
        CompiledExpr::Select(cond, then_expr, else_expr) => {
            let c = compile_fast_scalar_slots(cond, arg_name, slots)?;
            let t = compile_fast_scalar_slots(then_expr, arg_name, slots)?;
            let e = compile_fast_scalar_slots(else_expr, arg_name, slots)?;
            Some(FastScalarExpr::Select(Box::new(c), Box::new(t), Box::new(e)))
        },
        CompiledExpr::CallBuiltin(_, args) if args.iter().any(boolean_result) => None,
        CompiledExpr::CallBuiltin(builtin, args) => {
            compile_builtin_call(builtin, args, &mut |arg| {
                compile_fast_scalar_slots(arg, arg_name, slots)
            })
        },
        CompiledExpr::CallNamed(name, args) if args.len() == 1 && args[0].0.is_none() => {
            match name.as_str() {
                "deg_to_rad" => Some(FastScalarExpr::Deg(Box::new(compile_fast_scalar_slots(
                    &args[0].1, arg_name, slots,
                )?))),
                "rad_to_deg" => Some(FastScalarExpr::Rad(Box::new(compile_fast_scalar_slots(
                    &args[0].1, arg_name, slots,
                )?))),
                _ => None,
            }
        },
        _ => None,
    }
}

/// Compile a scalar specialization only when every intrinsic call resolves to
/// the standard library implementation in the current lexical environment.
/// The full VM remains the fallback for a user or plugin shadow of a builtin.
pub(crate) fn compile_fast_scalar_with_env<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slot_names: &mut Vec<&'a str>,
    env: &Environment,
) -> Option<FastScalarExpr> {
    if !fast_scalar_intrinsics_are_standard(expr, env) {
        return None;
    }
    compile_fast_scalar(expr, arg_name, slot_names)
}

/// Compile a vector specialization after the same lexical intrinsic check.
pub(crate) fn compile_fast_vec2_with_env<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slot_names: &mut Vec<&'a str>,
    env: &Environment,
) -> Option<(FastScalarExpr, FastScalarExpr)> {
    if !fast_scalar_intrinsics_are_standard(expr, env) {
        return None;
    }
    compile_fast_vec2(expr, arg_name, slot_names)
}

pub(super) fn builtin_name(builtin: &BuiltinFn) -> &'static str {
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
        BuiltinFn::Atan => "atan",
        BuiltinFn::SeededNoise => "seeded_noise",
    }
}

/// Check intrinsic identity separately from compilation so cached plot
/// programs are revalidated against each lexical environment on cache hits.
pub(crate) fn fast_scalar_intrinsics_are_standard(expr: &CompiledExpr, env: &Environment) -> bool {
    match expr {
        CompiledExpr::CallBuiltin(builtin, args) => {
            crate::timeline::builtins::is_standard_callable(builtin_name(builtin), env)
                && args.iter().all(|argument| fast_scalar_intrinsics_are_standard(argument, env))
        },
        CompiledExpr::Field(base, _) | CompiledExpr::Unary(_, base) => {
            fast_scalar_intrinsics_are_standard(base, env)
        },
        CompiledExpr::Index(base, idx) => {
            fast_scalar_intrinsics_are_standard(base, env)
                && fast_scalar_intrinsics_are_standard(idx, env)
        },
        CompiledExpr::Binary(left, _, right) => {
            fast_scalar_intrinsics_are_standard(left, env)
                && fast_scalar_intrinsics_are_standard(right, env)
        },
        CompiledExpr::Select(condition, yes, no) => {
            fast_scalar_intrinsics_are_standard(condition, env)
                && fast_scalar_intrinsics_are_standard(yes, env)
                && fast_scalar_intrinsics_are_standard(no, env)
        },
        CompiledExpr::MakeVec(items) | CompiledExpr::MakeList(items) => {
            items.iter().all(|item| fast_scalar_intrinsics_are_standard(item, env))
        },
        CompiledExpr::CallNamed(name, args) => {
            let helper_ok = if matches!(name.as_str(), "deg_to_rad" | "rad_to_deg") {
                crate::timeline::builtins::is_standard_callable(name, env)
            } else {
                true
            };
            helper_ok && args.iter().all(|(_, arg)| fast_scalar_intrinsics_are_standard(arg, env))
        },
        CompiledExpr::CallValue(callee, args) => {
            fast_scalar_intrinsics_are_standard(callee, env)
                && args.iter().all(|(_, arg)| fast_scalar_intrinsics_are_standard(arg, env))
        },
        CompiledExpr::LetChain(bindings, tail) => {
            bindings.iter().all(|(_, rhs)| fast_scalar_intrinsics_are_standard(rhs, env))
                && fast_scalar_intrinsics_are_standard(tail, env)
        },
        _ => true,
    }
}

pub(crate) fn compile_fast_vec2<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slot_names: &mut Vec<&'a str>,
) -> Option<(FastScalarExpr, FastScalarExpr)> {
    let mut keys: Vec<FastSlotKey<'a>> = slot_names.iter().copied().map(FastSlotKey::Env).collect();
    let compiled = compile_fast_vec2_slots(expr, arg_name, &mut keys)?;
    if keys.iter().any(|k| matches!(k, FastSlotKey::Local(..))) {
        return None;
    }
    *slot_names = keys
        .into_iter()
        .map(|k| match k {
            FastSlotKey::Env(name) => name,
            FastSlotKey::Local(..) => unreachable!(),
        })
        .collect();
    Some(compiled)
}

pub(crate) fn compile_fast_vec2_slots<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slots: &mut Vec<FastSlotKey<'a>>,
) -> Option<(FastScalarExpr, FastScalarExpr)> {
    if let CompiledExpr::MakeVec(items) = expr
        && items.len() == 2
        && !items.iter().any(boolean_result)
    {
        let x = compile_fast_scalar_slots(&items[0], arg_name, slots)?;
        let y = compile_fast_scalar_slots(&items[1], arg_name, slots)?;
        return Some((x, y));
    }
    None
}

pub(crate) fn compile_fast_vec3_slots<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slots: &mut Vec<FastSlotKey<'a>>,
) -> Option<(FastScalarExpr, FastScalarExpr, FastScalarExpr)> {
    if let CompiledExpr::MakeVec(items) = expr
        && items.len() == 3
        && !items.iter().any(boolean_result)
    {
        let x = compile_fast_scalar_slots(&items[0], arg_name, slots)?;
        let y = compile_fast_scalar_slots(&items[1], arg_name, slots)?;
        let z = compile_fast_scalar_slots(&items[2], arg_name, slots)?;
        return Some((x, y, z));
    }
    None
}

/// Mark every slot index that is consumed in a numeric (non-boolean-condition) context.
pub(crate) fn mark_numeric_slots(expr: &FastScalarExpr, as_condition: bool, numeric: &mut [bool]) {
    match expr {
        FastScalarExpr::Const(_) | FastScalarExpr::Arg => {},
        FastScalarExpr::Slot(idx) => {
            if !as_condition && let Some(flag) = numeric.get_mut(*idx) {
                *flag = true;
            }
        },
        FastScalarExpr::Not(inner) => mark_numeric_slots(inner, true, numeric),
        FastScalarExpr::And(l, r) | FastScalarExpr::Or(l, r) => {
            mark_numeric_slots(l, true, numeric);
            mark_numeric_slots(r, true, numeric);
        },
        FastScalarExpr::Select(cond, then_expr, else_expr) => {
            mark_numeric_slots(cond, true, numeric);
            mark_numeric_slots(then_expr, as_condition, numeric);
            mark_numeric_slots(else_expr, as_condition, numeric);
        },
        FastScalarExpr::Neg(inner)
        | FastScalarExpr::Sin(inner)
        | FastScalarExpr::Cos(inner)
        | FastScalarExpr::Tan(inner)
        | FastScalarExpr::Sqrt(inner)
        | FastScalarExpr::Exp(inner)
        | FastScalarExpr::Log(inner)
        | FastScalarExpr::Abs(inner)
        | FastScalarExpr::Floor(inner)
        | FastScalarExpr::Ceil(inner)
        | FastScalarExpr::Round(inner)
        | FastScalarExpr::Signum(inner)
        | FastScalarExpr::Fract(inner)
        | FastScalarExpr::Deg(inner)
        | FastScalarExpr::Rad(inner)
        | FastScalarExpr::Atan(inner)
        | FastScalarExpr::SeededRand(inner) => mark_numeric_slots(inner, false, numeric),
        FastScalarExpr::Add(l, r)
        | FastScalarExpr::Sub(l, r)
        | FastScalarExpr::Mul(l, r)
        | FastScalarExpr::Div(l, r)
        | FastScalarExpr::Mod(l, r)
        | FastScalarExpr::Pow(l, r)
        | FastScalarExpr::Eq(l, r)
        | FastScalarExpr::Neq(l, r)
        | FastScalarExpr::Lt(l, r)
        | FastScalarExpr::Gt(l, r)
        | FastScalarExpr::Lte(l, r)
        | FastScalarExpr::Gte(l, r)
        | FastScalarExpr::Min(l, r)
        | FastScalarExpr::Max(l, r)
        | FastScalarExpr::Hypot(l, r)
        | FastScalarExpr::Step(l, r)
        | FastScalarExpr::Atan2(l, r)
        | FastScalarExpr::SeededNoise(l, r) => {
            mark_numeric_slots(l, false, numeric);
            mark_numeric_slots(r, false, numeric);
        },
        FastScalarExpr::MulAdd(a, b, c)
        | FastScalarExpr::Clamp(a, b, c)
        | FastScalarExpr::Lerp(a, b, c) => {
            mark_numeric_slots(a, false, numeric);
            mark_numeric_slots(b, false, numeric);
            mark_numeric_slots(c, false, numeric);
        },
    }
}

pub(crate) fn resolve_slot_values(
    slot_names: &[&str],
    env: &Environment,
    captures: &CapturedEnv,
    out: &mut Vec<f64>,
) -> bool {
    out.clear();
    for name in slot_names {
        if let Some(Value::Num(n)) = env.get_path(name) {
            out.push(n);
        } else if let Some(Value::Num(n)) = captures.0.get(*name) {
            out.push(*n);
        } else {
            return false;
        }
    }
    true
}
