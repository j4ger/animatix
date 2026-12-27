//! Static AST desugaring of scoped `rk4 { ... }` and `verlet (q: v, ...) { ... }`
//! integrator blocks inside `evolve` into flat, lexical-block statements that
//! compile directly into the existing zero-allocation `CompiledProgram` VM.

use std::collections::{HashMap, HashSet};

use crate::ast::{AssignOp, BinaryOp, Expr, IntegrateStmt, IntegratorKind, Span, Stmt, VerletPair};

use super::{StateKind, StateSlotMeta};

/// Expand any [`Stmt::Integrate`] statements in `stmts` into flat `Stmt::LetDecl`,
/// `Stmt::Block`, `Stmt::Conditional`, and `Stmt::Assignment` statements.
pub(super) fn desugar_integrate_blocks(
    stmts: &[Stmt],
    states: &[StateSlotMeta],
    state_index: &HashMap<String, usize>,
) -> Vec<Stmt> {
    let mut out = Vec::with_capacity(stmts.len());
    let mut block_id = 0usize;
    for stmt in stmts {
        match stmt {
            Stmt::Integrate {
                kind,
                pairs,
                body,
                span,
            } => {
                match kind {
                    IntegratorKind::Rk4 => {
                        desugar_rk4(block_id, body, *span, states, state_index, &mut out);
                    },
                    IntegratorKind::Verlet => {
                        desugar_verlet(block_id, pairs, body, *span, states, state_index, &mut out);
                    },
                }
                block_id += 1;
            },
            other => out.push(other.clone()),
        }
    }
    out
}

fn desugar_rk4(
    id: usize,
    body: &[IntegrateStmt],
    span: Option<Span>,
    states: &[StateSlotMeta],
    state_index: &HashMap<String, usize>,
    out: &mut Vec<Stmt>,
) {
    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    collect_deriv_targets(body, &mut targets, &mut seen);
    targets.retain(|name| state_index.contains_key(name));
    if targets.is_empty() {
        return;
    }

    let t0 = format!("__int{id}_t0");
    let e0 = format!("__int{id}_e0");
    out.push(let_stmt(t0.clone(), ident("t"), span));
    out.push(let_stmt(e0.clone(), ident("elapsed"), span));
    for x in &targets {
        out.push(let_stmt(format!("__int{id}_s0_{x}"), ident(x), span));
    }

    let stage_weights = [(1usize, 0.0_f64), (2, 0.5), (3, 0.5), (4, 1.0)];
    for (stage, c) in stage_weights {
        // Declare outer derivative accumulators for this stage.
        for x in &targets {
            let kind = states[state_index[x]].kind;
            out.push(let_stmt(format!("__int{id}_k{stage}_{x}"), zero_expr(kind), span));
        }

        let mut stage_body = Vec::new();
        if stage > 1 {
            let dt_scaled = scale_dt(c);
            stage_body.push(let_stmt(
                "t".to_string(),
                bin(ident(&t0), BinaryOp::Add, dt_scaled.clone()),
                span,
            ));
            stage_body.push(let_stmt(
                "elapsed".to_string(),
                bin(ident(&e0), BinaryOp::Add, dt_scaled.clone()),
                span,
            ));
            let prev_stage = stage - 1;
            for x in &targets {
                let s0 = ident(&format!("__int{id}_s0_{x}"));
                let k_prev = ident(&format!("__int{id}_k{prev_stage}_{x}"));
                let shifted = bin(s0, BinaryOp::Add, bin(k_prev, BinaryOp::Mul, dt_scaled.clone()));
                stage_body.push(let_stmt(x.clone(), shifted, span));
            }
        }

        let prefix = format!("__int{id}_k{stage}_");
        lower_integrate_body(body, &prefix, &mut stage_body);
        out.push(Stmt::Block {
            body: stage_body,
            instance_scope: None,
            span,
        });
    }

    // Commit final RK4 weighted combination to the real outer state slots.
    let dt_sixth = bin(ident("dt"), BinaryOp::Div, Expr::Num(6.0));
    for x in &targets {
        let s0 = ident(&format!("__int{id}_s0_{x}"));
        let k1 = ident(&format!("__int{id}_k1_{x}"));
        let k2 = bin(ident(&format!("__int{id}_k2_{x}")), BinaryOp::Mul, Expr::Num(2.0));
        let k3 = bin(ident(&format!("__int{id}_k3_{x}")), BinaryOp::Mul, Expr::Num(2.0));
        let k4 = ident(&format!("__int{id}_k4_{x}"));
        let sum = bin(bin(bin(k1, BinaryOp::Add, k2), BinaryOp::Add, k3), BinaryOp::Add, k4);
        let next = bin(s0, BinaryOp::Add, bin(sum, BinaryOp::Mul, dt_sixth.clone()));
        out.push(assign_stmt(x.clone(), next, span));
    }
}

