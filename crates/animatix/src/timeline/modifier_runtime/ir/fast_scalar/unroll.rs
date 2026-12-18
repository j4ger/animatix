//! Static-bound `for`-loop unrolling for pure `UserFn` bodies.
//!
//! Lowers straight-line pure function bodies — including static-bound numeric
//! accumulator `for` loops up to [`MAX_UNROLL_ITERS`] iterations — into a single
//! [`CompiledExpr`] (`LetChain` / `Select`) with hygienic synthetic variable
//! renaming so loop bindings never shadow outer variables. Any dynamic bounds,
//! oversized loops, side effects, or unsupported statements cleanly return `None`
//! so execution falls back to the general interpreter.

use std::collections::HashMap;
use std::sync::Arc;

use super::super::lower::compile_expr;
use super::super::types::CompiledExpr;
use crate::ast::{AssignOp, BinaryOp, CallArgument, Expr, LoopPattern, Stmt, UnaryOp};
use crate::timeline::Value;

/// Maximum number of iterations allowed when statically unrolling a `for` loop.
pub(crate) const MAX_UNROLL_ITERS: usize = 64;

/// Upper bound on total `LetChain` bindings emitted across unrolled loops to
/// prevent exponential blowup from nested loops.
const MAX_UNROLL_BINDINGS: usize = 512;

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

struct UnrollState {
    lets: Vec<(String, CompiledExpr)>,
    env_map: HashMap<String, String>,
    const_nums: HashMap<String, f64>,
    next_id: usize,
}

impl UnrollState {
    fn new() -> Self {
        Self {
            lets: Vec::new(),
            env_map: HashMap::new(),
            const_nums: HashMap::new(),
            next_id: 0,
        }
    }

    fn fork_branch(&self) -> Self {
        Self {
            lets: Vec::new(),
            env_map: self.env_map.clone(),
            const_nums: self.const_nums.clone(),
            next_id: self.next_id,
        }
    }

    fn fresh_name(&mut self, base: &str) -> String {
        let id = self.next_id;
        self.next_id += 1;
        format!("__amx_u{id}_{base}")
    }

    fn resolve_name(&self, name: &str) -> String {
        self.env_map.get(name).cloned().unwrap_or_else(|| name.to_string())
    }

    fn push_binding(
        &mut self,
        source_name: &str,
        rhs: CompiledExpr,
        const_val: Option<f64>,
    ) -> Option<()> {
        if self.lets.len() >= MAX_UNROLL_BINDINGS {
            return None;
        }
        let synth = self.fresh_name(source_name);
        self.lets.push((synth.clone(), rhs));
        self.env_map.insert(source_name.to_string(), synth);
        if let Some(n) = const_val {
            self.const_nums.insert(source_name.to_string(), n);
        } else {
            self.const_nums.remove(source_name);
        }
        Some(())
    }
}

/// Lower a straight-line pure `UserFn` body (`[LetDecl*, ForLoop*, Assignment*, Return(expr)]`
/// or nested blocks/conditionals with returning branches) into a single [`CompiledExpr`].
pub(crate) fn extract_straight_line_user_fn_body(stmts: &[Stmt]) -> Option<CompiledExpr> {
    let mut state = UnrollState::new();
    extract_returning_body(stmts, &mut state)
}

