//! Shared validation and lowering for trailing `[...]` timing modifiers on call
//! statements (`fade_in(title) [1s, out]`, `title.fade_in() [0.8s, delay: 0.2s, in_out]`).

use crate::ast::{CallArgument, Expr, Modifier, Span};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::easing::{easing_expects_args, parse_easing_expr};

/// Result of merging trailing `[...]` timing modifiers into a call expression.
#[derive(Clone, Debug)]
pub struct MergedCall {
    /// Merged expression (an `Expr::Call` with timing modifiers appended as named
    /// arguments when the input was a call, or the original expression otherwise).
    pub expr: Expr,
    /// Validation diagnostics for conflicting, unsupported, or misplaced modifiers.
    pub diagnostics: Vec<Diagnostic>,
}

/// Merge trailing `[...]` timing modifiers into an expression-statement call,
/// validating modifier keys, bare values, and conflicts against explicit arguments.
pub fn merge_call_modifiers(expr: &Expr, modifiers: &[Modifier], span: Option<Span>) -> MergedCall {
    if modifiers.is_empty() {
        return MergedCall {
            expr: expr.clone(),
            diagnostics: Vec::new(),
        };
    }

    let Expr::Call(callee, args) = expr else {
        return MergedCall {
            expr: expr.clone(),
            diagnostics: vec![
                Diagnostic::error(
                    DiagnosticCode::UnsupportedModifierKey,
                    DiagnosticPhase::Build,
                    "Timing modifiers `[...]` on an expression statement require a call.",
                )
                .with_ast_span(span),
            ],
        };
    };

    let mut diagnostics = Vec::new();
    let (mut seen_duration, mut seen_delay, mut seen_ease) =
        bound_timing_params_from_args(callee, args);
    let mut merged_args = args.clone();

    for modifier in modifiers {
        match modifier.name.as_deref() {
            Some("duration") => {
                if seen_duration {
                    diagnostics.push(conflict_diagnostic("duration", span));
                } else {
                    seen_duration = true;
                    merged_args.push(CallArgument {
                        name: Some("duration".to_string()),
                        value: modifier.value.clone(),
                        byte_span: None,
                    });
                }
            },
            Some("delay") => {
                if seen_delay {
                    diagnostics.push(conflict_diagnostic("delay", span));
                } else {
                    seen_delay = true;
                    merged_args.push(CallArgument {
                        name: Some("delay".to_string()),
                        value: modifier.value.clone(),
                        byte_span: None,
                    });
                }
            },
            Some("ease") => {
                if seen_ease {
                    diagnostics.push(conflict_diagnostic("ease", span));
                } else {
                    seen_ease = true;
                    merged_args.push(CallArgument {
                        name: Some("ease".to_string()),
                        value: modifier.value.clone(),
                        byte_span: None,
                    });
                }
            },
            Some("stagger" | "each") => {
                merged_args.push(CallArgument {
                    name: Some("stagger".to_string()),
                    value: modifier.value.clone(),
                    byte_span: None,
                });
            },
            Some("hold") => diagnostics.push(yoyo_unsupported_diagnostic("hold:", span)),
            Some(other) => {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::UnsupportedModifierKey,
                        DiagnosticPhase::Build,
                        format!(
                            "Unsupported timing modifier '{other}' on call statement; supported modifiers are duration shorthand, `duration:`, `delay:`, and `ease:` / bare easing."
                        ),
                    )
                    .with_subject(other.to_string())
                    .with_ast_span(span),
                );
            },
            None => {
                if matches!(&modifier.value, Expr::Ident(name) if name == "yoyo") {
                    diagnostics.push(yoyo_unsupported_diagnostic("yoyo", span));
                } else if matches!(modifier.value, Expr::Duration(_)) {
                    if seen_duration {
                        diagnostics.push(conflict_diagnostic("duration", span));
                    } else {
                        seen_duration = true;
                        merged_args.push(CallArgument {
                            name: Some("duration".to_string()),
                            value: modifier.value.clone(),
                            byte_span: None,
                        });
                    }
                } else if is_bare_easing(&modifier.value) {
                    if seen_ease {
                        diagnostics.push(conflict_diagnostic("ease", span));
                    } else {
                        seen_ease = true;
                        merged_args.push(CallArgument {
                            name: Some("ease".to_string()),
                            value: modifier.value.clone(),
                            byte_span: None,
                        });
                    }
                } else {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidModifierValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Unsupported bare modifier '{}' on call statement; expected a duration like `1s`/`500ms` or an easing like `out`/`in_out`.",
                                crate::diag_format::format_expr(&modifier.value)
                            ),
                        )
                        .with_ast_span(span),
                    );
                }
            },
        }
    }

    MergedCall {
        expr: Expr::Call(callee.clone(), merged_args),
        diagnostics,
    }
}

/// Merge trailing `[...]` timing modifiers into `expr`, discarding validation
/// diagnostics. Used by extent estimation and baseline passes where the primary
/// build/typecheck pass already reports modifier diagnostics.
pub fn merge_call_modifiers_best_effort(expr: &Expr, modifiers: &[Modifier]) -> Expr {
    if modifiers.is_empty() {
        return expr.clone();
    }
    merge_call_modifiers(expr, modifiers, None).expr
}

fn is_bare_easing(expr: &Expr) -> bool {
    parse_easing_expr(expr).is_some()
        || matches!(
            expr,
            Expr::Call(callee, _)
                if callee
                    .callable_name()
                    .as_deref()
                    .is_some_and(|name| easing_expects_args(name).is_some())
        )
}

fn conflict_diagnostic(key: &str, span: Option<Span>) -> Diagnostic {
    Diagnostic::error(
        DiagnosticCode::ConflictingModifierKey,
        DiagnosticPhase::Build,
        format!(
            "Conflicting '{key}' on call statement: specified both in call arguments and trailing `[...]` modifiers."
        ),
    )
    .with_subject(key.to_string())
    .with_ast_span(span)
}

fn yoyo_unsupported_diagnostic(key: &str, span: Option<Span>) -> Diagnostic {
    Diagnostic::error(
        DiagnosticCode::InvalidModifierValue,
        DiagnosticPhase::Build,
        format!(
            "`{key}` is only supported on continuously interpolatable property assignments and variable tracks; timeline calls do not support it."
        ),
    )
    .with_subject(key.to_string())
    .with_ast_span(span)
}

fn bound_timing_params_from_args(callee: &Expr, args: &[CallArgument]) -> (bool, bool, bool) {
    let mut has_duration = false;
    let mut has_delay = false;
    let mut has_ease = false;

    for arg in args {
        match arg.name.as_deref() {
            Some("duration") => has_duration = true,
            Some("delay") => has_delay = true,
            Some("ease") => has_ease = true,
            _ => {},
        }
    }

    let (descriptor, receiver_offset) = match callee {
        Expr::Field(_, method) => (animatix_core::builtins::callable::callable(method), 1usize),
        _ => {
            let name = callee.callable_name();
            let unqualified = name.as_deref().map(|raw| raw.rsplit("::").next().unwrap_or(raw));
            (unqualified.and_then(animatix_core::builtins::callable::callable), 0usize)
        },
    };

    if let Some(descriptor) = descriptor {
        let mut positional_index = receiver_offset;
        for arg in args {
            if arg.name.is_some() {
                continue;
            }
            if let Some(param) = descriptor.params.get(positional_index) {
                match param.name.as_str() {
                    "duration" => has_duration = true,
                    "delay" => has_delay = true,
                    "ease" => has_ease = true,
                    _ => {},
                }
            }
            positional_index += 1;
        }
    }

    (has_duration, has_delay, has_ease)
}
