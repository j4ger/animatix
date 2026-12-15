use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ast::UnaryOp;
use crate::timeline::eval_shared::{eval_binary_op, eval_builtin_fn};
use crate::timeline::modifier_runtime::ir::{BuiltinFn, CompiledExpr};
use crate::timeline::{Timeline, Value};

pub(super) struct Folder<'a> {
    timeline: &'a Timeline,
    shadowed: HashSet<String>,
    pub(super) guards: HashMap<String, Value>,
}

impl<'a> Folder<'a> {
    pub(super) fn new(timeline: &'a Timeline, shadowed: HashSet<String>) -> Self {
        Self {
            timeline,
            shadowed,
            guards: HashMap::new(),
        }
    }

    pub(super) fn expression(
        &mut self,
        expr: &CompiledExpr,
        locals: &HashMap<String, Value>,
    ) -> CompiledExpr {
        match expr {
            CompiledExpr::LoadEnv(name) => locals
                .get(name)
                .cloned()
                .or_else(|| self.global(name))
                .map_or_else(|| expr.clone(), CompiledExpr::Const),
            CompiledExpr::Unary(op, inner) => {
                let inner = self.expression(inner, locals);
                match (op, &inner) {
                    (UnaryOp::Neg, CompiledExpr::Const(Value::Num(number))) => {
                        CompiledExpr::Const(Value::Num(-number))
                    },
                    (UnaryOp::Neg, CompiledExpr::Const(Value::Vec2([x, y]))) => {
                        CompiledExpr::Const(Value::Vec2([-x, -y]))
                    },
                    (UnaryOp::Neg, CompiledExpr::Const(Value::Vec3([x, y, z]))) => {
                        CompiledExpr::Const(Value::Vec3([-x, -y, -z]))
                    },
                    (UnaryOp::Not, CompiledExpr::Const(value)) => {
                        CompiledExpr::Const(Value::Bool(!value.is_truthy()))
                    },
                    _ => CompiledExpr::Unary(op.clone(), Box::new(inner)),
                }
            },
            CompiledExpr::Binary(left, op, right) => {
                let left = self.expression(left, locals);
                let right = self.expression(right, locals);
                if let (CompiledExpr::Const(l), CompiledExpr::Const(r)) = (&left, &right)
                    && let Ok(value) = eval_binary_op(l.clone(), op, r.clone())
                {
                    return CompiledExpr::Const(value);
                }
                CompiledExpr::Binary(Box::new(left), op.clone(), Box::new(right))
            },
            CompiledExpr::Select(condition, yes, no) => {
                let condition = self.expression(condition, locals);
                if let CompiledExpr::Const(value) = &condition {
                    return self.expression(if value.is_truthy() { yes } else { no }, locals);
                }
                CompiledExpr::Select(
                    Box::new(condition),
                    Box::new(self.expression(yes, locals)),
                    Box::new(self.expression(no, locals)),
                )
            },
            CompiledExpr::MakeList(items) => {
                let items: Vec<_> =
                    items.iter().map(|item| self.expression(item, locals)).collect();
                if let Some(values) = constants(&items) {
                    return CompiledExpr::Const(Value::List(values.into()));
                }
                CompiledExpr::MakeList(items)
            },
            CompiledExpr::MakeVec(items) => CompiledExpr::MakeVec(
                items.iter().map(|item| self.expression(item, locals)).collect(),
            ),
            CompiledExpr::Field(base, field) => {
                let base = self.expression(base, locals);
                if let CompiledExpr::Const(value) = &base
                    && let Some(value) = value.read_field(field)
                {
                    return CompiledExpr::Const(value);
                }
                CompiledExpr::Field(Box::new(base), field.clone())
            },
            CompiledExpr::CallBuiltin(builtin, args) => {
                let args: Vec<_> = args.iter().map(|arg| self.expression(arg, locals)).collect();
                if let Some(name) = pure_builtin(builtin)
                    && let Some(values) = constants(&args)
                    && values.iter().all(|value| matches!(value, Value::Num(_)))
                    && !locals.contains_key(name)
                    && !self.shadowed.contains(name)
                    && let Some(binding) = self.timeline.env_base.get(name)
                    && crate::timeline::builtins::is_standard_binding(name, Some(binding))
                    && let Ok(value) = eval_builtin_fn(name, &values)
                {
                    self.guards.entry(name.to_owned()).or_insert_with(|| binding.clone());
                    return CompiledExpr::Const(value);
                }
                CompiledExpr::CallBuiltin(builtin.clone(), args)
            },
            CompiledExpr::CallNamed(name, args) => {
                let folded_args: Vec<_> = args
                    .iter()
                    .map(|(kw, arg)| (kw.clone(), self.expression(arg, locals)))
                    .collect();
                if name == "range"
                    && folded_args.iter().all(|(kw, _)| kw.is_none())
                    && (folded_args.len() == 2 || folded_args.len() == 3)
                    && !locals.contains_key("range")
                    && !self.shadowed.contains("range")
                    && let Some(binding @ Value::NativeFn(func)) =
                        self.timeline.env_base.get("range")
                    && crate::timeline::builtins::is_standard_binding("range", Some(binding))
                {
                    let arg_exprs: Vec<_> =
                        folded_args.iter().map(|(_, arg)| arg.clone()).collect();
                    if let Some(mut values) = constants(&arg_exprs) {
                        if values.len() == 2 {
                            values.push(Value::Num(1.0));
                        }
                        if let Ok(value @ Value::List(_)) = func(&values, &self.timeline.env) {
                            self.guards
                                .entry("range".to_owned())
                                .or_insert_with(|| binding.clone());
                            return CompiledExpr::Const(value);
                        }
                    }
                }
                if let Some(inlined) = self.try_inline_closure_call(name, &folded_args, locals) {
                    return inlined;
                }
                CompiledExpr::CallNamed(name.clone(), folded_args)
            },
            _ => expr.clone(), // Geometry, nested lexical scopes and dynamic callables stay live.
        }
    }

