//! `CompileContext` construction and user-function signature bridging for `evolve` lowering.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::ast::{Expr, Stmt, TypeAnnotation};
use crate::timeline::Timeline;
use crate::timeline::compiler::{CompileContext, HirConst, HirTy, UserFnDef};
use crate::timeline::env::{Environment, Value};

use super::StateSlotMeta;
use super::preprocess::{collect_expr_idents, collect_stmt_idents};
use crate::timeline::evolve::series::{BakedSeries, BakedTrackState};

pub(super) fn build_compile_context<'a>(
    stmts: &[Stmt],
    states: &[StateSlotMeta],
    state_index: &HashMap<String, usize>,
    prev_refs: &BTreeSet<String>,
    initial_env: &Environment,
    timeline: &Timeline,
    transient_series: &HashMap<String, BakedSeries>,
) -> CompileContext<'a> {
    let mut ctx = CompileContext::default();

    for &builtin_name in animatix_core::builtins::EVOLVE_STEP_PARAMS {
        if !state_index.contains_key(builtin_name) {
            ctx = ctx.with_param(builtin_name, HirTy::Scalar);
        }
    }
    for state_name in prev_refs {
        if let Some(&idx) = state_index.get(state_name) {
            ctx = ctx.with_param(format!("__prev${state_name}"), states[idx].kind.hir_ty());
        }
    }

    let mut worklist: Vec<String> = {
        let mut refs = BTreeSet::new();
        for s in stmts {
            collect_stmt_idents(s, &mut refs);
        }
        refs.into_iter().collect()
    };
    let mut visited: HashSet<String> = HashSet::new();

    while let Some(name) = worklist.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        if state_index.contains_key(&name)
            || animatix_core::builtins::EVOLVE_STEP_PARAMS.contains(&name.as_str())
            || name.starts_with("__prev$")
        {
            continue;
        }

        if let Some(series) = transient_series.get(&name).or_else(|| {
            timeline.variable_tracks.get(&name).and_then(|t| match &t.baked {
                Some(BakedTrackState::Baked(s)) => Some(s),
                _ => None,
            })
        }) {
            ctx.series.insert(name, Arc::new(series.clone()));
            continue;
        }

        let Some(val) = initial_env.get_path(&name) else {
            continue;
        };

        if let Some(hir_const) = value_to_hir_const(&val) {
            ctx.consts.insert(name, hir_const);
        } else if let Value::UserFn {
            name: fn_name,
            params,
            return_type,
            body,
            component_scope: None,
            ..
        } = val
            && let Some(def) = user_fn_to_def(&fn_name, &params, return_type.as_ref(), &body)
        {
            let mut fn_refs = BTreeSet::new();
            for s in &def.body {
                collect_stmt_idents(s, &mut fn_refs);
            }
            if let Some(tail) = &def.tail {
                collect_expr_idents(tail, &mut fn_refs);
            }
            for param_name in def.params.iter().map(|(p, _)| p) {
                fn_refs.remove(param_name);
            }
            for dep in fn_refs {
                if !visited.contains(&dep) {
                    worklist.push(dep);
                }
            }
            ctx.functions.insert(name, def);
        }
    }

    ctx
}

#[inline]
fn value_to_hir_const(val: &Value) -> Option<HirConst> {
    crate::timeline::compiler::bridge::value_to_hir_const_with_options(val, true, true)
}

#[inline]
fn type_annotation_to_hir_ty(ann: &TypeAnnotation) -> Option<HirTy> {
    crate::timeline::compiler::bridge::type_annotation_to_hir_ty(ann, true)
}

fn user_fn_to_def(
    name: &str,
    params: &[crate::ast::ParamDef],
    return_type: Option<&TypeAnnotation>,
    body: &[Stmt],
) -> Option<UserFnDef> {
    let mut hir_params = Vec::with_capacity(params.len());
    for p in params {
        let ty = match &p.param_type {
            Some(ann) => type_annotation_to_hir_ty(ann)?,
            None => HirTy::Scalar,
        };
        hir_params.push((p.name.clone(), ty));
    }

    let ret_ty = match return_type {
        Some(ann) => type_annotation_to_hir_ty(ann)?,
        None => infer_fn_return_ty(body),
    };

    let (fn_body, tail) = match body.last() {
        Some(Stmt::Expr { expr, .. }) => (body[..body.len() - 1].to_vec(), Some(expr.clone())),
        _ => (body.to_vec(), None),
    };

    Some(UserFnDef {
        name: name.to_string(),
        params: hir_params,
        ret_ty,
        body: fn_body,
        tail,
    })
}

fn infer_fn_return_ty(body: &[Stmt]) -> HirTy {
    for stmt in body.iter().rev() {
        match stmt {
            Stmt::Return {
                value: Some(expr), ..
            }
            | Stmt::Expr { expr, .. } => {
                if let Expr::Tuple(elems) = expr
                    && let Some(vty) = HirTy::vec_of_len(elems.len())
                {
                    return vty;
                }
                if matches!(expr, Expr::Bool(_)) {
                    return HirTy::Bool;
                }
                break;
            },
            _ => {},
        }
    }
    HirTy::Scalar
}
