//! Hardened AST fallback statement executor for `evolve` blocks when dynamic list/host
//! expressions prevent static VM compilation.
//!
//! Shares pattern matching and loop-variable binding helpers with `modifiers::fallback`,
//! scopes block-local `let` declarations lexically so inner blocks never clobber outer
//! bindings, supports `for`, `match`, `return`, and expression statements, and rejects
//! unsupported statements explicitly rather than silently dropping them.

use crate::ast::{AssignOp, Stmt, TargetSegment};
use crate::timeline::env::{Environment, LoopScope, Value};
use crate::timeline::evolve::lower::StateSlotMeta;
use crate::timeline::modifiers::fallback::{bind_loop_var, match_pattern};
use crate::timeline::utils;

use super::ResolvedDep;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StmtFlow {
    Continue,
    Return,
}

/// Restores block-local `let` bindings on scope exit so inner blocks do not
/// leak or overwrite outer variables while assignments to outer `state`s persist.
#[derive(Default)]
struct BlockLocalGuard {
    saved: Vec<(String, Option<Value>)>,
}

impl BlockLocalGuard {
    fn record_let(&mut self, env: &Environment, name: &str) {
        if !self.saved.iter().any(|(existing, _)| existing == name) {
            self.saved.push((name.to_string(), env.overrides.get(name).cloned()));
        }
    }

