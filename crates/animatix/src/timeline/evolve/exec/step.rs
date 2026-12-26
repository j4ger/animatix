//! Per-block fixed-timestep integration loop and sample interpolation buffers.

use std::collections::HashSet;
use std::sync::Arc;

use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::env::Environment;
use crate::timeline::evolve::lower::{
    EvolveStepProgram, EvolveTiming, LoweredEvolveProgram, StateKind, StateSlotMeta,
};
use crate::timeline::evolve::series::{BakedData, BakedSeries};
use crate::timeline::vm::{NoopHost, ObjVal};

use super::fallback::exec_fallback_step;
use super::{BlockBudget, BlockExecResult, ResolvedDep};

enum SeriesBuf {
    Number(Vec<f64>),
    Vec2(Vec<[f64; 2]>),
    Vec3(Vec<[f64; 3]>),
    Bool(Vec<u8>),
}

impl SeriesBuf {
    fn with_capacity(kind: StateKind, cap: usize) -> Self {
        match kind {
            StateKind::Number => Self::Number(Vec::with_capacity(cap)),
            StateKind::Vec2 => Self::Vec2(Vec::with_capacity(cap)),
            StateKind::Vec3 => Self::Vec3(Vec::with_capacity(cap)),
            StateKind::Bool => Self::Bool(Vec::with_capacity(cap)),
        }
    }

    #[inline]
    fn push_exact(&mut self, slots: &[f64], start: usize) {
        match self {
            Self::Number(v) => v.push(slots[start]),
            Self::Vec2(v) => v.push([slots[start], slots[start + 1]]),
            Self::Vec3(v) => v.push([slots[start], slots[start + 1], slots[start + 2]]),
            Self::Bool(v) => v.push(u8::from(slots[start] != 0.0)),
        }
    }

    #[inline]
    fn push_lerped(&mut self, prev: &[f64], curr: &[f64], start: usize, alpha: f64) {
        match self {
            Self::Number(v) => {
                let a = prev[start];
                let b = curr[start];
                v.push(a + (b - a) * alpha);
            },
            Self::Vec2(v) => {
                let a0 = prev[start];
                let a1 = prev[start + 1];
                let b0 = curr[start];
                let b1 = curr[start + 1];
                v.push([a0 + (b0 - a0) * alpha, a1 + (b1 - a1) * alpha]);
            },
            Self::Vec3(v) => {
                let a0 = prev[start];
                let a1 = prev[start + 1];
                let a2 = prev[start + 2];
                let b0 = curr[start];
                let b1 = curr[start + 1];
                let b2 = curr[start + 2];
                v.push([
                    a0 + (b0 - a0) * alpha,
                    a1 + (b1 - a1) * alpha,
                    a2 + (b2 - a2) * alpha,
                ]);
            },
            Self::Bool(v) => {
                let flag = if alpha >= 1.0 - 1e-9 {
                    curr[start] != 0.0
                } else {
                    prev[start] != 0.0
                };
                v.push(u8::from(flag));
            },
        }
    }

    fn into_baked_data(self) -> BakedData {
        match self {
            Self::Number(v) => BakedData::Number(Arc::from(v)),
            Self::Vec2(v) => BakedData::Vec2(Arc::from(v)),
            Self::Vec3(v) => BakedData::Vec3(Arc::from(v)),
            Self::Bool(v) => BakedData::Bool(Arc::from(v)),
        }
    }
}

struct StepScratch {
    f_regs: Vec<f64>,
    prev_state_slots: Vec<f64>,
    o_regs: Vec<ObjVal>,
    scratch_env: Option<Environment>,
    prev_copy_pairs: Vec<(usize, usize)>,
    pub_bufs: Vec<SeriesBuf>,
    transient_bufs: Vec<(usize, SeriesBuf)>,
    diagnostics: Vec<Diagnostic>,
    next_sample_idx: usize,
    final_recorded: bool,
    last_recorded_t: f64,
    actual_end_s: f64,
    steps_executed: usize,
}

