//! Dependency-wave partitioning and transitive `pub state` coupling analysis for `evolve` blocks.

use std::collections::HashSet;

use crate::ast::{Expr, Stmt, TargetSegment};
use crate::timeline::env::Value;
use crate::timeline::evolve::PendingEvolveBlock;

/// Partition `blocks` into consecutive dependency waves where blocks inside a
/// wave do not depend on any `pub state` produced by an earlier block in the
/// same wave.
pub(super) fn partition_dependency_waves(blocks: &[PendingEvolveBlock]) -> Vec<Vec<usize>> {
    let mut waves: Vec<Vec<usize>> = Vec::new();
    let mut current_wave: Vec<usize> = Vec::new();
    let mut wave_produced: HashSet<String> = HashSet::new();

    for (idx, block) in blocks.iter().enumerate() {
        let mut depends_on_wave = false;
        if !wave_produced.is_empty() {
            let refs = collect_block_transitive_idents(block);
            if refs.iter().any(|name| wave_produced.contains(name)) {
                depends_on_wave = true;
            }
        }

        if depends_on_wave && !current_wave.is_empty() {
            waves.push(std::mem::take(&mut current_wave));
            wave_produced.clear();
        }

        current_wave.push(idx);
        for stmt in &block.body {
            if let Stmt::StateDecl {
                is_pub: true, name, ..
            } = stmt
            {
                wave_produced.insert(name.clone());
            }
        }
        for name in &block.pub_state_names {
            wave_produced.insert(name.clone());
        }
    }

    if !current_wave.is_empty() {
        waves.push(current_wave);
    }
    waves
}

/// Identify `pub state` names produced by an earlier `evolve` block that are
/// referenced by a subsequent `evolve` block, so we keep transient step-rate
/// series for exact substep coupling.
pub(super) fn collect_coupled_pub_states(blocks: &[PendingEvolveBlock]) -> HashSet<String> {
    let mut produced = HashSet::new();
    let mut coupled = HashSet::new();
    for block in blocks {
        if !produced.is_empty() {
            let refs = collect_block_transitive_idents(block);
            for name in refs {
                if produced.contains(&name) {
                    coupled.insert(name);
                }
            }
        }
        for stmt in &block.body {
            if let Stmt::StateDecl {
                is_pub: true, name, ..
            } = stmt
            {
                produced.insert(name.clone());
            }
        }
        for name in &block.pub_state_names {
            produced.insert(name.clone());
        }
    }
    coupled
}

fn collect_block_transitive_idents(block: &PendingEvolveBlock) -> HashSet<String> {
    let mut refs = HashSet::new();
    for m in &block.modifiers {
        collect_idents_in_expr(&m.value, &mut refs);
    }
    for stmt in &block.body {
        collect_idents_in_stmt(stmt, &mut refs);
    }
    let mut worklist: Vec<String> = refs.iter().cloned().collect();
    let mut visited_fns = HashSet::new();
    while let Some(name) = worklist.pop() {
        let Some(Value::UserFn {
            name: fn_name,
            params,
            body,
            component_scope: None,
            ..
        }) = block.initial_env.get_path(&name)
        else {
            continue;
        };
        if !visited_fns.insert(fn_name) {
            continue;
        }
        let mut fn_refs = HashSet::new();
        for p in params.iter() {
            if let Some(default_expr) = &p.default {
                collect_idents_in_expr(default_expr, &mut fn_refs);
            }
        }
        for s in body.iter() {
            collect_idents_in_stmt(s, &mut fn_refs);
        }
        for p in params.iter() {
            fn_refs.remove(&p.name);
        }
        for dep in fn_refs {
            if refs.insert(dep.clone()) {
                worklist.push(dep);
            }
        }
    }
    refs
}

fn collect_idents_in_expr(expr: &Expr, out: &mut HashSet<String>) {
    animatix_syntax::walk::walk_expr(expr, &mut |e| match e {
        Expr::Ident(n) => {
            out.insert(n.clone());
        },
        Expr::Path(p) if !p.is_empty() => {
            out.insert(p[0].clone());
        },
        _ => {},
    });
}

fn collect_idents_in_stmt(stmt: &Stmt, out: &mut HashSet<String>) {
    match stmt {
        Stmt::StateDecl { value, .. } | Stmt::LetDecl { value, .. } => {
            collect_idents_in_expr(value, out);
        },
        Stmt::Assignment { target, value, .. } => {
            for seg in target {
                if let TargetSegment::Indexed { index, .. } = seg {
                    collect_idents_in_expr(index, out);
                }
            }
            collect_idents_in_expr(value, out);
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            collect_idents_in_expr(condition, out);
            for s in then_branch {
                collect_idents_in_stmt(s, out);
            }
            if let Some(eb) = else_branch {
                for s in eb {
                    collect_idents_in_stmt(s, out);
                }
            }
        },
        Stmt::Block { body, .. } => {
            for s in body {
                collect_idents_in_stmt(s, out);
            }
        },
        Stmt::ForLoop { iterable, body, .. } => {
            collect_idents_in_expr(iterable, out);
            for s in body {
                collect_idents_in_stmt(s, out);
            }
        },
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            collect_idents_in_expr(scrutinee, out);
            for (_, arm_body) in arms {
                for s in arm_body {
                    collect_idents_in_stmt(s, out);
                }
            }
        },
        Stmt::Return { value: Some(v), .. } | Stmt::Expr { expr: v, .. } => {
            collect_idents_in_expr(v, out);
        },
        Stmt::Integrate { pairs, body, .. } => {
            for p in pairs {
                out.insert(p.position.clone());
                out.insert(p.velocity.clone());
            }
            collect_idents_in_integrate_stmts(body, out);
        },
        _ => {},
    }
}

fn collect_idents_in_integrate_stmts(
    stmts: &[crate::ast::IntegrateStmt],
    out: &mut HashSet<String>,
) {
    for stmt in stmts {
        match stmt {
            crate::ast::IntegrateStmt::LetDecl { value, .. } => {
                collect_idents_in_expr(value, out);
            },
            crate::ast::IntegrateStmt::DerivAssign { target, value, .. } => {
                out.insert(target.clone());
                collect_idents_in_expr(value, out);
            },
            crate::ast::IntegrateStmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                collect_idents_in_expr(condition, out);
                collect_idents_in_integrate_stmts(then_branch, out);
                if let Some(eb) = else_branch {
                    collect_idents_in_integrate_stmts(eb, out);
                }
            },
        }
    }
}
