use crate::ast::{LoopPattern, Span, Stmt};
use crate::typing::{self, Type as TypedType};

/// Infer a normal function result from return statements.
/// The parser rewrites a final bare expression to `Return`; an unhandled path is `Unit`.
pub(in crate::typecheck) fn infer_function_result(
    body: &[Stmt],
    env: &typing::TypeEnv,
) -> (TypedType, Option<Span>) {
    let flow = infer_body(body, &mut env.clone());
    let mut results = flow.returns;
    if results.is_empty() {
        return (TypedType::Unit, flow.last_span);
    }
    if flow.falls_through {
        results.push(TypedType::Unit);
    }
    results.sort_by_key(|ty| format!("{ty:?}"));
    results.dedup();
    let result = match results.as_slice() {
        [only] => only.clone(),
        many => TypedType::Union(many.to_vec()),
    };
    (result, flow.last_span)
}

pub(super) fn requires_explicit_return_union(result: &TypedType) -> bool {
    let TypedType::Union(members) = result else {
        return false;
    };

    !members
        .iter()
        .any(|candidate| members.iter().all(|member| typing::is_subtype(member, candidate)))
}

#[derive(Default)]
struct FunctionFlow {
    returns: Vec<TypedType>,
    falls_through: bool,
    last_span: Option<Span>,
}

fn infer_body(body: &[Stmt], env: &mut typing::TypeEnv) -> FunctionFlow {
    let mut flow = FunctionFlow {
        falls_through: true,
        ..Default::default()
    };
    for stmt in body {
        if !flow.falls_through {
            break;
        }
        match stmt {
            Stmt::LetDecl { name, value, .. } => {
                let ty = typing::infer_expr_type(value, env);
                env.bind(name, ty);
            },
            Stmt::Return { value, span } => {
                flow.returns.push(
                    value
                        .as_ref()
                        .map_or(TypedType::Unit, |expr| typing::infer_expr_type(expr, env)),
                );
                flow.last_span = *span;
                flow.falls_through = false;
            },
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                let then_flow = infer_scoped_body(then_branch, env);
                let else_flow = else_branch
                    .as_ref()
                    .map(|body| infer_scoped_body(body, env))
                    .unwrap_or_else(|| FunctionFlow {
                        falls_through: true,
                        ..Default::default()
                    });
                flow.returns.extend(then_flow.returns);
                flow.returns.extend(else_flow.returns);
                flow.falls_through = then_flow.falls_through || else_flow.falls_through;
                flow.last_span = then_flow.last_span.or(else_flow.last_span);
            },
            Stmt::Match { arms, .. } => {
                let mut branch_falls = false;
                for (_, body) in arms {
                    let branch = infer_scoped_body(body, env);
                    flow.returns.extend(branch.returns);
                    branch_falls |= branch.falls_through;
                    flow.last_span = branch.last_span.or(flow.last_span);
                }
                flow.falls_through = branch_falls;
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                ..
            } => {
                let element = match typing::infer_expr_type(iterable, env) {
                    TypedType::List(inner) => *inner,
                    _ => TypedType::Any,
                };
                env.push_scope();
                match var {
                    LoopPattern::Single(name) => env.bind(name, element),
                    LoopPattern::Tuple(names) => {
                        for name in names {
                            env.bind(name, TypedType::Any);
                        }
                    },
                }
                if let Some(name) = index_var {
                    env.bind(name, TypedType::Num);
                }
                let inner = infer_body(body, env);
                env.pop_scope();
                flow.returns.extend(inner.returns);
                flow.falls_through = true;
            },
            Stmt::Block { body, .. } => {
                let inner = infer_scoped_body(body, env);
                flow.returns.extend(inner.returns);
                flow.falls_through = inner.falls_through;
                flow.last_span = inner.last_span;
            },
            Stmt::Expr { span, .. } => {
                flow.last_span = *span;
            },
            _ => {},
        }
    }
    flow
}

/// Infer a branch body without copying the whole type environment: bindings
/// introduced by the branch live in a pushed scope that is discarded after it.
fn infer_scoped_body(body: &[Stmt], env: &mut typing::TypeEnv) -> FunctionFlow {
    env.push_scope();
    let flow = infer_body(body, env);
    env.pop_scope();
    flow
}

pub(super) fn ordinary_fn_statement_violation(
    stmt: &Stmt,
) -> Option<(&'static str, Option<crate::ast::Span>)> {
    match stmt {
        Stmt::ActorDecl { span, .. } => Some(("Actor declaration", *span)),
        Stmt::Keyframe { span, .. } => Some(("Keyframe", *span)),
        Stmt::RelativeKeyframe { span, .. } => Some(("Relative keyframe", *span)),
        Stmt::RelativeEndKeyframe { span, .. } => Some(("Relative-end keyframe", *span)),
        Stmt::Assignment { span, .. } => Some(("Property assignment", *span)),
        Stmt::ReactiveBinding { span, .. } => Some(("Reactive binding", *span)),
        Stmt::PublicProp { span, .. } => Some(("Public property export", *span)),
        Stmt::Sequence { span, .. } => Some(("Sequence block", *span)),
        Stmt::Stagger { span, .. } => Some(("Stagger block", *span)),
        Stmt::Always { span, .. } => Some(("Always block", *span)),
        Stmt::Evolve { span, .. } => Some(("Evolve block", *span)),
        Stmt::Integrate { span, .. } => Some(("Integrator block", *span)),
        Stmt::StateDecl { span, .. } => Some(("State declaration", *span)),
        Stmt::ForLoop {
            modifiers, span, ..
        } if modifiers.iter().any(|modifier| modifier.name.as_deref() == Some("step")) => {
            Some(("Timed for loop", *span))
        },
        Stmt::Scene { span, .. } => Some(("Scene declaration", *span)),
        Stmt::Config { span, .. } => Some(("Config block", *span)),
        Stmt::Step { span, .. } => Some(("Step marker", *span)),
        _ => None,
    }
}