impl StepScratch {
    fn new(
        program: &LoweredEvolveProgram,
        budget: BlockBudget,
        pub_states: &[&StateSlotMeta],
        coupled_names: &HashSet<String>,
    ) -> Self {
        let timing = program.timing;
        let mut f_regs = vec![0.0; program.f_reg_count];
        for st in &program.states {
            let arity = st.kind.arity();
            f_regs[st.slot_start..st.slot_start + arity].copy_from_slice(&st.init_vals[..arity]);
        }
        if let Some(dt_reg) = program.slot_dt {
            f_regs[dt_reg] = timing.dt_s;
        }

        let state_slot_end =
            program.states.iter().map(|s| s.slot_start + s.kind.arity()).max().unwrap_or(0);
        let o_regs = match &program.step {
            EvolveStepProgram::Compiled(c) if c.o_reg_count > 0 => {
                vec![ObjVal::Empty; c.o_reg_count as usize]
            },
            _ => Vec::new(),
        };
        let scratch_env = match &program.step {
            EvolveStepProgram::Fallback { initial_env, .. } => Some((**initial_env).clone()),
            EvolveStepProgram::Compiled(_) => None,
        };
        let prev_copy_pairs: Vec<(usize, usize)> = program
            .states
            .iter()
            .filter_map(|st| st.prev_slot_start.map(|p| (st, p)))
            .flat_map(|(st, p)| (0..st.kind.arity()).map(move |o| (st.slot_start + o, p + o)))
            .collect();

        let pub_bufs: Vec<SeriesBuf> = pub_states
            .iter()
            .map(|s| {
                let mut buf = SeriesBuf::with_capacity(s.kind, budget.expected_samples);
                buf.push_exact(&f_regs, s.slot_start);
                buf
            })
            .collect();

        let transient_bufs: Vec<(usize, SeriesBuf)> = pub_states
            .iter()
            .enumerate()
            .filter(|(_, st)| coupled_names.contains(&st.name))
            .map(|(i, st)| {
                let mut buf = SeriesBuf::with_capacity(st.kind, budget.num_steps + 1);
                buf.push_exact(&f_regs, st.slot_start);
                (i, buf)
            })
            .collect();

        Self {
            f_regs,
            prev_state_slots: vec![0.0; state_slot_end],
            o_regs,
            scratch_env,
            prev_copy_pairs,
            pub_bufs,
            transient_bufs,
            diagnostics: Vec::new(),
            next_sample_idx: 1,
            final_recorded: budget.num_steps == 0,
            last_recorded_t: timing.from_s,
            actual_end_s: timing.from_s,
            steps_executed: 0,
        }
    }
}

