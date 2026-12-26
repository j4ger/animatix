//! Outer-variable mutation validation, `prev()` rewriting, and vector-component
//! assignment desugaring for `evolve` step statements.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ast::{AssignOp, BinaryOp, CallArgument, Expr, LoopPattern, Stmt, TargetSegment};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};

use super::{StateKind, StateSlotMeta};

pub(super) fn check_outer_var_mutations(
    stmts: &[Stmt],
    state_index: &HashMap<String, usize>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut scopes: Vec<HashSet<String>> = vec![HashSet::new()];
    check_outer_var_mutations_inner(stmts, state_index, &mut scopes, diagnostics);
}

fn check_outer_var_mutations_inner(
    stmts: &[Stmt],
    state_index: &HashMap<String, usize>,
    scopes: &mut Vec<HashSet<String>>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for stmt in stmts {
        match stmt {
            Stmt::LetDecl { name, .. } => {
                if let Some(scope) = scopes.last_mut() {
                    scope.insert(name.clone());
                }
            },
            Stmt::Assignment {
                target,
                property,
                span,
                ..
            } if target.is_empty() => {
                let is_local_or_state = state_index.contains_key(property)
                    || scopes.iter().rev().any(|s| s.contains(property));
                if !is_local_or_state {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::EvolveCannotMutateOuterVar,
                            DiagnosticPhase::Build,
                            format!("Cannot mutate outer variable `{property}` inside `evolve`."),
                        )
                        .with_subject(property)
                        .with_ast_span(*span),
                    );
                }
            },
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                scopes.push(HashSet::new());
                check_outer_var_mutations_inner(then_branch, state_index, scopes, diagnostics);
                scopes.pop();
                if let Some(eb) = else_branch {
                    scopes.push(HashSet::new());
                    check_outer_var_mutations_inner(eb, state_index, scopes, diagnostics);
                    scopes.pop();
                }
            },
            Stmt::Block { body, .. } => {
                scopes.push(HashSet::new());
                check_outer_var_mutations_inner(body, state_index, scopes, diagnostics);
                scopes.pop();
            },
            Stmt::Match { arms, .. } => {
                for (_, arm_body) in arms {
                    scopes.push(HashSet::new());
                    check_outer_var_mutations_inner(arm_body, state_index, scopes, diagnostics);
                    scopes.pop();
                }
            },
            Stmt::ForLoop {
                var,
                index_var,
                body,
                ..
            } => {
                let mut loop_scope = HashSet::new();
                match var {
                    LoopPattern::Single(n) => {
                        loop_scope.insert(n.clone());
                    },
                    LoopPattern::Tuple(names) => {
                        for n in names {
                            loop_scope.insert(n.clone());
                        }
                    },
                }
                if let Some(idx) = index_var {
                    loop_scope.insert(idx.clone());
                }
                scopes.push(loop_scope);
                check_outer_var_mutations_inner(body, state_index, scopes, diagnostics);
                scopes.pop();
            },
            _ => {},
        }
    }
}