fn extract_returning_body(stmts: &[Stmt], state: &mut UnrollState) -> Option<CompiledExpr> {
    for stmt in stmts {
        match stmt {
            Stmt::Comment(..) | Stmt::TypeAlias { .. } => {},
            Stmt::LetDecl { name, value, .. } => {
                unroll_let_decl(name, value, state)?;
            },
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                modifiers,
                easing,
                ..
            } => {
                if !target.is_empty() || !modifiers.is_empty() || easing.is_some() {
                    return None;
                }
                unroll_assignment(property, *op, value, state)?;
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                modifiers,
                ..
            } => {
                if !modifiers.is_empty() {
                    return None;
                }
                unroll_for_loop(var, index_var.as_deref(), iterable, body, state)?;
            },
            Stmt::Return {
                value: Some(ret_expr),
                ..
            } => {
                let tail = rename_compiled_expr(compile_expr(ret_expr).ok()?, &state.env_map);
                let lets = std::mem::take(&mut state.lets);
                return Some(wrap_lets(lets, tail));
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch: Some(else_branch),
                ..
            } => {
                let cond = rename_compiled_expr(compile_expr(condition).ok()?, &state.env_map);
                let mut then_state = state.fork_branch();
                let mut else_state = state.fork_branch();
                if let (Some(yes), Some(no)) = (
                    extract_returning_body(then_branch, &mut then_state),
                    extract_returning_body(else_branch, &mut else_state),
                ) {
                    let sel = CompiledExpr::Select(Box::new(cond), Box::new(yes), Box::new(no));
                    let lets = std::mem::take(&mut state.lets);
                    return Some(wrap_lets(lets, sel));
                }
                unroll_conditional_update(condition, then_branch, Some(else_branch), state)?;
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch: None,
                ..
            } => {
                unroll_conditional_update(condition, then_branch, None, state)?;
            },
            Stmt::Block {
                body,
                instance_scope: None,
                ..
            } => {
                let mut sub = state.fork_branch();
                if let Some(inner) = extract_returning_body(body, &mut sub) {
                    let lets = std::mem::take(&mut state.lets);
                    return Some(wrap_lets(lets, inner));
                }
                unroll_block_stmts(body, state)?;
            },
            // Any non-pure, void-return, or unsupported statement falls back to fn_eval.
            _ => return None,
        }
    }
    None
}

fn unroll_block_stmts(stmts: &[Stmt], state: &mut UnrollState) -> Option<()> {
    for stmt in stmts {
        match stmt {
            Stmt::Comment(..) | Stmt::TypeAlias { .. } => {},
            Stmt::LetDecl { name, value, .. } => {
                unroll_let_decl(name, value, state)?;
            },
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                modifiers,
                easing,
                ..
            } => {
                if !target.is_empty() || !modifiers.is_empty() || easing.is_some() {
                    return None;
                }
                unroll_assignment(property, *op, value, state)?;
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                modifiers,
                ..
            } => {
                if !modifiers.is_empty() {
                    return None;
                }
                unroll_for_loop(var, index_var.as_deref(), iterable, body, state)?;
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                unroll_conditional_update(condition, then_branch, else_branch.as_deref(), state)?;
            },
            Stmt::Block {
                body,
                instance_scope: None,
                ..
            } => {
                unroll_block_stmts(body, state)?;
            },
            _ => return None,
        }
    }
    Some(())
}

fn unroll_let_decl(name: &str, value: &Expr, state: &mut UnrollState) -> Option<()> {
    let const_val = eval_static_num(value, &state.const_nums);
    let rhs = rename_compiled_expr(compile_expr(value).ok()?, &state.env_map);
    state.push_binding(name, rhs, const_val)
}

fn unroll_assignment(
    name: &str,
    op: AssignOp,
    value: &Expr,
    state: &mut UnrollState,
) -> Option<()> {
    let rhs_const = eval_static_num(value, &state.const_nums);
    let rhs = rename_compiled_expr(compile_expr(value).ok()?, &state.env_map);
    let (combined, next_const) = match op {
        AssignOp::Set => (rhs, rhs_const),
        AssignOp::AddAssign => {
            let cur = CompiledExpr::LoadEnv(state.resolve_name(name));
            let c = state.const_nums.get(name).zip(rhs_const).map(|(a, b)| a + b);
            (CompiledExpr::Binary(Box::new(cur), BinaryOp::Add, Box::new(rhs)), c)
        },
        AssignOp::SubAssign => {
            let cur = CompiledExpr::LoadEnv(state.resolve_name(name));
            let c = state.const_nums.get(name).zip(rhs_const).map(|(a, b)| a - b);
            (CompiledExpr::Binary(Box::new(cur), BinaryOp::Sub, Box::new(rhs)), c)
        },
        AssignOp::MulAssign => {
            let cur = CompiledExpr::LoadEnv(state.resolve_name(name));
            let c = state.const_nums.get(name).zip(rhs_const).map(|(a, b)| a * b);
            (CompiledExpr::Binary(Box::new(cur), BinaryOp::Mul, Box::new(rhs)), c)
        },
    };
    state.push_binding(name, combined, next_const)
}

