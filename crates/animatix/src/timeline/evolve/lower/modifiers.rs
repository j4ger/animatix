//! Header modifier parsing and leading `state` / `pub state` extraction for `evolve` blocks.

use std::collections::HashMap;

use crate::ast::{Modifier, Span, Stmt};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::env::{Environment, Value};
use crate::timeline::evolve::{EvolveBakeConfig, PendingEvolveBlock};
use crate::timeline::utils;

use super::{EvolveTiming, StateKind, StateSlotMeta};

fn eval_modifier_seconds(modifier: &Modifier, env: &Environment) -> Option<f64> {
    let val = utils::evaluate_expr(&modifier.value, env).ok()?;
    match val {
        Value::Duration(s) | Value::Num(s) if s.is_finite() => Some(s),
        _ => None,
    }
}

pub(super) fn parse_evolve_modifiers(
    block: &PendingEvolveBlock,
    fallback_end_s: f64,
    config: &EvolveBakeConfig,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<EvolveTiming> {
    let mut dt_s = config.default_dt_s;
    let mut from_s = block.at_ms as f64 / 1000.0;
    let mut to_s: Option<f64> = None;
    let mut duration_s: Option<f64> = None;
    let mut sample_rate_hz = config.default_sample_rate_hz;

    for modifier in &block.modifiers {
        match modifier.name.as_deref() {
            Some("dt") => match eval_modifier_seconds(modifier, &block.initial_env) {
                Some(v) if v > 0.0 && (1.0 / v).is_finite() => dt_s = v,
                _ => {
                    push_modifier_error(
                        diagnostics,
                        block.span,
                        "`evolve` modifier `dt` must be a finite positive number or duration.",
                    );
                    return None;
                },
            },
            Some("from") => match eval_modifier_seconds(modifier, &block.initial_env) {
                Some(v) if v >= 0.0 => from_s = v,
                _ => {
                    push_modifier_error(
                        diagnostics,
                        block.span,
                        "`evolve` modifier `from` must be a finite non-negative time.",
                    );
                    return None;
                },
            },
            Some("to") => match eval_modifier_seconds(modifier, &block.initial_env) {
                Some(v) => to_s = Some(v),
                None => {
                    push_modifier_error(
                        diagnostics,
                        block.span,
                        "`evolve` modifier `to` must be a finite time.",
                    );
                    return None;
                },
            },
            Some("duration") => match eval_modifier_seconds(modifier, &block.initial_env) {
                Some(v) if v >= 0.0 => duration_s = Some(v),
                _ => {
                    push_modifier_error(
                        diagnostics,
                        block.span,
                        "`evolve` modifier `duration` must be a finite non-negative duration.",
                    );
                    return None;
                },
            },
            Some("sample_rate") => match eval_modifier_seconds(modifier, &block.initial_env) {
                Some(v) if v > 0.0 => sample_rate_hz = v,
                _ => {
                    push_modifier_error(
                        diagnostics,
                        block.span,
                        "`evolve` modifier `sample_rate` must be a finite positive frequency in Hz.",
                    );
                    return None;
                },
            },
            None => {
                push_modifier_error(
                    diagnostics,
                    block.span,
                    "Positional `evolve` modifiers are not supported; use named modifiers such as `duration: 5s`.",
                );
                return None;
            },
            Some(other) => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::EvolveInvalidModifier,
                        DiagnosticPhase::Build,
                        format!("Unknown `evolve` modifier `{other}` ignored."),
                    )
                    .with_ast_span(block.span),
                );
            },
        }
    }

    if to_s.is_some() && duration_s.is_some() {
        push_modifier_error(
            diagnostics,
            block.span,
            "`evolve` cannot specify both `to` and `duration`.",
        );
        return None;
    }

    let inferred_end = to_s.is_none() && duration_s.is_none();
    let mut end_s = if let Some(to) = to_s {
        to
    } else if let Some(dur) = duration_s {
        from_s + dur
    } else {
        fallback_end_s
    };

    if inferred_end && (!end_s.is_finite() || end_s <= from_s) {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::EvolveInvalidModifier,
                DiagnosticPhase::Build,
                format!(
                    "`evolve` omitted `duration`/`to` and inferred scene end ({end_s:.3}s) is not after start time ({from_s:.3}s); add `duration:`, `to:`, or `config {{ duration: ... }}` to run simulation steps."
                ),
            )
            .with_ast_span(block.span),
        );
        end_s = from_s;
    } else if !end_s.is_finite() || end_s < from_s {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::EvolveInvalidModifier,
                DiagnosticPhase::Build,
                format!(
                    "`evolve` end time ({end_s:.3}s) is before start time ({from_s:.3}s); producing a single initial sample."
                ),
            )
            .with_ast_span(block.span),
        );
        end_s = from_s;
    }

    let max_rate = 1.0 / dt_s;
    if sample_rate_hz > max_rate {
        sample_rate_hz = max_rate;
    }

    Some(EvolveTiming {
        dt_s,
        from_s,
        end_s,
        sample_rate_hz,
    })
}