pub(super) fn preprocess_stmt(
    stmt: &Stmt,
    states: &[StateSlotMeta],
    state_index: &HashMap<String, usize>,
    prev_refs: &mut BTreeSet<String>,
) -> Stmt {
    match stmt {
        Stmt::LetDecl {
            is_pub,
            name,
            value,
            span,
        } => Stmt::LetDecl {
            is_pub: *is_pub,
            name: name.clone(),
            value: rewrite_prev_in_expr(value, state_index, prev_refs),
            span: *span,
        },
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            modifiers,
            easing,
            span,
            value_span,
        } => {
            let rewritten_val = rewrite_prev_in_expr(value, state_index, prev_refs);
            if let Some((var_name, tuple_expr)) = desugar_vec_component_assign(
                target,
                property,
                *op,
                &rewritten_val,
                states,
                state_index,
            ) {
                return Stmt::Assignment {
                    target: Vec::new(),
                    property: var_name,
                    op: AssignOp::Set,
                    value: tuple_expr,
                    modifiers: modifiers.clone(),
                    easing: *easing,
                    span: *span,
                    value_span: *value_span,
                };
            }
            Stmt::Assignment {
                target: target.clone(),
                property: property.clone(),
                op: *op,
                value: rewritten_val,
                modifiers: modifiers.clone(),
                easing: *easing,
                span: *span,
                value_span: *value_span,
            }
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            span,
        } => Stmt::Conditional {
            condition: rewrite_prev_in_expr(condition, state_index, prev_refs),
            then_branch: then_branch
                .iter()
                .map(|s| preprocess_stmt(s, states, state_index, prev_refs))
                .collect(),
            else_branch: else_branch.as_ref().map(|b| {
                b.iter().map(|s| preprocess_stmt(s, states, state_index, prev_refs)).collect()
            }),
            span: *span,
        },
        Stmt::Block {
            body,
            span,
            instance_scope,
        } => Stmt::Block {
            body: body
                .iter()
                .map(|s| preprocess_stmt(s, states, state_index, prev_refs))
                .collect(),
            span: *span,
            instance_scope: instance_scope.clone(),
        },
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            modifiers,
            span,
        } => Stmt::ForLoop {
            var: var.clone(),
            index_var: index_var.clone(),
            iterable: rewrite_prev_in_expr(iterable, state_index, prev_refs),
            body: body
                .iter()
                .map(|s| preprocess_stmt(s, states, state_index, prev_refs))
                .collect(),
            modifiers: modifiers.clone(),
            span: *span,
        },
        Stmt::Match {
            scrutinee,
            arms,
            span,
        } => Stmt::Match {
            scrutinee: rewrite_prev_in_expr(scrutinee, state_index, prev_refs),
            arms: arms
                .iter()
                .map(|(pat, arm_body)| {
                    (
                        pat.clone(),
                        arm_body
                            .iter()
                            .map(|s| preprocess_stmt(s, states, state_index, prev_refs))
                            .collect(),
                    )
                })
                .collect(),
            span: *span,
        },
        Stmt::Return { value, span } => Stmt::Return {
            value: value.as_ref().map(|v| rewrite_prev_in_expr(v, state_index, prev_refs)),
            span: *span,
        },
        Stmt::Expr {
            expr,
            modifiers,
            span,
        } => Stmt::Expr {
            expr: rewrite_prev_in_expr(expr, state_index, prev_refs),
            modifiers: modifiers.clone(),
            span: *span,
        },
        _ => stmt.clone(),
    }
}

fn desugar_vec_component_assign(
    target: &[TargetSegment],
    property: &str,
    op: AssignOp,
    rhs: &Expr,
    states: &[StateSlotMeta],
    state_index: &HashMap<String, usize>,
) -> Option<(String, Expr)> {
    if target.len() != 1 {
        return None;
    }
    let TargetSegment::Static(var_name) = &target[0] else {
        return None;
    };
    let &idx = state_index.get(var_name)?;
    let kind = states[idx].kind;
    let comp_offset = match (kind, property) {
        (StateKind::Vec2 | StateKind::Vec3, "x") => 0,
        (StateKind::Vec2 | StateKind::Vec3, "y") => 1,
        (StateKind::Vec3, "z") => 2,
        _ => return None,
    };

    let field_expr =
        |field: &str| Expr::Field(Box::new(Expr::Ident(var_name.clone())), field.to_string());
    let updated_comp = match op {
        AssignOp::Set => rhs.clone(),
        AssignOp::AddAssign => {
            Expr::Binary(Box::new(field_expr(property)), BinaryOp::Add, Box::new(rhs.clone()))
        },
        AssignOp::SubAssign => {
            Expr::Binary(Box::new(field_expr(property)), BinaryOp::Sub, Box::new(rhs.clone()))
        },
        AssignOp::MulAssign => {
            Expr::Binary(Box::new(field_expr(property)), BinaryOp::Mul, Box::new(rhs.clone()))
        },
    };

    let tuple_elems = match (kind, comp_offset) {
        (StateKind::Vec2, 0) => vec![updated_comp, field_expr("y")],
        (StateKind::Vec2, 1) => vec![field_expr("x"), updated_comp],
        (StateKind::Vec3, 0) => vec![updated_comp, field_expr("y"), field_expr("z")],
        (StateKind::Vec3, 1) => vec![field_expr("x"), updated_comp, field_expr("z")],
        (StateKind::Vec3, 2) => vec![field_expr("x"), field_expr("y"), updated_comp],
        _ => return None,
    };

    Some((var_name.clone(), Expr::Tuple(tuple_elems)))
}

