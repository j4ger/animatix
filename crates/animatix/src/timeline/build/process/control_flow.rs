//! Control-flow, loop, array-index, and purity helpers for statement lowering.

use super::pattern::build_eval_env_static;
use super::*;

pub(crate) fn bind_loop_var(
    env: &mut Environment,
    var: &LoopPattern,
    value: Value,
    index: usize,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match var {
        LoopPattern::Single(name) => {
            env.set(name, value);
            if name == "t" {
                env.set_authored_t_binding(true);
            }
        },
        LoopPattern::Tuple(names) => {
            let components: Vec<Value> = match &value {
                Value::List(items) => items.to_vec(),
                Value::Vec2(v) => v.iter().map(|&x| Value::Num(x)).collect(),
                Value::Vec3(v) => v.iter().map(|&x| Value::Num(x)).collect(),
                Value::Vec4(v) => v.iter().map(|&x| Value::Num(x)).collect(),
                Value::Color(v) => v.iter().map(|&x| Value::Num(x)).collect(),
                other => vec![other.clone()],
            };
            let min_len = names.len().min(components.len());
            for (i, name) in names.iter().enumerate().take(min_len) {
                env.set(name, components[i].clone());
            }
            if names.iter().any(|name| name == "t") {
                env.set_authored_t_binding(true);
            }
            if names.len() != components.len() {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "For loop tuple destructuring: expected {} variables but got {} components in value at index {}",
                            names.len(), components.len(), index
                        ),
                    )
                );
            }
        },
    }
}