fn push_modifier_error(diagnostics: &mut Vec<Diagnostic>, span: Option<Span>, msg: &str) {
    diagnostics.push(
        Diagnostic::error(DiagnosticCode::EvolveInvalidModifier, DiagnosticPhase::Build, msg)
            .with_ast_span(span),
    );
}

pub(super) fn extract_states(
    body: &[Stmt],
    init_env: &mut Environment,
    block_span: Option<Span>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<(Vec<StateSlotMeta>, HashMap<String, usize>, usize)> {
    let mut states = Vec::new();
    let mut state_index = HashMap::new();
    let mut idx = 0;

    while idx < body.len() {
        match &body[idx] {
            Stmt::Comment(..) => idx += 1,
            Stmt::StateDecl {
                is_pub,
                name,
                value,
                span,
            } => {
                if state_index.contains_key(name) {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::EvolveDuplicateState,
                            DiagnosticPhase::Build,
                            format!("Duplicate `state` declaration `{name}` in `evolve` block."),
                        )
                        .with_subject(name)
                        .with_ast_span(span.or(block_span)),
                    );
                    return None;
                }
                let eval_val = match utils::evaluate_expr(value, init_env) {
                    Ok(v) => v,
                    Err(err) => {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::EvolveUnsupportedStateType,
                                DiagnosticPhase::Build,
                                format!(
                                    "Failed to evaluate initial value for `state {name}`: {err}"
                                ),
                            )
                            .with_subject(name)
                            .with_ast_span(span.or(block_span)),
                        );
                        return None;
                    },
                };
                let Some((kind, scalars)) = StateKind::from_value(&eval_val) else {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::EvolveUnsupportedStateType,
                            DiagnosticPhase::Build,
                            format!(
                                "`state {name}` has unsupported initial type; expected Number, Vec2, Vec3, or Bool."
                            ),
                        )
                        .with_subject(name)
                        .with_ast_span(span.or(block_span)),
                    );
                    return None;
                };
                let arity = kind.arity();
                if !scalars[..arity].iter().all(|x| x.is_finite()) {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::EvolveUnsupportedStateType,
                            DiagnosticPhase::Build,
                            format!("`state {name}` initializer evaluated to a non-finite value."),
                        )
                        .with_subject(name)
                        .with_ast_span(span.or(block_span)),
                    );
                    return None;
                }
                init_env.set(name, eval_val);

                let pos = states.len();
                states.push(StateSlotMeta {
                    name: name.clone(),
                    is_pub: *is_pub,
                    kind,
                    init_vals: scalars,
                    slot_start: 0,
                    prev_slot_start: None,
                });
                state_index.insert(name.clone(), pos);
                idx += 1;
            },
            _ => break,
        }
    }

    Some((states, state_index, idx))
}