    fn global(&mut self, name: &str) -> Option<Value> {
        if matches!(name, "t" | "scene_width" | "scene_height" | "w" | "h" | "center")
            || name.contains('.')
            || self.shadowed.contains(name)
        {
            return None;
        }
        let value = self.timeline.env_base.get(name)?;
        if !is_constant(value) {
            return None;
        }
        self.guards.entry(name.to_owned()).or_insert_with(|| value.clone());
        Some(value.clone())
    }

    fn try_inline_closure_call(
        &mut self,
        name: &str,
        args: &[(Option<String>, CompiledExpr)],
        locals: &HashMap<String, Value>,
    ) -> Option<CompiledExpr> {
        if locals.contains_key(name)
            || self.shadowed.contains(name)
            || args.iter().any(|(kw, _)| kw.is_some())
        {
            return None;
        }
        let binding = self.timeline.env_base.get(name)?;
        let Value::Closure(params, body, captures) = binding else {
            return None;
        };
        if params.len() != args.len() {
            return None;
        }
        let mut budget = MAX_INLINE_NODES;
        let mut pending_guards: Vec<(String, Value)> = vec![(name.to_owned(), binding.clone())];
        let mut subst: HashMap<&str, CompiledExpr> = HashMap::with_capacity(params.len());
        for (param, (_, arg_expr)) in params.iter().zip(args.iter()) {
            subst.insert(param.as_str(), arg_expr.clone());
        }
        let inlined = self.inline_expr(
            body,
            &subst,
            captures,
            MAX_INLINE_DEPTH,
            &mut budget,
            &mut pending_guards,
        )?;
        for (guard_name, guard_val) in pending_guards {
            self.guards.entry(guard_name).or_insert(guard_val);
        }
        Some(self.expression(&inlined, locals))
    }