impl Timeline {
    /// Lower one build-time `match`: evaluate the scrutinee, then process the
    /// body of the first arm that matches.
    pub(super) fn process_match_stmt(
        &mut self,
        scrutinee: &Expr,
        arms: &[(MatchPattern, Vec<Stmt>)],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let eval_env = self.build_eval_env(time_ms as u64);
        let value = match evaluate_expr(scrutinee, &eval_env) {
            Ok(v) => v,
            Err(e) => {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::ModuleExportEvalError,
                    DiagnosticPhase::Build,
                    format!("Failed to evaluate match scrutinee: {}; skipping match.", e),
                ));
                return;
            },
        };
        let mut matched = false;
        for (pat, body) in arms {
            if pattern_matches(pat, &value) {
                self.process_body(time_ms, body, parent_label, diagnostics);
                matched = true;
                break;
            }
        }
        if !matched {
            let has_wildcard = arms.iter().any(|(pat, _)| matches!(pat, MatchPattern::Wildcard));
            if !has_wildcard {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "match scrutinee evaluated to {:?} but no arm matched and no `_` wildcard arm was provided",
                            value
                        ),
                    )
                );
            }
            // Any missing wildcard was already diagnosed; do not warn twice.
        }
    }

    /// Evaluate a build-time `if` once and lower only the chosen branch.
    pub(super) fn process_conditional(
        &mut self,
        time_ms: f64,
        condition: &Expr,
        then_branch: &[Stmt],
        else_branch: Option<&[Stmt]>,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let eval_env = self.build_eval_env(time_ms as u64);
        match evaluate_expr(condition, &eval_env) {
            Ok(value) if value.is_truthy() => {
                self.process_body(time_ms, then_branch, parent_label, diagnostics);
            },
            Ok(_) => {
                if let Some(else_branch) = else_branch {
                    self.process_body(time_ms, else_branch, parent_label, diagnostics);
                }
            },
            Err(e) => {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Failed to evaluate `if` condition: {e}; skipping the block."),
                ));
            },
        }
    }

    /// Lower the body per value. Clean up loop bindings after closures capture them.
    /// A `[step: 250ms]` modifier advances the clock between emitted events.
    pub(in crate::timeline::build) fn process_for_loop_stmts(
        &mut self,
        var: &LoopPattern,
        index_var: &Option<String>,
        iterable: &Expr,
        body: &[Stmt],
        modifiers: &[Modifier],
        loop_span: Option<crate::ast::Span>,
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let step_ms = parse_for_loop_step(modifiers, &self.env, time_ms, diagnostics);
        let scope = crate::timeline::env::LoopScope::capture(&self.env, var, index_var.as_deref());
        let saved_evolve_aliases = self.deferred_build.evolve_state_aliases.clone();
        let loop_path = loop_span.and_then(|sp| self.resolve_span_path(sp));
        self.build_loop_scopes.push(scope.names().map(str::to_string).collect());
        self.build_loop_let_captures.push(Vec::new());
        self.deferred_build
            .build_loop_stack
            .push(crate::timeline::world::LoopProvenance {
                iteration: 0,
                loop_span,
                loop_path,
            });
        for (idx, value) in for_iter_values(iterable, &self.env).into_iter().enumerate() {
            if let Some(frame) = self.deferred_build.build_loop_stack.last_mut() {
                frame.iteration = idx;
            }
            self.deferred_build.evolve_state_aliases = saved_evolve_aliases.clone();
            if let Some(captures) = self.build_loop_let_captures.last_mut() {
                captures.clear();
            }
            bind_loop_var(&mut self.env, var, value, idx, diagnostics);
            if let Some(iv) = index_var {
                self.env.set(iv, Value::Num(idx as f64));
                if iv == "t" {
                    self.env.set_authored_t_binding(true);
                }
            }
            self.process_body(time_ms + step_ms * idx as f64, body, parent_label, diagnostics);
        }
        self.deferred_build.build_loop_stack.pop();
        self.deferred_build.evolve_state_aliases = saved_evolve_aliases;
        self.build_loop_let_captures.pop();
        self.build_loop_scopes.pop();
        scope.restore(&mut self.env);
    }

    /// Same as process_for_loop_stmts but for InlineItem bodies.
    pub(in crate::timeline::build) fn process_for_loop_inline_items(
        &mut self,
        var: &LoopPattern,
        index_var: &Option<String>,
        iterable: &Expr,
        body: &[InlineItem],
        loop_span: Option<crate::ast::Span>,
        time_ms: f64,
        parent_label: &str,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let scope = crate::timeline::env::LoopScope::capture(&self.env, var, index_var.as_deref());
        let saved_evolve_aliases = self.deferred_build.evolve_state_aliases.clone();
        let loop_path = loop_span.and_then(|sp| self.resolve_span_path(sp));
        self.build_loop_scopes.push(scope.names().map(str::to_string).collect());
        self.build_loop_let_captures.push(Vec::new());
        self.deferred_build
            .build_loop_stack
            .push(crate::timeline::world::LoopProvenance {
                iteration: 0,
                loop_span,
                loop_path,
            });
        for (idx, value) in for_iter_values(iterable, &self.env).into_iter().enumerate() {
            if let Some(frame) = self.deferred_build.build_loop_stack.last_mut() {
                frame.iteration = idx;
            }
            self.deferred_build.evolve_state_aliases = saved_evolve_aliases.clone();
            if let Some(captures) = self.build_loop_let_captures.last_mut() {
                captures.clear();
            }
            bind_loop_var(&mut self.env, var, value, idx, diagnostics);
            if let Some(iv) = index_var {
                self.env.set(iv, Value::Num(idx as f64));
                if iv == "t" {
                    self.env.set_authored_t_binding(true);
                }
            }
            self.process_inline_items(time_ms, body, parent_label, diagnostics);
        }
        self.deferred_build.build_loop_stack.pop();
        self.deferred_build.evolve_state_aliases = saved_evolve_aliases;
        self.build_loop_let_captures.pop();
        self.build_loop_scopes.pop();
        scope.restore(&mut self.env);
    }
}