fn unroll_conditional_update(
    condition: &Expr,
    then_branch: &[Stmt],
    else_branch: Option<&[Stmt]>,
    state: &mut UnrollState,
) -> Option<()> {
    let cond = rename_compiled_expr(compile_expr(condition).ok()?, &state.env_map);
    let before_env = state.env_map.clone();
    let before_consts = state.const_nums.clone();

    unroll_block_stmts(then_branch, state)?;
    let then_env = state.env_map.clone();

    state.env_map = before_env.clone();
    state.const_nums = before_consts;
    if let Some(else_stmts) = else_branch {
        unroll_block_stmts(else_stmts, state)?;
    }
    let else_env = state.env_map.clone();

    // Merge updates to variables that were visible prior to the conditional.
    state.env_map = before_env.clone();
    let mut keys: Vec<&String> = before_env.keys().collect();
    keys.sort();
    for key in keys {
        let orig = &before_env[key];
        let t_name = then_env.get(key).unwrap_or(orig);
        let e_name = else_env.get(key).unwrap_or(orig);
        if t_name != orig || e_name != orig {
            let merged = CompiledExpr::Select(
                Box::new(cond.clone()),
                Box::new(CompiledExpr::LoadEnv(t_name.clone())),
                Box::new(CompiledExpr::LoadEnv(e_name.clone())),
            );
            state.push_binding(key, merged, None)?;
        }
    }
    Some(())
}

fn unroll_for_loop(
    var: &LoopPattern,
    index_var: Option<&str>,
    iterable: &Expr,
    body: &[Stmt],
    state: &mut UnrollState,
) -> Option<()> {
    let items = eval_static_iterable(iterable, &state.env_map, &state.const_nums)?;
    if items.len() > MAX_UNROLL_ITERS {
        return None;
    }

    let mut loop_names: Vec<&str> = match var {
        LoopPattern::Single(name) => vec![name.as_str()],
        LoopPattern::Tuple(names) => names.iter().map(String::as_str).collect(),
    };
    if let Some(idx_name) = index_var {
        loop_names.push(idx_name);
    }

    let saved_env: Vec<(&str, Option<String>)> =
        loop_names.iter().map(|&n| (n, state.env_map.get(n).cloned())).collect();
    let saved_consts: Vec<(&str, Option<f64>)> =
        loop_names.iter().map(|&n| (n, state.const_nums.get(n).copied())).collect();

    for (idx, item) in items.into_iter().enumerate() {
        bind_loop_pattern(var, item, state)?;
        if let Some(idx_name) = index_var {
            let idx_val = idx as f64;
            state.push_binding(
                idx_name,
                CompiledExpr::Const(Value::Num(idx_val)),
                Some(idx_val),
            )?;
        }
        unroll_block_stmts(body, state)?;

        for &(name, ref prev) in &saved_env {
            match prev {
                Some(v) => {
                    state.env_map.insert(name.to_string(), v.clone());
                },
                None => {
                    state.env_map.remove(name);
                },
            }
        }
        for &(name, prev) in &saved_consts {
            match prev {
                Some(v) => {
                    state.const_nums.insert(name.to_string(), v);
                },
                None => {
                    state.const_nums.remove(name);
                },
            }
        }
    }
    Some(())
}

fn bind_loop_pattern(var: &LoopPattern, value: Value, state: &mut UnrollState) -> Option<()> {
    match var {
        LoopPattern::Single(name) => {
            let const_val = match &value {
                Value::Num(n) => Some(*n),
                _ => None,
            };
            state.push_binding(name, CompiledExpr::Const(value), const_val)
        },
        LoopPattern::Tuple(names) => {
            let elems: Vec<Value> = match value {
                Value::List(items) => items.to_vec(),
                Value::Vec2(items) => items.into_iter().map(Value::Num).collect(),
                Value::Vec3(items) => items.into_iter().map(Value::Num).collect(),
                Value::Vec4(items) => items.into_iter().map(Value::Num).collect(),
                Value::Color(items) => items.into_iter().map(Value::Num).collect(),
                _ => return None,
            };
            if elems.len() != names.len() {
                return None;
            }
            for (name, elem) in names.iter().zip(elems) {
                let const_val = match &elem {
                    Value::Num(n) => Some(*n),
                    _ => None,
                };
                state.push_binding(name, CompiledExpr::Const(elem), const_val)?;
            }
            Some(())
        },
    }
}

fn eval_static_iterable(
    iterable: &Expr,
    env_map: &HashMap<String, String>,
    const_nums: &HashMap<String, f64>,
) -> Option<Vec<Value>> {
    match iterable {
        Expr::Call(callee, args) => {
            let name = callee.callable_name()?;
            if name == "range" && env_map.contains_key("range") {
                return None;
            }
            if !matches!(name.as_str(), "range" | "std::range") {
                return None;
            }
            eval_static_range(args, const_nums)
        },
        Expr::List(items) | Expr::Tuple(items) => {
            if items.len() > MAX_UNROLL_ITERS {
                return None;
            }
            items.iter().map(|item| eval_static_value(item, const_nums)).collect()
        },
        _ => None,
    }
}