    fn restore(self, env: &mut Environment) {
        for (name, prev) in self.saved.into_iter().rev() {
            match prev {
                Some(val) => env.set(&name, val),
                None => {
                    env.overrides.remove(&name);
                    env.mark_mutated();
                },
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn exec_fallback_step(
    stmts: &[Stmt],
    states: &[StateSlotMeta],
    deps: &[ResolvedDep<'_>],
    t_prev: f64,
    elapsed_prev: f64,
    dt: f64,
    step_idx: f64,
    slots: &mut [f64],
    env: &mut Environment,
) -> Result<(), String> {
    env.set("t", Value::Num(t_prev));
    env.set("elapsed", Value::Num(elapsed_prev));
    env.set("dt", Value::Num(dt));
    env.set("step", Value::Num(step_idx));

    for st in states {
        env.set(&st.name, st.kind.read_value(slots, st.slot_start));
        if let Some(prev_start) = st.prev_slot_start {
            env.set(&format!("__prev${}", st.name), st.kind.read_value(slots, prev_start));
        }
    }
    for dep in deps {
        dep.series.evaluate_into_slots(t_prev, slots, dep.slot_start);
        env.set(&dep.name, dep.kind.read_value(slots, dep.slot_start));
    }

    let step_res = eval_scoped_block(stmts, env);

    for st in states {
        if let Some(val) = env.get_path(&st.name) {
            st.kind.write_value(slots, st.slot_start, &val);
        }
    }

    step_res.map(|_| ())
}

fn eval_scoped_block(stmts: &[Stmt], env: &mut Environment) -> Result<StmtFlow, String> {
    let mut guard = BlockLocalGuard::default();
    let mut flow = StmtFlow::Continue;
    let mut err: Option<String> = None;

    for stmt in stmts {
        match eval_fallback_stmt(stmt, env, &mut guard) {
            Ok(StmtFlow::Continue) => {},
            Ok(StmtFlow::Return) => {
                flow = StmtFlow::Return;
                break;
            },
            Err(e) => {
                err = Some(e);
                break;
            },
        }
    }

    guard.restore(env);
    match err {
        Some(e) => Err(e),
        None => Ok(flow),
    }
}

fn eval_fallback_stmt(
    stmt: &Stmt,
    env: &mut Environment,
    guard: &mut BlockLocalGuard,
) -> Result<StmtFlow, String> {
    match stmt {
        Stmt::Comment(..) => Ok(StmtFlow::Continue),
        Stmt::LetDecl { name, value, .. } => {
            let val = utils::evaluate_expr(value, env).map_err(|e| e.to_string())?;
            guard.record_let(env, name);
            env.set(name, val);
            Ok(StmtFlow::Continue)
        },
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            ..
        } => {
            let rhs = utils::evaluate_expr(value, env).map_err(|e| e.to_string())?;
            if target.is_empty() {
                let next = if *op == AssignOp::Set {
                    Some(rhs)
                } else {
                    env.get_path(property).and_then(|lhs| apply_compound_value(&lhs, *op, &rhs))
                };
                let Some(v) = next else {
                    return Err(format!(
                        "incompatible compound assignment `{op:?}` on `{property}`"
                    ));
                };
                env.set(property, v);
            } else if target.len() == 1
                && let TargetSegment::Static(var_name) = &target[0]
            {
                let (Some(cur), Value::Num(rhs_num)) = (env.get_path(var_name), rhs) else {
                    return Err(format!(
                        "vector component assignment `{var_name}.{property}` expects a vector variable and numeric value"
                    ));
                };
                let Some(v) = update_vec_component(cur, property, *op, rhs_num) else {
                    return Err(format!("invalid vector component `{var_name}.{property}`"));
                };
                env.set(var_name, v);
            } else {
                return Err(format!(
                    "unsupported target path assignment on `{property}` inside `evolve`"
                ));
            }
            Ok(StmtFlow::Continue)
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            let truthy =
                utils::evaluate_expr(condition, env).map_err(|e| e.to_string())?.is_truthy();
            let branch = if truthy {
                Some(then_branch.as_slice())
            } else {
                else_branch.as_deref()
            };
            match branch {
                Some(stmts) => eval_scoped_block(stmts, env),
                None => Ok(StmtFlow::Continue),
            }
        },
        Stmt::Block { body, .. } => eval_scoped_block(body, env),
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            ..
        } => {
            let iter_val = utils::evaluate_expr(iterable, env).map_err(|e| e.to_string())?;
            let items: Vec<Value> = match iter_val {
                Value::List(list) => list.iter().cloned().collect(),
                Value::Vec2(v) => v.into_iter().map(Value::Num).collect(),
                Value::Vec3(v) => v.into_iter().map(Value::Num).collect(),
                Value::Vec4(v) => v.into_iter().map(Value::Num).collect(),
                other => vec![other],
            };
            if items.len() > 100_000 {
                return Err("for-loop exceeded 100,000 iterations".to_string());
            }
            let loop_scope = LoopScope::capture(env, var, index_var.as_deref());
            let mut flow = StmtFlow::Continue;
            let mut loop_err: Option<String> = None;

            for (index, item) in items.into_iter().enumerate() {
                bind_loop_var(env, var, item);
                if let Some(idx_name) = index_var.as_deref() {
                    env.set(idx_name, Value::Num(index as f64));
                }
                match eval_scoped_block(body, env) {
                    Ok(StmtFlow::Continue) => {},
                    Ok(StmtFlow::Return) => {
                        flow = StmtFlow::Return;
                        break;
                    },
                    Err(e) => {
                        loop_err = Some(e);
                        break;
                    },
                }
            }

            loop_scope.restore(env);
            match loop_err {
                Some(e) => Err(e),
                None => Ok(flow),
            }
        },
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            let val = utils::evaluate_expr(scrutinee, env).map_err(|e| e.to_string())?;
            for (pat, arm_body) in arms {
                if match_pattern(&val, pat) {
                    return eval_scoped_block(arm_body, env);
                }
            }
            Ok(StmtFlow::Continue)
        },
        Stmt::Return { value, .. } => {
            if let Some(expr) = value {
                let _ = utils::evaluate_expr(expr, env).map_err(|e| e.to_string())?;
            }
            Ok(StmtFlow::Return)
        },
        Stmt::Expr { expr, .. } => {
            let _ = utils::evaluate_expr(expr, env).map_err(|e| e.to_string())?;
            Ok(StmtFlow::Continue)
        },
        other => Err(format!(
            "unsupported statement `{}` in `evolve` step body",
            stmt_kind_name(other)
        )),
    }
}

fn stmt_kind_name(stmt: &Stmt) -> &'static str {
    match stmt {
        Stmt::StateDecl { .. } => "state declaration",
        Stmt::ActorDecl { .. } => "actor declaration",
        Stmt::Keyframe { .. } | Stmt::RelativeKeyframe { .. } => "keyframe cue",
        Stmt::Always { .. } => "always modifier",
        Stmt::Evolve { .. } => "nested evolve",
        Stmt::ComponentDef { .. } => "component definition",
        Stmt::Import { .. } => "import",
        Stmt::Config { .. } => "config",
        Stmt::Scene { .. } => "scene",
        _ => "timeline statement",
    }
}

fn apply_compound_value(lhs: &Value, op: AssignOp, rhs: &Value) -> Option<Value> {
    match (lhs, op, rhs) {
        (Value::Num(a), AssignOp::AddAssign, Value::Num(b)) => Some(Value::Num(a + b)),
        (Value::Num(a), AssignOp::SubAssign, Value::Num(b)) => Some(Value::Num(a - b)),
        (Value::Num(a), AssignOp::MulAssign, Value::Num(b)) => Some(Value::Num(a * b)),
        (Value::Vec2(a), AssignOp::AddAssign, Value::Vec2(b)) => {
            Some(Value::Vec2([a[0] + b[0], a[1] + b[1]]))
        },
        (Value::Vec2(a), AssignOp::SubAssign, Value::Vec2(b)) => {
            Some(Value::Vec2([a[0] - b[0], a[1] - b[1]]))
        },
        (Value::Vec2(a), AssignOp::MulAssign, Value::Num(s)) => {
            Some(Value::Vec2([a[0] * s, a[1] * s]))
        },
        (Value::Vec3(a), AssignOp::AddAssign, Value::Vec3(b)) => {
            Some(Value::Vec3([a[0] + b[0], a[1] + b[1], a[2] + b[2]]))
        },
        (Value::Vec3(a), AssignOp::SubAssign, Value::Vec3(b)) => {
            Some(Value::Vec3([a[0] - b[0], a[1] - b[1], a[2] - b[2]]))
        },
        (Value::Vec3(a), AssignOp::MulAssign, Value::Num(s)) => {
            Some(Value::Vec3([a[0] * s, a[1] * s, a[2] * s]))
        },
        _ => None,
    }
}

fn update_vec_component(val: Value, field: &str, op: AssignOp, rhs: f64) -> Option<Value> {
    let apply = |cur: f64| match op {
        AssignOp::Set => rhs,
        AssignOp::AddAssign => cur + rhs,
        AssignOp::SubAssign => cur - rhs,
        AssignOp::MulAssign => cur * rhs,
    };
    match (val, field) {
        (Value::Vec2([x, y]), "x") => Some(Value::Vec2([apply(x), y])),
        (Value::Vec2([x, y]), "y") => Some(Value::Vec2([x, apply(y)])),
        (Value::Vec3([x, y, z]), "x") => Some(Value::Vec3([apply(x), y, z])),
        (Value::Vec3([x, y, z]), "y") => Some(Value::Vec3([x, apply(y), z])),
        (Value::Vec3([x, y, z]), "z") => Some(Value::Vec3([x, y, apply(z)])),
        _ => None,
    }
}
