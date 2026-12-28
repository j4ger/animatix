//! Lowering pass for `evolve` blocks into unified static-typed [`CompiledProgram`]
//! step kernels (with hardened AST fallback for dynamic list/host statements).

mod context;
mod integrate;
mod modifiers;
mod preprocess;

use std::collections::{BTreeSet, HashMap};

use crate::ast::{Span, Stmt};
use crate::diagnostics::Diagnostic;
use crate::timeline::Timeline;
use crate::timeline::compiler::{HirTy, compile_evolve_step};
use crate::timeline::env::{Environment, Value};
use crate::timeline::vm::CompiledProgram;

use super::series::{BakedData, BakedSeries, BakedTrackState};
use super::{EvolveBakeConfig, PendingEvolveBlock};

use context::build_compile_context;
use integrate::desugar_integrate_blocks;
use modifiers::{extract_states, parse_evolve_modifiers};
use preprocess::{check_outer_var_mutations, collect_stmt_idents, preprocess_stmt};

/// Resolved timing parameters for a single `evolve` block.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EvolveTiming {
    pub dt_s: f64,
    pub from_s: f64,
    pub end_s: f64,
    pub sample_rate_hz: f64,
}

/// Supported pure-state value types in `evolve`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateKind {
    Number,
    Vec2,
    Vec3,
    Bool,
}

impl StateKind {
    pub(crate) fn arity(self) -> usize {
        match self {
            Self::Number | Self::Bool => 1,
            Self::Vec2 => 2,
            Self::Vec3 => 3,
        }
    }

    pub(crate) fn hir_ty(self) -> HirTy {
        match self {
            Self::Number => HirTy::Scalar,
            Self::Vec2 => HirTy::Vec2,
            Self::Vec3 => HirTy::Vec3,
            Self::Bool => HirTy::Bool,
        }
    }

    pub(crate) fn bytes_per_sample(self) -> usize {
        match self {
            Self::Number => std::mem::size_of::<f64>(),
            Self::Vec2 => std::mem::size_of::<[f64; 2]>(),
            Self::Vec3 => std::mem::size_of::<[f64; 3]>(),
            Self::Bool => std::mem::size_of::<u8>(),
        }
    }

    pub(crate) fn from_baked_data(data: &BakedData) -> Self {
        match data {
            BakedData::Number(_) => Self::Number,
            BakedData::Vec2(_) => Self::Vec2,
            BakedData::Vec3(_) => Self::Vec3,
            BakedData::Bool(_) => Self::Bool,
        }
    }

    pub(crate) fn from_value(val: &Value) -> Option<(Self, [f64; 3])> {
        match val {
            Value::Num(n) => Some((Self::Number, [*n, 0.0, 0.0])),
            Value::Vec2([x, y]) => Some((Self::Vec2, [*x, *y, 0.0])),
            Value::Vec3([x, y, z]) => Some((Self::Vec3, [*x, *y, *z])),
            Value::Bool(b) => Some((Self::Bool, [if *b { 1.0 } else { 0.0 }, 0.0, 0.0])),
            _ => None,
        }
    }

    pub(crate) fn read_value(self, slots: &[f64], slot_start: usize) -> Value {
        match self {
            Self::Number => Value::Num(slots[slot_start]),
            Self::Vec2 => Value::Vec2([slots[slot_start], slots[slot_start + 1]]),
            Self::Vec3 => Value::Vec3([
                slots[slot_start],
                slots[slot_start + 1],
                slots[slot_start + 2],
            ]),
            Self::Bool => Value::Bool(slots[slot_start] != 0.0),
        }
    }

    pub(crate) fn write_value(self, slots: &mut [f64], slot_start: usize, val: &Value) -> bool {
        match (self, val) {
            (Self::Number, Value::Num(n)) => {
                slots[slot_start] = *n;
                true
            },
            (Self::Vec2, Value::Vec2([x, y])) => {
                slots[slot_start] = *x;
                slots[slot_start + 1] = *y;
                true
            },
            (Self::Vec3, Value::Vec3([x, y, z])) => {
                slots[slot_start] = *x;
                slots[slot_start + 1] = *y;
                slots[slot_start + 2] = *z;
                true
            },
            (Self::Bool, Value::Bool(b)) => {
                slots[slot_start] = if *b { 1.0 } else { 0.0 };
                true
            },
            _ => false,
        }
    }
}

/// Slot metadata for one `state` / `pub state` variable.
#[derive(Debug, Clone)]
pub(crate) struct StateSlotMeta {
    pub name: String,
    pub is_pub: bool,
    pub kind: StateKind,
    pub init_vals: [f64; 3],
    pub slot_start: usize,
    pub prev_slot_start: Option<usize>,
}

/// Read-only dependency on an upstream `evolve` block's `pub state` (used by fallback path).
#[derive(Debug, Clone)]
pub(crate) struct UpstreamDep {
    pub name: String,
    pub kind: StateKind,
    pub slot_start: usize,
}

/// Compiled step kernel or hardened AST fallback for an `evolve` block.
pub(crate) enum EvolveStepProgram {
    Compiled(Box<CompiledProgram>),
    Fallback {
        stmts: Vec<Stmt>,
        initial_env: Box<Environment>,
    },
}

/// Fully lowered `evolve` block ready for constant-`dt` integration.
pub(crate) struct LoweredEvolveProgram {
    pub timing: EvolveTiming,
    pub span: Option<Span>,
    pub states: Vec<StateSlotMeta>,
    pub upstream_deps: Vec<UpstreamDep>,
    pub slot_t: Option<usize>,
    pub slot_elapsed: Option<usize>,
    pub slot_dt: Option<usize>,
    pub slot_step: Option<usize>,
    pub f_reg_count: usize,
    pub step: EvolveStepProgram,
    #[cfg(test)]
    pub has_fallback: bool,
}