fn eval_static_range(
    args: &[CallArgument],
    const_nums: &HashMap<String, f64>,
) -> Option<Vec<Value>> {
    let mut start: Option<f64> = None;
    let mut end: Option<f64> = None;
    let mut step: Option<f64> = None;
    let mut positional_idx = 0usize;

    for arg in args {
        let val = eval_static_num(&arg.value, const_nums)?;
        match arg.name.as_deref() {
            Some("start") => {
                if start.replace(val).is_some() {
                    return None;
                }
            },
            Some("end") => {
                if end.replace(val).is_some() {
                    return None;
                }
            },
            Some("step") => {
                if step.replace(val).is_some() {
                    return None;
                }
            },
            Some(_) => return None,
            None => {
                match positional_idx {
                    0 => {
                        if start.replace(val).is_some() {
                            return None;
                        }
                    },
                    1 => {
                        if end.replace(val).is_some() {
                            return None;
                        }
                    },
                    2 => {
                        if step.replace(val).is_some() {
                            return None;
                        }
                    },
                    _ => return None,
                }
                positional_idx += 1;
            },
        }
    }

    let start = start?;
    let end = end?;
    let step = step.unwrap_or(1.0);
    for v in [start, end, step] {
        if !v.is_finite()
            || !(-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&v)
            || v.fract() != 0.0
        {
            return None;
        }
    }
    let (start_i, end_i, step_i) = (start as i64, end as i64, step as i64);
    if step_i == 0 {
        return None;
    }
    let distance = if step_i > 0 {
        end_i - start_i
    } else {
        start_i - end_i
    };
    if distance <= 0 {
        return Some(Vec::new());
    }
    let count = 1 + (distance - 1) / step_i.abs();
    if count as usize > MAX_UNROLL_ITERS {
        return None;
    }
    Some((0..count).map(|i| Value::Num((start_i + i * step_i) as f64)).collect())
}

fn eval_static_num(expr: &Expr, const_nums: &HashMap<String, f64>) -> Option<f64> {
    match expr {
        Expr::Num(n) => Some(*n),
        Expr::Ident(name) => const_nums.get(name).copied(),
        Expr::Unary(UnaryOp::Neg, inner) => Some(-eval_static_num(inner, const_nums)?),
        Expr::Binary(l, op, r) => {
            let a = eval_static_num(l, const_nums)?;
            let b = eval_static_num(r, const_nums)?;
            match op {
                BinaryOp::Add => Some(a + b),
                BinaryOp::Sub => Some(a - b),
                BinaryOp::Mul => Some(a * b),
                BinaryOp::Div => Some(crate::timeline::utils::safe_div(a, b)),
                BinaryOp::Mod => Some(crate::timeline::utils::safe_rem(a, b)),
                _ => None,
            }
        },
        _ => None,
    }
}

fn eval_static_value(expr: &Expr, const_nums: &HashMap<String, f64>) -> Option<Value> {
    match expr {
        Expr::Bool(b) => Some(Value::Bool(*b)),
        Expr::Num(_) | Expr::Ident(_) | Expr::Unary(..) | Expr::Binary(..) => {
            eval_static_num(expr, const_nums).map(Value::Num)
        },
        Expr::Tuple(items) => {
            let vals: Vec<Value> =
                items.iter().map(|e| eval_static_value(e, const_nums)).collect::<Option<_>>()?;
            match vals.as_slice() {
                [Value::Num(a), Value::Num(b)] => Some(Value::Vec2([*a, *b])),
                [Value::Num(a), Value::Num(b), Value::Num(c)] => Some(Value::Vec3([*a, *b, *c])),
                [Value::Num(a), Value::Num(b), Value::Num(c), Value::Num(d)] => {
                    Some(Value::Vec4([*a, *b, *c, *d]))
                },
                _ => Some(Value::List(Arc::from(vals))),
            }
        },
        Expr::List(items) => {
            let vals: Vec<Value> =
                items.iter().map(|e| eval_static_value(e, const_nums)).collect::<Option<_>>()?;
            Some(Value::List(Arc::from(vals)))
        },
        _ => None,
    }
}