fn desugar_verlet(
    id: usize,
    pairs: &[VerletPair],
    body: &[IntegrateStmt],
    span: Option<Span>,
    states: &[StateSlotMeta],
    state_index: &HashMap<String, usize>,
    out: &mut Vec<Stmt>,
) {
    let valid_pairs: Vec<(&str, &str)> = pairs
        .iter()
        .filter(|p| state_index.contains_key(&p.position) && state_index.contains_key(&p.velocity))
        .map(|p| (p.position.as_str(), p.velocity.as_str()))
        .collect();
    if valid_pairs.is_empty() {
        return;
    }

    let t0 = format!("__int{id}_t0");
    let e0 = format!("__int{id}_e0");
    out.push(let_stmt(t0.clone(), ident("t"), span));
    out.push(let_stmt(e0.clone(), ident("elapsed"), span));
    for (q, _) in &valid_pairs {
        out.push(let_stmt(format!("__int{id}_q0_{q}"), ident(q), span));
    }

    // Stage 1: acceleration a(q_n, t_n)
    for (_, v) in &valid_pairs {
        let kind = states[state_index[*v]].kind;
        out.push(let_stmt(format!("__int{id}_a0_{v}"), zero_expr(kind), span));
    }
    let mut stage1_body = Vec::new();
    lower_integrate_body(body, &format!("__int{id}_a0_"), &mut stage1_body);
    out.push(Stmt::Block {
        body: stage1_body,
        instance_scope: None,
        span,
    });

    // Synchronous half-kick + full-drift across all pairs.
    let half_dt = bin(ident("dt"), BinaryOp::Mul, Expr::Num(0.5));
    for (q, v) in &valid_pairs {
        let a0 = ident(&format!("__int{id}_a0_{v}"));
        let v_half = bin(ident(v), BinaryOp::Add, bin(a0, BinaryOp::Mul, half_dt.clone()));
        let v_half_name = format!("__int{id}_vhalf_{v}");
        out.push(let_stmt(v_half_name.clone(), v_half, span));

        let q0 = ident(&format!("__int{id}_q0_{q}"));
        let q1 = bin(q0, BinaryOp::Add, bin(ident(&v_half_name), BinaryOp::Mul, ident("dt")));
        out.push(let_stmt(format!("__int{id}_q1_{q}"), q1, span));
    }

    // Stage 2: acceleration a(q_{n+1}, t_{n+1})
    for (_, v) in &valid_pairs {
        let kind = states[state_index[*v]].kind;
        out.push(let_stmt(format!("__int{id}_a1_{v}"), zero_expr(kind), span));
    }
    let mut stage2_body = Vec::new();
    stage2_body.push(let_stmt("t".to_string(), bin(ident(&t0), BinaryOp::Add, ident("dt")), span));
    stage2_body.push(let_stmt(
        "elapsed".to_string(),
        bin(ident(&e0), BinaryOp::Add, ident("dt")),
        span,
    ));
    for (q, v) in &valid_pairs {
        stage2_body.push(let_stmt((*q).to_string(), ident(&format!("__int{id}_q1_{q}")), span));
        stage2_body.push(let_stmt((*v).to_string(), ident(&format!("__int{id}_vhalf_{v}")), span));
    }
    lower_integrate_body(body, &format!("__int{id}_a1_"), &mut stage2_body);
    out.push(Stmt::Block {
        body: stage2_body,
        instance_scope: None,
        span,
    });

    // Synchronous commit: q_{n+1} and second half-kick v_{n+1}.
    for (q, v) in &valid_pairs {
        out.push(assign_stmt((*q).to_string(), ident(&format!("__int{id}_q1_{q}")), span));
        let v_half = ident(&format!("__int{id}_vhalf_{v}"));
        let a1 = ident(&format!("__int{id}_a1_{v}"));
        let v_next = bin(v_half, BinaryOp::Add, bin(a1, BinaryOp::Mul, half_dt.clone()));
        out.push(assign_stmt((*v).to_string(), v_next, span));
    }
}

