//! Pure-state typechecking for `evolve` simulation blocks and `state` declarations.

use std::collections::HashSet;

use crate::ast::{AssignOp, ByteSpan, Expr, LoopPattern, Modifier, Span, Stmt, TargetSegment};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::typing::{self, Type as TypedType};

use super::super::TypeEnv;
use super::super::assignment::compound_assignment_problem;

const EVOLVE_MODIFIER_KEYS: &[&str] = &["dt", "from", "to", "duration", "sample_rate"];

impl<'a> TypeEnv<'a> {
    /// Reject a `state` or `pub state` declaration encountered outside an `evolve` block.
    pub(super) fn check_state_decl_outside_evolve(
        &mut self,
        name: &str,
        value: &Expr,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        self.check_spanned_expr(value, span, None, diagnostics);
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::EvolveStateDeclOutsideEvolve,
                DiagnosticPhase::Build,
                format!("`state {name}` can only be declared at the top of an `evolve` block"),
            )
            .with_ast_span(span)
            .with_subject(name),
        );
    }

    /// Typecheck an `evolve [...] { ... }` block, enforcing pure-state rules and
    /// exporting any `pub state` bindings into the enclosing scope as read-only.
    pub(super) fn check_evolve_stmt(
        &mut self,
        modifiers: &[Modifier],
        body: &[Stmt],
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if self.in_evolve {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolveNestedNotAllowed,
                    DiagnosticPhase::Build,
                    "Nested `evolve` blocks are not allowed",
                )
                .with_ast_span(span),
            );
            return;
        }

        self.check_evolve_modifiers(modifiers, span, diagnostics);

        // Save enclosing state so private `state`, local `let`, `dt`, and `t`
        // do not leak out of the `evolve` block.
        let saved_typed = self.typed.clone();
        let saved_in_evolve = self.in_evolve;
        let saved_evolve_states = std::mem::take(&mut self.evolve_states);
        self.begin_scope();

        // Built-in simulation step inputs available inside `evolve`.
        self.typed.bind("dt", TypedType::Num);
        self.typed.bind("t", TypedType::Num);
        self.typed.bind("elapsed", TypedType::Num);
        self.typed.bind("step", TypedType::Num);

        let mut declared_states: HashSet<String> = HashSet::new();
        let mut exported_states: Vec<(String, TypedType)> = Vec::new();
        let mut body_start = 0usize;

        // Phase 1: leading `state` / `pub state` declarations at the top of `evolve`.
        for (idx, stmt) in body.iter().enumerate() {
            match stmt {
                Stmt::Comment(..) => {
                    body_start = idx + 1;
                },
                Stmt::StateDecl {
                    is_pub,
                    name,
                    value,
                    span: decl_span,
                } => {
                    body_start = idx + 1;
                    self.check_evolve_state_decl(
                        *is_pub,
                        name,
                        value,
                        *decl_span,
                        &mut declared_states,
                        &mut exported_states,
                        diagnostics,
                    );
                },
                _ => break,
            }
        }

        // Phase 2: step body with `in_evolve = true` and `evolve_states` populated.
        self.in_evolve = true;
        self.evolve_states = declared_states;
        let mut local_lets: HashSet<String> = HashSet::new();
        self.check_evolve_body(&body[body_start..], &mut local_lets, diagnostics);

        // Restore enclosing scope and export `pub state` bindings as read-only.
        self.end_scope();
        self.typed = saved_typed;
        self.in_evolve = saved_in_evolve;
        self.evolve_states = saved_evolve_states;

        for (name, ty) in exported_states {
            self.typed.bind(&name, ty.clone());
            self.typed.declare_state_signal(&name, ty);
            self.mark_local(name.clone());
            self.mark_readonly(name);
        }
    }

    fn check_evolve_modifiers(
        &mut self,
        modifiers: &[Modifier],
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut seen: HashSet<&str> = HashSet::new();
        for modifier in modifiers {
            self.check_expr_calls(&modifier.value, diagnostics);
            let Some(key) = modifier.name.as_deref() else {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::EvolveInvalidModifier,
                        DiagnosticPhase::Build,
                        "Positional modifiers are not supported on `evolve`; use named keys (`dt`, `from`, `to`, `duration`, `sample_rate`)",
                    )
                    .with_ast_span(span),
                );
                continue;
            };
            if !EVOLVE_MODIFIER_KEYS.contains(&key) {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::EvolveInvalidModifier,
                        DiagnosticPhase::Build,
                        format!(
                            "Unknown `evolve` modifier `{key}`; expected one of `dt`, `from`, `to`, `duration`, `sample_rate`"
                        ),
                    )
                    .with_ast_span(span)
                    .with_subject(key),
                );
                continue;
            }
            if !seen.insert(key) {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::EvolveInvalidModifier,
                        DiagnosticPhase::Build,
                        format!("Duplicate `evolve` modifier `{key}`"),
                    )
                    .with_ast_span(span)
                    .with_subject(key),
                );
                continue;
            }
            let val_ty = typing::infer_expr_type(&modifier.value, &self.typed);
            let valid_ty = match key {
                "dt" | "from" | "to" | "duration" => {
                    matches!(
                        val_ty,
                        TypedType::Any | TypedType::Error | TypedType::Num | TypedType::Duration
                    )
                },
                "sample_rate" => {
                    matches!(val_ty, TypedType::Any | TypedType::Error | TypedType::Num)
                },
                _ => true,
            };
            if !valid_ty {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::EvolveInvalidModifier,
                        DiagnosticPhase::Build,
                        format!(
                            "`evolve` modifier `{key}` expects a numeric or duration value, found `{val_ty}`"
                        ),
                    )
                    .with_ast_span(span)
                    .with_subject(key),
                );
            }
        }
        if seen.contains("to") && seen.contains("duration") {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolveInvalidModifier,
                    DiagnosticPhase::Build,
                    "`evolve` cannot specify both `to` and `duration` modifiers",
                )
                .with_ast_span(span),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_evolve_state_decl(
        &mut self,
        is_pub: bool,
        name: &str,
        value: &Expr,
        span: Option<Span>,
        declared_states: &mut HashSet<String>,
        exported_states: &mut Vec<(String, TypedType)>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        // Initializers run before stepping; `prev(...)` is not allowed here.
        self.check_spanned_expr(value, span, None, diagnostics);

        let is_duplicate_local = !declared_states.insert(name.to_string());
        let collides_outer = is_pub
            && (self.local_vars.contains(name)
                || self.readonly_vars.contains(name)
                || self.labels.contains_key(name));
        if is_duplicate_local || collides_outer {
            let msg = if is_duplicate_local {
                format!("Duplicate `state` variable `{name}` in the same `evolve` block")
            } else {
                format!(
                    "`pub state {name}` collides with an existing binding in the enclosing scope"
                )
            };
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolveDuplicateState,
                    DiagnosticPhase::Build,
                    msg,
                )
                .with_ast_span(span)
                .with_subject(name),
            );
        }

        let inferred = typing::infer_expr_type(value, &self.typed);
        if !is_supported_state_type(&inferred) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolveUnsupportedStateType,
                    DiagnosticPhase::Build,
                    format!(
                        "`state {name}` has unsupported type `{inferred}`; `evolve` state variables must be `Num`, `Vec2`, `Vec3`, or `Bool`"
                    ),
                )
                .with_ast_span(span)
                .with_subject(name),
            );
        }

        self.typed.bind(name, inferred.clone());
        if is_pub && !is_duplicate_local && !collides_outer {
            exported_states.push((name.to_string(), inferred));
        }
    }

    fn check_evolve_body(
        &mut self,
        stmts: &[Stmt],
        local_lets: &mut HashSet<String>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for stmt in stmts {
            self.check_evolve_body_stmt(stmt, local_lets, diagnostics);
        }
    }

    fn check_evolve_body_stmt(
        &mut self,
        stmt: &Stmt,
        local_lets: &mut HashSet<String>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        match stmt {
            Stmt::Comment(..) => {},
            Stmt::StateDecl {
                name, value, span, ..
            } => {
                self.check_spanned_expr(value, *span, None, diagnostics);
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::EvolveStateDeclNotAtTop,
                        DiagnosticPhase::Build,
                        format!(
                            "`state {name}` must be declared at the top of the `evolve` block before any other statements"
                        ),
                    )
                    .with_ast_span(*span)
                    .with_subject(name),
                );
            },
            Stmt::Evolve { span, .. } => {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::EvolveNestedNotAllowed,
                        DiagnosticPhase::Build,
                        "Nested `evolve` blocks are not allowed",
                    )
                    .with_ast_span(*span),
                );
            },
            Stmt::Integrate {
                kind,
                pairs,
                body,
                span,
            } => {
                self.check_evolve_integrate(*kind, pairs, body, *span, diagnostics);
            },
            Stmt::LetDecl {
                name, value, span, ..
            } => {
                self.check_spanned_expr(value, *span, None, diagnostics);
                let ty = typing::infer_expr_type(value, &self.typed);
                self.typed.bind(name, ty);
                local_lets.insert(name.clone());
            },
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                value_span,
                span,
                ..
            } => {
                self.check_evolve_assignment(
                    target,
                    property,
                    *op,
                    value,
                    *value_span,
                    *span,
                    local_lets,
                    diagnostics,
                );
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.check_expr_calls(condition, diagnostics);
                self.check_evolve_nested_block(then_branch, local_lets, diagnostics);
                if let Some(else_stmts) = else_branch {
                    self.check_evolve_nested_block(else_stmts, local_lets, diagnostics);
                }
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                self.check_expr_calls(scrutinee, diagnostics);
                for (_, arm_body) in arms {
                    self.check_evolve_nested_block(arm_body, local_lets, diagnostics);
                }
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                modifiers,
                span,
                ..
            } => {
                if modifiers.iter().any(|m| m.name.as_deref() == Some("step")) {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::EvolveCannotWriteActorProperty,
                            DiagnosticPhase::Build,
                            "Timed `for [step: ...]` loops are not allowed inside `evolve`",
                        )
                        .with_ast_span(*span),
                    );
                    return;
                }
                self.check_expr_calls(iterable, diagnostics);
                let saved_typed = self.typed.clone();
                let mut inner_lets = local_lets.clone();
                match var {
                    LoopPattern::Single(name) => {
                        self.typed.bind(name, TypedType::Any);
                        inner_lets.insert(name.clone());
                    },
                    LoopPattern::Tuple(names) => {
                        for name in names {
                            self.typed.bind(name, TypedType::Any);
                            inner_lets.insert(name.clone());
                        }
                    },
                }
                if let Some(idx) = index_var {
                    self.typed.bind(idx, TypedType::Num);
                    inner_lets.insert(idx.clone());
                }
                self.check_evolve_body(body, &mut inner_lets, diagnostics);
                self.typed = saved_typed;
            },
            Stmt::Block { body, .. } => {
                self.check_evolve_nested_block(body, local_lets, diagnostics);
            },
            Stmt::Expr { expr, span, .. } => {
                self.check_expr_calls(expr, diagnostics);
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::EvolveCannotWriteActorProperty,
                        DiagnosticPhase::Build,
                        "Expression/action statements are not allowed inside pure-state `evolve` blocks",
                    )
                    .with_ast_span(*span),
                );
            },
            other => {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::EvolveCannotWriteActorProperty,
                        DiagnosticPhase::Build,
                        "Scene actors, timelines, and property bindings are not allowed inside pure-state `evolve` blocks",
                    )
                    .with_ast_span(stmt_span(other)),
                );
            },
        }
    }

    fn check_evolve_nested_block(
        &mut self,
        stmts: &[Stmt],
        outer_lets: &HashSet<String>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let saved_typed = self.typed.clone();
        let mut inner_lets = outer_lets.clone();
        self.check_evolve_body(stmts, &mut inner_lets, diagnostics);
        self.typed = saved_typed;
    }

    #[allow(clippy::too_many_arguments)]
    fn check_evolve_assignment(
        &mut self,
        target: &[TargetSegment],
        property: &str,
        op: AssignOp,
        value: &Expr,
        value_span: Option<ByteSpan>,
        span: Option<Span>,
        local_lets: &HashSet<String>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        self.check_spanned_expr(value, span, value_span, diagnostics);

        if !target.is_empty() {
            let is_valid_vec_state_component = match target {
                [TargetSegment::Static(var_name)] if self.evolve_states.contains(var_name) => {
                    matches!(
                        (self.typed.lookup_ident(var_name), property),
                        (Some(TypedType::Vec2), "x" | "y")
                            | (Some(TypedType::Vec3), "x" | "y" | "z")
                            | (Some(TypedType::Any | TypedType::Error), "x" | "y" | "z")
                    )
                },
                _ => false,
            };
            if is_valid_vec_state_component {
                if op.is_compound() {
                    let rhs_ty = typing::infer_expr_type(value, &self.typed);
                    if let Some(message) =
                        compound_assignment_problem(op, Some(&TypedType::Num), &rhs_ty)
                    {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::EvolveUnsupportedCompoundOp,
                                DiagnosticPhase::Build,
                                message,
                            )
                            .with_ast_span(span)
                            .with_byte_span(value_span)
                            .with_subject(property),
                        );
                    }
                }
                return;
            }
            let path = target.iter().map(TargetSegment::label_str).collect::<Vec<_>>().join(".");
            let full = if property.is_empty() {
                path
            } else {
                format!("{path}.{property}")
            };
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolveCannotWriteActorProperty,
                    DiagnosticPhase::Build,
                    format!(
                        "Cannot write actor or property path `{full}` inside an `evolve` block; export a `pub state` and bind it in `always` or `:=`"
                    ),
                )
                .with_ast_span(span)
                .with_byte_span(value_span)
                .with_subject(full),
            );
            return;
        }

        if !self.evolve_states.contains(property) && !local_lets.contains(property) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolveCannotMutateOuterVar,
                    DiagnosticPhase::Build,
                    format!(
                        "Cannot mutate `{property}` inside `evolve`; only `state` and local `let` variables declared in this `evolve` block can be assigned"
                    ),
                )
                .with_ast_span(span)
                .with_byte_span(value_span)
                .with_subject(property),
            );
            return;
        }

        if op.is_compound() {
            let target_ty = self.typed.lookup_ident(property);
            let rhs_ty = typing::infer_expr_type(value, &self.typed);
            if let Some(message) = compound_assignment_problem(op, target_ty.as_ref(), &rhs_ty) {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::EvolveUnsupportedCompoundOp,
                        DiagnosticPhase::Build,
                        message,
                    )
                    .with_ast_span(span)
                    .with_byte_span(value_span)
                    .with_subject(property),
                );
            }
        }
    }

    pub(super) fn check_prev_call(
        &self,
        args: &[crate::ast::CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if !self.in_evolve {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolvePrevInvalidArg,
                    DiagnosticPhase::Build,
                    "`prev(...)` can only be called inside an `evolve` block",
                )
                .with_byte_span(args.first().and_then(|a| a.byte_span))
                .with_subject("prev"),
            );
            return;
        }
        let valid_arg = args.len() == 1
            && (args[0].name.is_none() || args[0].name.as_deref() == Some("state"))
            && matches!(&args[0].value, Expr::Ident(name) if self.evolve_states.contains(name));
        if !valid_arg {
            let msg = if args.len() != 1 {
                format!(
                    "`prev(...)` expects exactly 1 `state` variable argument, found {}",
                    args.len()
                )
            } else {
                "`prev(...)` argument must be a `state` variable declared in the current `evolve` block"
                    .to_string()
            };
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolvePrevInvalidArg,
                    DiagnosticPhase::Build,
                    msg,
                )
                .with_byte_span(args.first().and_then(|a| a.byte_span))
                .with_subject("prev"),
            );
        }
    }
}