/// Resolve a loop’s `step` once at entry (e.g. `for i in {0, 1, 2} [step: 250ms]`).
/// Missing steps default to 0ms; invalid or negative values warn and use 0ms.
pub(crate) fn parse_for_loop_step(
    modifiers: &[Modifier],
    env: &Environment,
    time_ms: f64,
    diagnostics: &mut Vec<Diagnostic>,
) -> f64 {
    for modifier in modifiers {
        if modifier.name.as_deref() == Some("step") {
            let eval_env = build_eval_env_static(env, time_ms.max(0.0) as u64);
            let parsed =
                crate::timeline::timing::duration_expr_to_ms(&modifier.value).or_else(|| {
                    match &modifier.value {
                        Expr::Str(raw) => parse_duration_literal(raw),
                        _ => match evaluate_expr(&modifier.value, &eval_env).ok()? {
                            Value::Duration(seconds) if seconds.is_finite() => {
                                let milliseconds = seconds * 1000.0;
                                milliseconds.is_finite().then_some(milliseconds)
                            },
                            _ => None,
                        },
                    }
                });
            return match parsed {
                Some(ms) if ms >= 0.0 => ms,
                Some(ms) => {
                    diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::InvalidModifierValue,
                        DiagnosticPhase::Build,
                        format!("For-loop 'step' must be non-negative, got {ms}ms; ignoring."),
                    ));
                    0.0
                },
                None => {
                    diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::InvalidModifierValue,
                        DiagnosticPhase::Build,
                        "For-loop 'step' expects a time literal such as 250ms or 1s; ignoring."
                            .to_string(),
                    ));
                    0.0
                },
            };
        }
    }
    0.0
}

/// Resolve an optional actor-array index; plain labels pass through.
/// Example: `bars` with `array_index: Some(Num(0))` → `"bars__0"`.
pub(crate) fn resolve_array_index(
    label: &str,
    array_index: &Option<Expr>,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    time_ms: u64,
) -> String {
    match array_index {
        Some(index_expr) => {
            let eval_env = build_eval_env_static(env, time_ms);
            match evaluate_expr(index_expr, &eval_env) {
                Ok(Value::Num(n)) if n >= 0.0 && n == n.floor() => {
                    crate::ast::array_actor_label(label, n as usize)
                },
                Ok(Value::Num(n)) => {
                    diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Array index for '{}' must be a non-negative integer, got {}",
                            label, n
                        ),
                    ));
                    label.to_string()
                },
                _ => {
                    diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!("Array index for '{}' must evaluate to a number", label),
                    ));
                    label.to_string()
                },
            }
        },
        None => label.to_string(),
    }
}

/// Returns true if `expr` only depends on lexical/environment bindings and pure
/// built-in functions (never on actor properties or `scene.*` lookups).
pub(super) fn expr_is_pure_env_only(expr: &Expr, no_actors: bool) -> bool {
    match expr {
        Expr::Num(_)
        | Expr::Percent(_)
        | Expr::Angle(_)
        | Expr::Duration(_)
        | Expr::Str(_)
        | Expr::Color(_)
        | Expr::Bool(_)
        | Expr::Null => true,
        Expr::Ident(name) => name != "scene",
        Expr::Tuple(items) | Expr::List(items) => {
            items.iter().all(|e| expr_is_pure_env_only(e, no_actors))
        },
        Expr::Unary(op, inner) => {
            *op != crate::ast::UnaryOp::Ref && expr_is_pure_env_only(inner, no_actors)
        },
        Expr::Binary(l, _, r) => {
            expr_is_pure_env_only(l, no_actors) && expr_is_pure_env_only(r, no_actors)
        },
        Expr::Index(base, idx) => {
            expr_is_pure_env_only(base, no_actors) && expr_is_pure_env_only(idx, no_actors)
        },
        Expr::Call(callee, args) => {
            let args_ok = args.iter().all(|a| expr_is_pure_env_only(&a.value, no_actors));
            if !args_ok {
                return false;
            }
            if no_actors {
                return expr_is_pure_env_only(callee, no_actors);
            }
            matches!(
                callee.as_ref(),
                Expr::Ident(name)
                    if animatix_core::builtins::scalar::builtin_caps(name)
                        .contains(animatix_core::builtins::scalar::BuiltinCaps::PURE_ENV_ONLY)
            )
        },
        _ => false,
    }
}