fn collect_deriv_targets(
    stmts: &[IntegrateStmt],
    out: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    for stmt in stmts {
        match stmt {
            IntegrateStmt::DerivAssign { target, .. } => {
                if seen.insert(target.clone()) {
                    out.push(target.clone());
                }
            },
            IntegrateStmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                collect_deriv_targets(then_branch, out, seen);
                if let Some(eb) = else_branch {
                    collect_deriv_targets(eb, out, seen);
                }
            },
            IntegrateStmt::LetDecl { .. } => {},
        }
    }
}

fn lower_integrate_body(stmts: &[IntegrateStmt], deriv_prefix: &str, out: &mut Vec<Stmt>) {
    for stmt in stmts {
        match stmt {
            IntegrateStmt::LetDecl { name, value, span } => {
                out.push(let_stmt(name.clone(), value.clone(), *span));
            },
            IntegrateStmt::DerivAssign {
                target,
                value,
                span,
            } => {
                out.push(assign_stmt(format!("{deriv_prefix}{target}"), value.clone(), *span));
            },
            IntegrateStmt::Conditional {
                condition,
                then_branch,
                else_branch,
                span,
            } => {
                let mut then_out = Vec::new();
                lower_integrate_body(then_branch, deriv_prefix, &mut then_out);
                let else_out = else_branch.as_ref().map(|eb| {
                    let mut buf = Vec::new();
                    lower_integrate_body(eb, deriv_prefix, &mut buf);
                    buf
                });
                out.push(Stmt::Conditional {
                    condition: condition.clone(),
                    then_branch: then_out,
                    else_branch: else_out,
                    span: *span,
                });
            },
        }
    }
}

fn zero_expr(kind: StateKind) -> Expr {
    match kind {
        StateKind::Number => Expr::Num(0.0),
        StateKind::Vec2 => Expr::Tuple(vec![Expr::Num(0.0), Expr::Num(0.0)]),
        StateKind::Vec3 => Expr::Tuple(vec![Expr::Num(0.0), Expr::Num(0.0), Expr::Num(0.0)]),
        StateKind::Bool => Expr::Bool(false),
    }
}

fn scale_dt(c: f64) -> Expr {
    if (c - 1.0).abs() < f64::EPSILON {
        ident("dt")
    } else {
        bin(ident("dt"), BinaryOp::Mul, Expr::Num(c))
    }
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn bin(lhs: Expr, op: BinaryOp, rhs: Expr) -> Expr {
    Expr::Binary(Box::new(lhs), op, Box::new(rhs))
}

fn let_stmt(name: String, value: Expr, span: Option<Span>) -> Stmt {
    Stmt::LetDecl {
        is_pub: false,
        name,
        value,
        span,
    }
}

fn assign_stmt(property: String, value: Expr, span: Option<Span>) -> Stmt {
    Stmt::Assignment {
        target: Vec::new(),
        property,
        op: AssignOp::Set,
        value,
        modifiers: Vec::new(),
        easing: None,
        value_span: None,
        span,
    }
}
