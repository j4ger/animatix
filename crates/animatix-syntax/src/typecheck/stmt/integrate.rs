//! Typechecking for scoped `rk4 { ... }` and `verlet (q: v, ...) { ... }`
//! integrator blocks inside `evolve`.

use std::collections::{HashMap, HashSet};

use crate::ast::{Expr, IntegrateStmt, IntegratorKind, Span, VerletPair};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::typing::{self, Type as TypedType};
use crate::visit::{AstVisitor, walk_expr};

use super::super::TypeEnv;

impl<'a> TypeEnv<'a> {
    /// Reject a `Stmt::Integrate` encountered outside an `evolve` block.
    pub(super) fn check_integrate_outside_evolve(
        &mut self,
        kind: IntegratorKind,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let kw = match kind {
            IntegratorKind::Rk4 => "rk4",
            IntegratorKind::Verlet => "verlet",
        };
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::EvolveInvalidIntegrate,
                DiagnosticPhase::Build,
                format!("`{kw}` integrator blocks can only be used inside an `evolve` block"),
            )
            .with_ast_span(span),
        );
    }

    /// Typecheck a scoped `rk4 { ... }` or `verlet (q: v, ...) { ... }` block
    /// inside an `evolve` step body.
    pub(super) fn check_evolve_integrate(
        &mut self,
        kind: IntegratorKind,
        pairs: &[VerletPair],
        body: &[IntegrateStmt],
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut verlet_velocities: HashSet<String> = HashSet::new();
        if kind == IntegratorKind::Verlet {
            self.validate_verlet_pairs(pairs, span, &mut verlet_velocities, diagnostics);
        }

        let saved_typed = self.typed.clone();
        let mut vel_tainted: HashSet<String> = verlet_velocities.clone();
        let mut assigned_targets: HashSet<String> = HashSet::new();

        self.check_integrate_stmts(
            kind,
            body,
            &verlet_velocities,
            &mut vel_tainted,
            &mut assigned_targets,
            diagnostics,
        );

        self.typed = saved_typed;
    }

    fn validate_verlet_pairs(
        &self,
        pairs: &[VerletPair],
        block_span: Option<Span>,
        verlet_velocities: &mut HashSet<String>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if pairs.is_empty() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolveInvalidIntegrate,
                    DiagnosticPhase::Build,
                    "`verlet` requires at least one `(position: velocity)` state pair",
                )
                .with_ast_span(block_span),
            );
            return;
        }

        let mut seen_states: HashMap<&str, &str> = HashMap::new();
        for pair in pairs {
            let p_span = pair.span.or(block_span);
            if pair.position == pair.velocity {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::EvolveInvalidIntegrate,
                        DiagnosticPhase::Build,
                        format!(
                            "`verlet` pair cannot bind `{}` as both position and velocity",
                            pair.position
                        ),
                    )
                    .with_ast_span(p_span)
                    .with_subject(&pair.position),
                );
                continue;
            }

            let pos_ok = self.check_verlet_state_role(
                &pair.position,
                "position",
                p_span,
                &mut seen_states,
                diagnostics,
            );
            let vel_ok = self.check_verlet_state_role(
                &pair.velocity,
                "velocity",
                p_span,
                &mut seen_states,
                diagnostics,
            );

            if pos_ok && vel_ok {
                let pos_ty = self.typed.lookup_ident(&pair.position).unwrap_or(TypedType::Any);
                let vel_ty = self.typed.lookup_ident(&pair.velocity).unwrap_or(TypedType::Any);
                if !matches!(pos_ty, TypedType::Any | TypedType::Error)
                    && !matches!(vel_ty, TypedType::Any | TypedType::Error)
                    && pos_ty != vel_ty
                {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::EvolveInvalidIntegrate,
                            DiagnosticPhase::Build,
                            format!(
                                "`verlet` pair `({}: {})` has mismatched state types: `{}` is `{}` but `{}` is `{}`",
                                pair.position, pair.velocity, pair.position, pos_ty, pair.velocity, vel_ty
                            ),
                        )
                        .with_ast_span(p_span),
                    );
                }
                verlet_velocities.insert(pair.velocity.clone());
            }
        }
    }

    fn check_verlet_state_role<'b>(
        &self,
        name: &'b str,
        role: &'static str,
        span: Option<Span>,
        seen_states: &mut HashMap<&'b str, &'static str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        if !self.evolve_states.contains(name) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolveInvalidIntegrate,
                    DiagnosticPhase::Build,
                    format!(
                        "`verlet` {role} `{name}` must be a `state` variable declared in this `evolve` block"
                    ),
                )
                .with_ast_span(span)
                .with_subject(name),
            );
            return false;
        }
        if let Some(prev_role) = seen_states.insert(name, role) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolveInvalidIntegrate,
                    DiagnosticPhase::Build,
                    format!(
                        "`state {name}` is listed more than once in `verlet` header (already bound as {prev_role})"
                    ),
                )
                .with_ast_span(span)
                .with_subject(name),
            );
            return false;
        }
        if let Some(ty) = self.typed.lookup_ident(name)
            && !is_differentiable_type(&ty)
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolveInvalidIntegrate,
                    DiagnosticPhase::Build,
                    format!(
                        "`verlet` {role} `{name}` has type `{ty}`; only numeric states (`Num`, `Vec2`, `Vec3`) can be integrated"
                    ),
                )
                .with_ast_span(span)
                .with_subject(name),
            );
            return false;
        }
        true
    }

    fn check_integrate_stmts(
        &mut self,
        kind: IntegratorKind,
        stmts: &[IntegrateStmt],
        verlet_velocities: &HashSet<String>,
        vel_tainted: &mut HashSet<String>,
        assigned_targets: &mut HashSet<String>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for stmt in stmts {
            match stmt {
                IntegrateStmt::LetDecl { name, value, span } => {
                    if matches!(name.as_str(), "t" | "elapsed" | "dt") {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::EvolveInvalidIntegrate,
                                DiagnosticPhase::Build,
                                format!(
                                    "Cannot shadow built-in simulation variable `{name}` inside an integrator block"
                                ),
                            )
                            .with_ast_span(*span)
                            .with_subject(name),
                        );
                    }
                    self.check_spanned_expr(value, *span, None, diagnostics);
                    let ty = typing::infer_expr_type(value, &self.typed);
                    self.typed.bind(name, ty);
                    if kind == IntegratorKind::Verlet {
                        if expr_refs_any(value, vel_tainted) {
                            vel_tainted.insert(name.clone());
                        } else {
                            vel_tainted.remove(name);
                        }
                    }
                },
                IntegrateStmt::DerivAssign {
                    target,
                    value,
                    span,
                } => {
                    self.check_deriv_assign(
                        kind,
                        target,
                        value,
                        *span,
                        verlet_velocities,
                        vel_tainted,
                        assigned_targets,
                        diagnostics,
                    );
                },
                IntegrateStmt::Conditional {
                    condition,
                    then_branch,
                    else_branch,
                    span,
                } => {
                    self.check_spanned_expr(condition, *span, None, diagnostics);
                    let cond_ty = typing::infer_expr_type(condition, &self.typed);
                    if !matches!(cond_ty, TypedType::Bool | TypedType::Any | TypedType::Error) {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::TypeMismatch,
                                DiagnosticPhase::Build,
                                format!(
                                    "`if` condition inside integrator block must be `Bool`, got `{cond_ty}`"
                                ),
                            )
                            .with_ast_span(*span),
                        );
                    }
                    let saved_typed = self.typed.clone();
                    let mut then_tainted = vel_tainted.clone();
                    self.check_integrate_stmts(
                        kind,
                        then_branch,
                        verlet_velocities,
                        &mut then_tainted,
                        assigned_targets,
                        diagnostics,
                    );
                    self.typed = saved_typed;

                    if let Some(eb) = else_branch {
                        let saved_typed = self.typed.clone();
                        let mut else_tainted = vel_tainted.clone();
                        self.check_integrate_stmts(
                            kind,
                            eb,
                            verlet_velocities,
                            &mut else_tainted,
                            assigned_targets,
                            diagnostics,
                        );
                        self.typed = saved_typed;
                    }
                },
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_deriv_assign(
        &mut self,
        kind: IntegratorKind,
        target: &str,
        value: &Expr,
        span: Option<Span>,
        verlet_velocities: &HashSet<String>,
        vel_tainted: &HashSet<String>,
        assigned_targets: &mut HashSet<String>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        self.check_spanned_expr(value, span, None, diagnostics);

        match kind {
            IntegratorKind::Rk4 => {
                if !self.evolve_states.contains(target) {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::EvolveInvalidIntegrate,
                            DiagnosticPhase::Build,
                            format!(
                                "`d({target})` target must be a `state` variable declared in this `evolve` block"
                            ),
                        )
                        .with_ast_span(span)
                        .with_subject(target),
                    );
                    return;
                }
            },
            IntegratorKind::Verlet => {
                if !verlet_velocities.contains(target) {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::EvolveInvalidIntegrate,
                            DiagnosticPhase::Build,
                            format!(
                                "`d({target})` inside `verlet` must target a paired velocity state declared in `verlet (q: v)`"
                            ),
                        )
                        .with_ast_span(span)
                        .with_subject(target),
                    );
                    return;
                }
            },
        }

        if let Some(target_ty) = self.typed.lookup_ident(target) {
            if !is_differentiable_type(&target_ty) {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::EvolveInvalidIntegrate,
                        DiagnosticPhase::Build,
                        format!(
                            "Cannot differentiate `state {target}` of type `{target_ty}`; only `Num`, `Vec2`, and `Vec3` states support `d(...)`"
                        ),
                    )
                    .with_ast_span(span)
                    .with_subject(target),
                );
                return;
            }
            let val_ty = typing::infer_expr_type(value, &self.typed);
            if !matches!(target_ty, TypedType::Any | TypedType::Error)
                && !matches!(val_ty, TypedType::Any | TypedType::Error)
                && target_ty != val_ty
            {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::TypeMismatch,
                        DiagnosticPhase::Build,
                        format!(
                            "`d({target})` expects `{target_ty}` to match `state {target}`, got `{val_ty}`"
                        ),
                    )
                    .with_ast_span(span)
                    .with_subject(target),
                );
            }
        }

        if kind == IntegratorKind::Verlet && expr_refs_any(value, vel_tainted) {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::EvolveVerletVelocityDep,
                    DiagnosticPhase::Build,
                    format!(
                        "`d({target})` inside `verlet` depends on velocity state; standard Velocity Verlet is only symplectic and 2nd-order for position/time-only accelerations `a(q, t)` (consider `rk4` for velocity-dependent damping/drag)"
                    ),
                )
                .with_ast_span(span)
                .with_subject(target),
            );
        }

        assigned_targets.insert(target.to_string());
    }
}

fn is_differentiable_type(ty: &TypedType) -> bool {
    matches!(
        ty,
        TypedType::Any | TypedType::Error | TypedType::Num | TypedType::Vec2 | TypedType::Vec3
    )
}

fn expr_refs_any(expr: &Expr, names: &HashSet<String>) -> bool {
    struct RefFinder<'a> {
        names: &'a HashSet<String>,
        found: bool,
    }
    impl<'ast> AstVisitor<'ast> for RefFinder<'_> {
        fn visit_expr(&mut self, expr: &'ast Expr) {
            if self.found {
                return;
            }
            if let Expr::Ident(name) = expr
                && self.names.contains(name)
            {
                self.found = true;
                return;
            }
            walk_expr(self, expr);
        }
    }
    let mut finder = RefFinder {
        names,
        found: false,
    };
    finder.visit_expr(expr);
    finder.found
}