    fn inline_expr(
        &self,
        expr: &CompiledExpr,
        subst: &HashMap<&str, CompiledExpr>,
        captures: &crate::timeline::env::CapturedEnv,
        depth: usize,
        budget: &mut usize,
        pending_guards: &mut Vec<(String, Value)>,
    ) -> Option<CompiledExpr> {
        *budget = budget.checked_sub(1)?;
        match expr {
            CompiledExpr::Const(_) => Some(expr.clone()),
            CompiledExpr::LoadEnv(name) => {
                if let Some(arg) = subst.get(name.as_str()) {
                    let cost = expr_node_count(arg);
                    *budget = budget.checked_sub(cost.saturating_sub(1))?;
                    return Some(arg.clone());
                }
                if let Some(val) = captures.0.get(name) {
                    if is_constant(val) {
                        return Some(CompiledExpr::Const(val.clone()));
                    }
                    return None;
                }
                if matches!(
                    name.as_str(),
                    "t" | "scene_width" | "scene_height" | "w" | "h" | "center"
                ) || name.contains('.')
                    || self.shadowed.contains(name)
                {
                    return None;
                }
                let val = self.timeline.env_base.get(name)?;
                if !is_constant(val) {
                    return None;
                }
                pending_guards.push((name.clone(), val.clone()));
                Some(CompiledExpr::Const(val.clone()))
            },
            CompiledExpr::Unary(op, inner) => Some(CompiledExpr::Unary(
                op.clone(),
                Box::new(self.inline_expr(
                    inner,
                    subst,
                    captures,
                    depth,
                    budget,
                    pending_guards,
                )?),
            )),
            CompiledExpr::Binary(left, op, right) => Some(CompiledExpr::Binary(
                Box::new(self.inline_expr(left, subst, captures, depth, budget, pending_guards)?),
                op.clone(),
                Box::new(self.inline_expr(
                    right,
                    subst,
                    captures,
                    depth,
                    budget,
                    pending_guards,
                )?),
            )),
            CompiledExpr::Select(cond, yes, no) => Some(CompiledExpr::Select(
                Box::new(self.inline_expr(cond, subst, captures, depth, budget, pending_guards)?),
                Box::new(self.inline_expr(yes, subst, captures, depth, budget, pending_guards)?),
                Box::new(self.inline_expr(no, subst, captures, depth, budget, pending_guards)?),
            )),
            CompiledExpr::MakeVec(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.inline_expr(
                        item,
                        subst,
                        captures,
                        depth,
                        budget,
                        pending_guards,
                    )?);
                }
                Some(CompiledExpr::MakeVec(out))
            },
            CompiledExpr::CallBuiltin(builtin, args) => {
                let bname = crate::timeline::modifier_runtime::ir::eval::builtin_name(builtin);
                if self.shadowed.contains(bname)
                    || !crate::timeline::builtins::is_standard_binding(
                        bname,
                        self.timeline.env_base.get(bname),
                    )
                {
                    return None;
                }
                let mut out = Vec::with_capacity(args.len());
                for arg in args {
                    out.push(self.inline_expr(
                        arg,
                        subst,
                        captures,
                        depth,
                        budget,
                        pending_guards,
                    )?);
                }
                Some(CompiledExpr::CallBuiltin(builtin.clone(), out))
            },
            CompiledExpr::CallNamed(callee, args) => {
                if depth == 0
                    || args.iter().any(|(kw, _)| kw.is_some())
                    || subst.contains_key(callee.as_str())
                {
                    return None;
                }
                let mut inlined_args = Vec::with_capacity(args.len());
                for (_, arg) in args {
                    inlined_args.push(self.inline_expr(
                        arg,
                        subst,
                        captures,
                        depth,
                        budget,
                        pending_guards,
                    )?);
                }
                let (c_params, c_body, c_captures) = if let Some(val) = captures.0.get(callee) {
                    let Value::Closure(p, b, c) = val else {
                        return None;
                    };
                    (p, b, c)
                } else {
                    if self.shadowed.contains(callee) {
                        return None;
                    }
                    let binding = self.timeline.env_base.get(callee)?;
                    let Value::Closure(p, b, c) = binding else {
                        return None;
                    };
                    pending_guards.push((callee.clone(), binding.clone()));
                    (p, b, c)
                };
                if c_params.len() != inlined_args.len() {
                    return None;
                }
                let mut nested_subst: HashMap<&str, CompiledExpr> =
                    HashMap::with_capacity(c_params.len());
                for (p, a) in c_params.iter().zip(inlined_args) {
                    nested_subst.insert(p.as_str(), a);
                }
                self.inline_expr(
                    c_body,
                    &nested_subst,
                    c_captures,
                    depth - 1,
                    budget,
                    pending_guards,
                )
            },
            CompiledExpr::LetChain(bindings, tail) => {
                let mut local_subst = subst.clone();
                for (let_name, let_expr) in bindings {
                    let val = self.inline_expr(
                        let_expr,
                        &local_subst,
                        captures,
                        depth,
                        budget,
                        pending_guards,
                    )?;
                    local_subst.insert(let_name.as_str(), val);
                }
                self.inline_expr(tail, &local_subst, captures, depth, budget, pending_guards)
            },
            _ => None,
        }
    }
}