fn rename_compiled_expr(expr: CompiledExpr, env_map: &HashMap<String, String>) -> CompiledExpr {
    if env_map.is_empty() {
        return expr;
    }
    match expr {
        CompiledExpr::LoadEnv(name) => {
            if let Some(mapped) = env_map.get(&name) {
                return CompiledExpr::LoadEnv(mapped.clone());
            }
            if let Some((head, tail)) = name.split_once('.')
                && let Some(mapped) = env_map.get(head)
            {
                return CompiledExpr::LoadEnv(format!("{mapped}.{tail}"));
            }
            CompiledExpr::LoadEnv(name)
        },
        CompiledExpr::Field(base, field) => {
            CompiledExpr::Field(Box::new(rename_compiled_expr(*base, env_map)), field)
        },
        CompiledExpr::Index(container, index) => CompiledExpr::Index(
            Box::new(rename_compiled_expr(*container, env_map)),
            Box::new(rename_compiled_expr(*index, env_map)),
        ),
        CompiledExpr::MakeVec(items) => CompiledExpr::MakeVec(
            items.into_iter().map(|e| rename_compiled_expr(e, env_map)).collect(),
        ),
        CompiledExpr::MakeList(items) => CompiledExpr::MakeList(
            items.into_iter().map(|e| rename_compiled_expr(e, env_map)).collect(),
        ),
        CompiledExpr::Unary(op, inner) => {
            CompiledExpr::Unary(op, Box::new(rename_compiled_expr(*inner, env_map)))
        },
        CompiledExpr::Binary(l, op, r) => CompiledExpr::Binary(
            Box::new(rename_compiled_expr(*l, env_map)),
            op,
            Box::new(rename_compiled_expr(*r, env_map)),
        ),
        CompiledExpr::Select(c, y, n) => CompiledExpr::Select(
            Box::new(rename_compiled_expr(*c, env_map)),
            Box::new(rename_compiled_expr(*y, env_map)),
            Box::new(rename_compiled_expr(*n, env_map)),
        ),
        CompiledExpr::CallBuiltin(builtin, args) => CompiledExpr::CallBuiltin(
            builtin,
            args.into_iter().map(|e| rename_compiled_expr(e, env_map)).collect(),
        ),
        CompiledExpr::CallNamed(name, args) => CompiledExpr::CallNamed(
            name,
            args.into_iter().map(|(k, v)| (k, rename_compiled_expr(v, env_map))).collect(),
        ),
        CompiledExpr::CallMember(recv, method, args) => CompiledExpr::CallMember(
            Box::new(rename_compiled_expr(*recv, env_map)),
            method,
            args.into_iter().map(|(k, v)| (k, rename_compiled_expr(v, env_map))).collect(),
        ),
        CompiledExpr::CallValue(callee, args) => CompiledExpr::CallValue(
            Box::new(rename_compiled_expr(*callee, env_map)),
            args.into_iter().map(|(k, v)| (k, rename_compiled_expr(v, env_map))).collect(),
        ),
        CompiledExpr::Closure(params, body) => {
            let mut inner_map = env_map.clone();
            for p in &params {
                inner_map.remove(p);
            }
            CompiledExpr::Closure(params, Box::new(rename_compiled_expr(*body, &inner_map)))
        },
        CompiledExpr::LetChain(bindings, tail) => {
            let mut inner_map = env_map.clone();
            let mut renamed_bindings = Vec::with_capacity(bindings.len());
            for (bname, rhs) in bindings {
                let renamed_rhs = rename_compiled_expr(rhs, &inner_map);
                inner_map.remove(&bname);
                renamed_bindings.push((bname, renamed_rhs));
            }
            let renamed_tail = rename_compiled_expr(*tail, &inner_map);
            CompiledExpr::LetChain(renamed_bindings, Box::new(renamed_tail))
        },
        CompiledExpr::Construct(ty, fields) => CompiledExpr::Construct(
            ty,
            fields.into_iter().map(|(k, v)| (k, rename_compiled_expr(v, env_map))).collect(),
        ),
        other => other,
    }
}

fn wrap_lets(lets: Vec<(String, CompiledExpr)>, tail: CompiledExpr) -> CompiledExpr {
    if lets.is_empty() {
        tail
    } else {
        CompiledExpr::LetChain(lets, Box::new(tail))
    }
}