pub(super) fn execute_block(
    program: &LoweredEvolveProgram,
    budget: BlockBudget,
    resolved_deps: &[ResolvedDep<'_>],
    coupled_names: &HashSet<String>,
) -> BlockExecResult {
    let pub_states: Vec<&StateSlotMeta> = program.states.iter().filter(|s| s.is_pub).collect();
    let mut scratch = StepScratch::new(program, budget, &pub_states, coupled_names);
    run_step_loop(program, budget.num_steps, resolved_deps, &pub_states, &mut scratch);

    let timing = program.timing;
    if !scratch.final_recorded {
        let t_reached = timing.from_s + scratch.steps_executed as f64 * timing.dt_s;
        if t_reached > scratch.last_recorded_t + 1e-9 {
            for (buf, st) in scratch.pub_bufs.iter_mut().zip(pub_states.iter()) {
                buf.push_exact(&scratch.f_regs, st.slot_start);
            }
            scratch.last_recorded_t = t_reached;
        }
        scratch.actual_end_s = scratch.last_recorded_t;
    }

    finalize_block_result(&pub_states, timing, scratch)
}

fn run_step_loop(
    program: &LoweredEvolveProgram,
    num_steps: usize,
    resolved_deps: &[ResolvedDep<'_>],
    pub_states: &[&StateSlotMeta],
    scratch: &mut StepScratch,
) {
    let timing = program.timing;
    let dt = timing.dt_s;
    let from_s = timing.from_s;

    let fast_compiled = match &program.step {
        EvolveStepProgram::Compiled(compiled) if scratch.o_regs.is_empty() => {
            compiled.init_f_consts(&mut scratch.f_regs);
            Some(compiled)
        },
        _ => None,
    };

    for k in 1..=num_steps {
        let step_idx = (k - 1) as f64;
        let elapsed_prev = step_idx * dt;
        let t_prev = from_s + elapsed_prev;
        let t_curr = from_s + k as f64 * dt;

        for st in &program.states {
            let end = st.slot_start + st.kind.arity();
            scratch.prev_state_slots[st.slot_start..end]
                .copy_from_slice(&scratch.f_regs[st.slot_start..end]);
        }
        if let Some(r) = program.slot_t {
            scratch.f_regs[r] = t_prev;
        }
        if let Some(r) = program.slot_elapsed {
            scratch.f_regs[r] = elapsed_prev;
        }
        if let Some(r) = program.slot_step {
            scratch.f_regs[r] = step_idx;
        }
        for &(src, dst) in &scratch.prev_copy_pairs {
            scratch.f_regs[dst] = scratch.prev_state_slots[src];
        }

        let fallback_error = if let Some(compiled) = fast_compiled {
            compiled.exec_slots_preinit(&mut scratch.f_regs);
            None
        } else {
            match &program.step {
                EvolveStepProgram::Compiled(compiled) => {
                    compiled.exec_full(&mut scratch.f_regs, &mut scratch.o_regs, &mut NoopHost);
                    None
                },
                EvolveStepProgram::Fallback { stmts, .. } => {
                    let env = scratch.scratch_env.as_mut().expect("fallback scratch_env missing");
                    exec_fallback_step(
                        stmts,
                        &program.states,
                        resolved_deps,
                        t_prev,
                        elapsed_prev,
                        dt,
                        step_idx,
                        &mut scratch.f_regs,
                        env,
                    )
                    .err()
                },
            }
        };
        scratch.steps_executed += 1;

        let early_stop = if fallback_error.is_none()
            && program.states.iter().all(|st| {
                scratch.f_regs[st.slot_start..st.slot_start + st.kind.arity()]
                    .iter()
                    .all(|v| v.is_finite())
            }) {
            None
        } else {
            check_step_early_stop(program, &scratch.f_regs, t_curr, fallback_error)
        };
        if let Some(diag) = early_stop {
            scratch.diagnostics.push(diag);
            for st in &program.states {
                let end = st.slot_start + st.kind.arity();
                scratch.f_regs[st.slot_start..end]
                    .copy_from_slice(&scratch.prev_state_slots[st.slot_start..end]);
            }
            if !scratch.final_recorded && t_prev > scratch.last_recorded_t + 1e-9 {
                for (buf, st) in scratch.pub_bufs.iter_mut().zip(pub_states.iter()) {
                    buf.push_exact(&scratch.prev_state_slots, st.slot_start);
                }
                scratch.last_recorded_t = t_prev;
            }
            scratch.actual_end_s = scratch.last_recorded_t;
            scratch.final_recorded = true;
            break;
        }

        for (pub_idx, buf) in &mut scratch.transient_bufs {
            buf.push_exact(&scratch.f_regs, pub_states[*pub_idx].slot_start);
        }

        record_step_samples(timing, t_prev, t_curr, pub_states, scratch);
    }
}

fn record_step_samples(
    timing: EvolveTiming,
    t_prev: f64,
    t_curr: f64,
    pub_states: &[&StateSlotMeta],
    scratch: &mut StepScratch,
) {
    let dt = timing.dt_s;
    while !scratch.final_recorded {
        let (t_target, is_final) = next_sample_target(
            timing.from_s,
            timing.end_s,
            timing.sample_rate_hz,
            scratch.next_sample_idx,
        );
        if t_curr + 1e-9 * dt >= t_target {
            let alpha = if (t_curr - t_target).abs() <= 1e-9 * dt {
                1.0
            } else {
                ((t_target - t_prev) / dt).clamp(0.0, 1.0)
            };
            for (buf, st) in scratch.pub_bufs.iter_mut().zip(pub_states.iter()) {
                buf.push_lerped(&scratch.prev_state_slots, &scratch.f_regs, st.slot_start, alpha);
            }
            scratch.last_recorded_t = t_target;
            scratch.next_sample_idx += 1;
            if is_final {
                scratch.final_recorded = true;
                scratch.actual_end_s = t_target;
            }
        } else {
            break;
        }
    }
}

fn check_step_early_stop(
    program: &LoweredEvolveProgram,
    f_regs: &[f64],
    t_curr: f64,
    fallback_error: Option<String>,
) -> Option<Diagnostic> {
    if let Some(err) = fallback_error {
        return Some(
            Diagnostic::warning(
                DiagnosticCode::ModifierRuntimeError,
                DiagnosticPhase::Build,
                format!(
                    "`evolve` fallback statement failed at t={t_curr:.4}s: {err}; stopping simulation early."
                ),
            )
            .with_ast_span(program.span),
        );
    }
    find_non_finite_state(&program.states, f_regs).map(|bad_state| {
        Diagnostic::warning(
            DiagnosticCode::ModifierRuntimeError,
            DiagnosticPhase::Build,
            format!(
                "`evolve` state `{bad_state}` diverged to a non-finite value at t={t_curr:.4}s; stopping simulation early."
            ),
        )
        .with_subject(bad_state)
        .with_ast_span(program.span)
    })
}

fn finalize_block_result(
    pub_states: &[&StateSlotMeta],
    timing: EvolveTiming,
    scratch: StepScratch,
) -> BlockExecResult {
    let baked_pub_series = pub_states
        .iter()
        .zip(scratch.pub_bufs)
        .map(|(st, buf)| {
            (
                st.name.clone(),
                BakedSeries {
                    start_s: timing.from_s,
                    end_s: scratch.actual_end_s,
                    sample_rate_hz: timing.sample_rate_hz,
                    data: buf.into_baked_data(),
                },
            )
        })
        .collect();

    let transient_end_s = timing.from_s + scratch.steps_executed as f64 * timing.dt_s;
    let transient_step_series = scratch
        .transient_bufs
        .into_iter()
        .map(|(pub_idx, buf)| {
            (
                pub_states[pub_idx].name.clone(),
                BakedSeries {
                    start_s: timing.from_s,
                    end_s: transient_end_s,
                    sample_rate_hz: 1.0 / timing.dt_s,
                    data: buf.into_baked_data(),
                },
            )
        })
        .collect();

    BlockExecResult {
        baked_pub_series,
        transient_step_series,
        diagnostics: scratch.diagnostics,
        steps_executed: scratch.steps_executed,
    }
}

#[inline]
fn next_sample_target(
    from_s: f64,
    end_s: f64,
    sample_rate_hz: f64,
    sample_idx: usize,
) -> (f64, bool) {
    let t_nom = from_s + (sample_idx as f64) / sample_rate_hz;
    if t_nom < end_s - 1e-9 / sample_rate_hz {
        (t_nom, false)
    } else {
        (end_s, true)
    }
}

#[inline]
fn find_non_finite_state<'a>(states: &'a [StateSlotMeta], slots: &[f64]) -> Option<&'a str> {
    for st in states {
        let arity = st.kind.arity();
        for offset in 0..arity {
            if !slots[st.slot_start + offset].is_finite() {
                return Some(st.name.as_str());
            }
        }
    }
    None
}