fn rewrite_prev_in_expr(
    expr: &Expr,
    state_index: &HashMap<String, usize>,
    prev_refs: &mut BTreeSet<String>,
) -> Expr {
    match expr {
        Expr::Call(callee, args)
            if callee.callable_name().as_deref() == Some("prev")
                && args.len() == 1
                && (args[0].name.is_none() || args[0].name.as_deref() == Some("state")) =>
        {
            if let Expr::Ident(state_name) = &args[0].value
                && state_index.contains_key(state_name)
            {
                prev_refs.insert(state_name.clone());
                return Expr::Ident(format!("__prev${state_name}"));
            }
            expr.clone()
        },
        Expr::Call(callee, args) => Expr::Call(
            Box::new(rewrite_prev_in_expr(callee, state_index, prev_refs)),
            args.iter()
                .map(|a| CallArgument {
                    name: a.name.clone(),
                    value: rewrite_prev_in_expr(&a.value, state_index, prev_refs),
                    byte_span: a.byte_span,
                })
                .collect(),
        ),
        Expr::Binary(l, op, r) => Expr::Binary(
            Box::new(rewrite_prev_in_expr(l, state_index, prev_refs)),
            op.clone(),
            Box::new(rewrite_prev_in_expr(r, state_index, prev_refs)),
        ),
        Expr::Unary(op, e) => {
            Expr::Unary(op.clone(), Box::new(rewrite_prev_in_expr(e, state_index, prev_refs)))
        },
        Expr::Field(e, f) => {
            Expr::Field(Box::new(rewrite_prev_in_expr(e, state_index, prev_refs)), f.clone())
        },
        Expr::Index(e, i) => Expr::Index(
            Box::new(rewrite_prev_in_expr(e, state_index, prev_refs)),
            Box::new(rewrite_prev_in_expr(i, state_index, prev_refs)),
        ),
        Expr::Tuple(items) => Expr::Tuple(
            items.iter().map(|i| rewrite_prev_in_expr(i, state_index, prev_refs)).collect(),
        ),
        Expr::List(items) => Expr::List(
            items.iter().map(|i| rewrite_prev_in_expr(i, state_index, prev_refs)).collect(),
        ),
        Expr::Conditional(c, t, e) => Expr::Conditional(
            Box::new(rewrite_prev_in_expr(c, state_index, prev_refs)),
            Box::new(rewrite_prev_in_expr(t, state_index, prev_refs)),
            Box::new(rewrite_prev_in_expr(e, state_index, prev_refs)),
        ),
        Expr::LetChain(bindings, tail) => Expr::LetChain(
            bindings
                .iter()
                .map(|(n, e)| (n.clone(), rewrite_prev_in_expr(e, state_index, prev_refs)))
                .collect(),
            Box::new(rewrite_prev_in_expr(tail, state_index, prev_refs)),
        ),
        _ => expr.clone(),
    }
}

pub(super) fn collect_expr_idents(expr: &Expr, out: &mut BTreeSet<String>) {
    animatix_syntax::walk::walk_expr(expr, &mut |e| match e {
        Expr::Ident(name) => {
            out.insert(name.clone());
        },
        Expr::Path(parts) if !parts.is_empty() => {
            out.insert(parts[0].clone());
        },
        _ => {},
    });
}

pub(super) fn collect_stmt_idents(stmt: &Stmt, out: &mut BTreeSet<String>) {
    match stmt {
        Stmt::LetDecl { value, .. } | Stmt::StateDecl { value, .. } => {
            collect_expr_idents(value, out);
        },
        Stmt::Assignment { value, .. } => collect_expr_idents(value, out),
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            collect_expr_idents(condition, out);
            for s in then_branch {
                collect_stmt_idents(s, out);
            }
            if let Some(eb) = else_branch {
                for s in eb {
                    collect_stmt_idents(s, out);
                }
            }
        },
        Stmt::Block { body, .. } => {
            for s in body {
                collect_stmt_idents(s, out);
            }
        },
        Stmt::ForLoop { iterable, body, .. } => {
            collect_expr_idents(iterable, out);
            for s in body {
                collect_stmt_idents(s, out);
            }
        },
        Stmt::Return {
            value: Some(expr), ..
        }
        | Stmt::Expr { expr, .. } => collect_expr_idents(expr, out),
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            collect_expr_idents(scrutinee, out);
            for (_, arm_body) in arms {
                for s in arm_body {
                    collect_stmt_idents(s, out);
                }
            }
        },
        _ => {},
    }
}
