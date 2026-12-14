use crate::ast::Stmt;
use crate::timeline::build::pattern_matches;
use crate::timeline::env::{Environment, Value};
use crate::timeline::lookup::for_iter_values;
use crate::timeline::{EvalError, utils};

/// Control flow signal produced by a statement block.
pub(super) enum Flow {
    /// The block finished without a `return`.
    Continue,
    /// A `return` unwound with a value.
    Return(Value),
}

/// Execute a statement block, propagating `return` unwinds.
pub(super) fn exec_block(
    stmts: &[Stmt],
    env: &mut Environment,
    points: Option<crate::timeline::modifier_runtime::ir::GeometryLookup<'_>>,
) -> Result<Flow, EvalError> {
    exec_block_scoped(stmts, env, points)
}

fn exec_block_scoped(
    stmts: &[Stmt],
    env: &mut Environment,
    points: Option<crate::timeline::modifier_runtime::ir::GeometryLookup<'_>>,
) -> Result<Flow, EvalError> {
    for stmt in stmts {
        match stmt {
            Stmt::LetDecl { name, value, .. } => {
                let value = utils::evaluate_expr_with_points(value, env, points)?;
                if name == "t" {
                    env.set_authored_t_binding(true);
                }
                env.set_function_local_binding(name, value);
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                let truthy = utils::evaluate_expr_with_points(condition, env, points)?.is_truthy();
                let flow = if truthy {
                    exec_block(then_branch, env, points)?
                } else if let Some(else_branch) = else_branch {
                    exec_block(else_branch, env, points)?
                } else {
                    Flow::Continue
                };
                if let Flow::Return(value) = flow {
                    return Ok(Flow::Return(value));
                }
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                let value = utils::evaluate_expr_with_points(scrutinee, env, points)?;
                for (pat, arm_body) in arms {
                    if pattern_matches(pat, &value) {
                        if let Flow::Return(value) = exec_block(arm_body, env, points)? {
                            return Ok(Flow::Return(value));
                        }
                        break;
                    }
                }
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                ..
            } => {
                for (idx, value) in for_iter_values(iterable, env).into_iter().enumerate() {
                    let authored_t = env.has_authored_t_binding();
                    let mut bindings = function_loop_bindings(var, value)?;
                    if let Some(index_var) = index_var {
                        bindings.push((index_var.clone(), Value::Num(idx as f64)));
                    }
                    env.push_let_scope(bindings);
                    if var_mentions_t(var) || index_var.as_ref().is_some_and(|name| name == "t") {
                        env.set_authored_t_binding(true);
                    }
                    let result = exec_block(body, env, points);
                    env.pop_let_scope();
                    env.set_authored_t_binding(authored_t);
                    if let Flow::Return(value) = result? {
                        return Ok(Flow::Return(value));
                    }
                }
            },
            Stmt::Return { value, .. } => {
                let value = match value {
                    Some(expr) => utils::evaluate_expr_with_points(expr, env, points)?,
                    None => Value::Unit,
                };
                return Ok(Flow::Return(value));
            },
            Stmt::Expr {
                expr, modifiers, ..
            } => {
                let merged = animatix_syntax::call_modifiers::merge_call_modifiers_best_effort(
                    expr, modifiers,
                );
                let value = utils::evaluate_expr_with_points(&merged, env, points)?;
                if !matches!(value, Value::Unit) {
                    return Err(EvalError::UnsupportedConstruct(format!(
                        "function expression statements must return Unit; bind or return {value:?}"
                    )));
                }
            },
            Stmt::Block {
                body,
                instance_scope: None,
                ..
            } => {
                let mut nested = env.clone();
                if let Flow::Return(value) = exec_block(body, &mut nested, points)? {
                    return Ok(Flow::Return(value));
                }
            },
            Stmt::Comment(..) | Stmt::TypeAlias { .. } => {},
            Stmt::ActorDecl { .. }
            | Stmt::Assignment { .. }
            | Stmt::ReactiveBinding { .. }
            | Stmt::PublicProp { .. }
            | Stmt::Always { .. }
            | Stmt::Keyframe { .. }
            | Stmt::RelativeKeyframe { .. }
            | Stmt::RelativeEndKeyframe { .. }
            | Stmt::Sequence { .. }
            | Stmt::Stagger { .. }
            | Stmt::Step { .. }
            | Stmt::Play { .. }
            | Stmt::Scene { .. }
            | Stmt::Config { .. }
            | Stmt::Import { .. }
            | Stmt::ComponentDef(..)
            | Stmt::FnDecl { .. }
            | Stmt::Block {
                instance_scope: Some(_),
                ..
            } => {
                return Err(EvalError::UnsupportedConstruct(
                    "timeline declarations and statements must be inside a timeline expression"
                        .into(),
                ));
            },
        }
    }
    Ok(Flow::Continue)
}

fn function_loop_bindings(
    pattern: &animatix_syntax::ast::LoopPattern,
    value: Value,
) -> Result<Vec<(String, Value)>, EvalError> {
    use animatix_syntax::ast::LoopPattern;
    match pattern {
        LoopPattern::Single(name) => Ok(vec![(name.clone(), value)]),
        LoopPattern::Tuple(names) => {
            let values = match value {
                Value::List(items) => items.to_vec(),
                Value::Vec2(items) => items.into_iter().map(Value::Num).collect(),
                Value::Vec3(items) => items.into_iter().map(Value::Num).collect(),
                Value::Vec4(items) => items.into_iter().map(Value::Num).collect(),
                Value::Color(items) => items.into_iter().map(Value::Num).collect(),
                other => {
                    return Err(EvalError::TypeMismatch(format!(
                        "tuple loop pattern needs a list or vector, got {other:?}"
                    )));
                },
            };
            if values.len() != names.len() {
                return Err(EvalError::TypeMismatch(format!(
                    "tuple loop pattern expects {} values, got {}",
                    names.len(),
                    values.len()
                )));
            }
            Ok(names.iter().cloned().zip(values).collect())
        },
    }
}

fn var_mentions_t(pattern: &animatix_syntax::ast::LoopPattern) -> bool {
    match pattern {
        animatix_syntax::ast::LoopPattern::Single(name) => name == "t",
        animatix_syntax::ast::LoopPattern::Tuple(names) => names.iter().any(|name| name == "t"),
    }
}