fn is_supported_state_type(ty: &TypedType) -> bool {
    matches!(
        ty,
        TypedType::Any
            | TypedType::Error
            | TypedType::Num
            | TypedType::Vec2
            | TypedType::Vec3
            | TypedType::Bool
    )
}

fn stmt_span(stmt: &Stmt) -> Option<Span> {
    match stmt {
        Stmt::ActorDecl { span, .. }
        | Stmt::LetDecl { span, .. }
        | Stmt::StateDecl { span, .. }
        | Stmt::Evolve { span, .. }
        | Stmt::Integrate { span, .. }
        | Stmt::PoseDecl { span, .. }
        | Stmt::OnEvent { span, .. }
        | Stmt::TypeAlias { span, .. }
        | Stmt::Import { span, .. }
        | Stmt::Keyframe { span, .. }
        | Stmt::RelativeKeyframe { span, .. }
        | Stmt::RelativeEndKeyframe { span, .. }
        | Stmt::Assignment { span, .. }
        | Stmt::Sequence { span, .. }
        | Stmt::Stagger { span, .. }
        | Stmt::Always { span, .. }
        | Stmt::ReactiveBinding { span, .. }
        | Stmt::PublicProp { span, .. }
        | Stmt::Conditional { span, .. }
        | Stmt::Match { span, .. }
        | Stmt::ForLoop { span, .. }
        | Stmt::ComponentDef(_, span)
        | Stmt::FnDecl { span, .. }
        | Stmt::Block { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::Expr { span, .. }
        | Stmt::Config { span, .. }
        | Stmt::Scene { span, .. }
        | Stmt::Play { span, .. }
        | Stmt::Step { span, .. }
        | Stmt::Comment(_, span) => *span,
    }
}