/// Lower a [`PendingEvolveBlock`] into a [`LoweredEvolveProgram`].
/// Returns `None` if fatal modifier or state-declaration errors prevent execution.
pub(crate) fn lower_evolve_block(
    block: &PendingEvolveBlock,
    timeline: &Timeline,
    fallback_end_s: f64,
    config: &EvolveBakeConfig,
    transient_series: &HashMap<String, BakedSeries>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<LoweredEvolveProgram> {
    let timing = parse_evolve_modifiers(block, fallback_end_s, config, diagnostics)?;

    let mut init_env = block.initial_env.clone();
    init_env.set("t", Value::Num(timing.from_s));
    init_env.set("elapsed", Value::Num(0.0));
    init_env.set("dt", Value::Num(timing.dt_s));
    init_env.set("step", Value::Num(0.0));
    for (name, track) in timeline.variable_tracks.iter() {
        if let Some(BakedTrackState::Baked(series)) = &track.baked {
            init_env.set(name, series.evaluate(timing.from_s));
        }
    }
    for (name, series) in transient_series {
        init_env.set(name, series.evaluate(timing.from_s));
    }

    let (mut states, state_index, step_start_idx) =
        extract_states(&block.body, &mut init_env, block.span, diagnostics)?;

    let raw_step_stmts = &block.body[step_start_idx..];
    check_outer_var_mutations(raw_step_stmts, &state_index, diagnostics);
    let expanded_step_stmts = desugar_integrate_blocks(raw_step_stmts, &states, &state_index);

    let mut prev_refs: BTreeSet<String> = BTreeSet::new();
    let preprocessed: Vec<Stmt> = expanded_step_stmts
        .iter()
        .map(|s| preprocess_stmt(s, &states, &state_index, &mut prev_refs))
        .collect();

    let ctx = build_compile_context(
        &preprocessed,
        &states,
        &state_index,
        &prev_refs,
        &block.initial_env,
        timeline,
        transient_series,
    );

    let state_specs: Vec<(&str, HirTy)> =
        states.iter().map(|s| (s.name.as_str(), s.kind.hir_ty())).collect();

    if let Ok(compiled) = compile_evolve_step(&state_specs, &preprocessed, &ctx)
        && compiled.host_reads.is_empty()
        && compiled.host_writes.is_empty()
        && compiled.host_calls.is_empty()
    {
        for st in &mut states {
            st.slot_start = compiled
                .state_slot(&st.name)
                .expect("compiled evolve program missing state slot")
                .reg as usize;
            let prev_key = format!("__prev${}", st.name);
            st.prev_slot_start = compiled.param_slot(&prev_key).map(|s| s.reg as usize);
        }
        let slot_t = compiled.param_slot("t").map(|s| s.reg as usize);
        let slot_elapsed = compiled.param_slot("elapsed").map(|s| s.reg as usize);
        let slot_dt = compiled.param_slot("dt").map(|s| s.reg as usize);
        let slot_step = compiled.param_slot("step").map(|s| s.reg as usize);
        let f_reg_count = compiled.f_reg_count as usize;

        return Some(LoweredEvolveProgram {
            timing,
            span: block.span,
            states,
            upstream_deps: Vec::new(),
            slot_t,
            slot_elapsed,
            slot_dt,
            slot_step,
            f_reg_count,
            step: EvolveStepProgram::Compiled(Box::new(compiled)),
            #[cfg(test)]
            has_fallback: false,
        });
    }

    Some(build_fallback_program(
        timing,
        block.span,
        states,
        &state_index,
        &prev_refs,
        preprocessed,
        init_env,
        timeline,
        transient_series,
    ))
}

#[allow(clippy::too_many_arguments)]
fn build_fallback_program(
    timing: EvolveTiming,
    span: Option<Span>,
    mut states: Vec<StateSlotMeta>,
    state_index: &HashMap<String, usize>,
    prev_refs: &BTreeSet<String>,
    stmts: Vec<Stmt>,
    initial_env: Environment,
    timeline: &Timeline,
    transient_series: &HashMap<String, BakedSeries>,
) -> LoweredEvolveProgram {
    let mut next_slot = 0usize;
    for st in &mut states {
        st.slot_start = next_slot;
        next_slot += st.kind.arity();
    }
    for name in prev_refs {
        if let Some(&idx) = state_index.get(name) {
            states[idx].prev_slot_start = Some(next_slot);
            next_slot += states[idx].kind.arity();
        }
    }

    let mut refs = BTreeSet::new();
    for s in &stmts {
        collect_stmt_idents(s, &mut refs);
    }
    let mut upstream_deps = Vec::new();
    for name in refs {
        if state_index.contains_key(&name)
            || animatix_core::builtins::EVOLVE_STEP_PARAMS.contains(&name.as_str())
            || name.starts_with("__prev$")
        {
            continue;
        }
        let series = transient_series.get(&name).or_else(|| {
            timeline.variable_tracks.get(&name).and_then(|t| match &t.baked {
                Some(BakedTrackState::Baked(s)) => Some(s),
                _ => None,
            })
        });
        if let Some(series) = series {
            let kind = StateKind::from_baked_data(&series.data);
            upstream_deps.push(UpstreamDep {
                name,
                kind,
                slot_start: next_slot,
            });
            next_slot += kind.arity();
        }
    }

    LoweredEvolveProgram {
        timing,
        span,
        states,
        upstream_deps,
        slot_t: None,
        slot_elapsed: None,
        slot_dt: None,
        slot_step: None,
        f_reg_count: next_slot,
        step: EvolveStepProgram::Fallback {
            stmts,
            initial_env: Box::new(initial_env),
        },
        #[cfg(test)]
        has_fallback: true,
    }
}