const MAX_INLINE_DEPTH: usize = 4;
const MAX_INLINE_NODES: usize = 160;

fn expr_node_count(expr: &CompiledExpr) -> usize {
    match expr {
        CompiledExpr::Const(_) | CompiledExpr::LoadEnv(_) | CompiledExpr::ModifierLocal(..) => 1,
        CompiledExpr::Unary(_, inner) | CompiledExpr::Field(inner, _) => 1 + expr_node_count(inner),
        CompiledExpr::Binary(l, _, r) => 1 + expr_node_count(l) + expr_node_count(r),
        CompiledExpr::Select(c, y, n) => {
            1 + expr_node_count(c) + expr_node_count(y) + expr_node_count(n)
        },
        CompiledExpr::MakeVec(items)
        | CompiledExpr::MakeList(items)
        | CompiledExpr::CallBuiltin(_, items) => {
            1 + items.iter().map(expr_node_count).sum::<usize>()
        },
        CompiledExpr::CallNamed(_, args) => {
            1 + args.iter().map(|(_, a)| expr_node_count(a)).sum::<usize>()
        },
        _ => 16,
    }
}

fn constants(exprs: &[CompiledExpr]) -> Option<Vec<Value>> {
    exprs
        .iter()
        .map(|expr| match expr {
            CompiledExpr::Const(value) => Some(value.clone()),
            _ => None, // A dynamic operand is evaluated in the VM.
        })
        .collect()
}

fn pure_builtin(builtin: &BuiltinFn) -> Option<&'static str> {
    Some(match builtin {
        BuiltinFn::Sin => "sin",
        BuiltinFn::Cos => "cos",
        BuiltinFn::Sqrt => "sqrt",
        BuiltinFn::Abs => "abs",
        BuiltinFn::Exp => "exp",
        BuiltinFn::Min => "min",
        BuiltinFn::Max => "max",
        BuiltinFn::Pow => "pow",
        _ => return None, // Extend only for functions with audited numeric semantics.
    })
}

fn is_constant(value: &Value) -> bool {
    match value {
        Value::Num(_) | Value::Bool(_) | Value::Str(_) => true,
        Value::List(items) => items.iter().all(is_constant),
        _ => false, // Actor references and captures can have scene-dependent behavior.
    }
}

pub(super) fn same_value(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Num(a), Value::Num(b)) => a.to_bits() == b.to_bits(),
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Str(a), Value::Str(b)) => a == b,
        (Value::List(a), Value::List(b)) => {
            Arc::ptr_eq(a, b)
                || (a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| same_value(a, b)))
        },
        (Value::NativeFn(a), Value::NativeFn(b)) => Arc::ptr_eq(a, b),
        (Value::Closure(pa, ba, ca), Value::Closure(pb, bb, cb)) => {
            Arc::ptr_eq(&ca.0, &cb.0) && pa == pb && ba == bb
        },
        _ => false, // Unexpected types restore normal execution.
    }
}
