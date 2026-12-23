//! Dual-rail VM execution and fix-your-timestep sampling for `evolve` blocks.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ast::{AssignOp, Expr, Stmt, TargetSegment};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::Timeline;
use crate::timeline::env::{Environment, Value};
use crate::timeline::types::VariableTrack;
use crate::timeline::utils;
use crate::timeline::vm::{NoopHost, ObjVal};

use super::cache::{CachedBlockOutput, EvolveBakeCache, compute_block_hash};
use super::lower::{
    EvolveStepProgram, LoweredEvolveProgram, StateKind, StateSlotMeta, lower_evolve_block,
};
use super::series::{BakedData, BakedSeries, BakedTrackState};
use super::{EvolveBakeConfig, PendingEvolveBlock};

/// Summary statistics from baking all `evolve` blocks in a scene.
#[derive(Debug, Clone, Default)]
pub struct EvolveBakeOutcome {
    /// Number of `evolve` blocks successfully lowered and baked (including cache hits).
    pub blocks_baked: usize,
    /// Number of `evolve` blocks satisfied directly from [`EvolveBakeCache`].
    pub cache_hits: usize,
    /// Total integration steps accounted across all blocks.
    pub total_steps: usize,
    /// Total backing memory (bytes) across all baked series.
    pub total_memory_bytes: usize,
}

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

enum WavePlan {
    Cached {
        block_idx: usize,
        block_hash: u128,
        output: CachedBlockOutput,
    },
    Executed {
        block_idx: usize,
        block_hash: Option<u128>,
        exec_idx: usize,
        had_lowering_diags: bool,
    },
}

/// Bake all deferred `evolve` blocks in declaration order, upgrading their
/// `pub state` tracks in `timeline.variable_tracks` from `Pending` to `Baked`.
///
/// Independent blocks within the same dependency wave execute in parallel on
/// native targets while preserving deterministic budgets, diagnostics, and
/// declaration-order commits.
pub(crate) fn bake_evolve_blocks(
    blocks: &[PendingEvolveBlock],
    timeline: &mut Timeline,
    config: &EvolveBakeConfig,
    cache: Option<&EvolveBakeCache>,
    diagnostics: &mut Vec<Diagnostic>,
) -> EvolveBakeOutcome {
    let mut outcome = EvolveBakeOutcome::default();
    if blocks.is_empty() {
        return outcome;
    }

    let coupled_names = collect_coupled_pub_states(blocks);
    let waves = partition_dependency_waves(blocks);
    let mut transient_series: HashMap<String, BakedSeries> = HashMap::new();
    let mut upstream_hashes: HashMap<String, Option<u128>> = HashMap::new();

    for wave in waves {
        let mut wave_plan: Vec<WavePlan> = Vec::with_capacity(wave.len());
        let mut prepared: Vec<(LoweredEvolveProgram, BlockBudget)> = Vec::new();
        let mut reserved_steps = outcome.total_steps;
        let mut reserved_bytes = outcome.total_memory_bytes;

        for block_idx in wave {
            let block = &blocks[block_idx];
            let block_hash = cache.and_then(|_| {
                compute_block_hash(block, timeline, config, &coupled_names, &upstream_hashes)
            });

            if let (Some(bake_cache), Some(hash)) = (cache, block_hash)
                && let Some(cached) = bake_cache.get(hash)
                && reserved_steps.saturating_add(cached.steps_executed) <= config.scene_step_cap
                && reserved_bytes.saturating_add(cached.pub_memory_bytes)
                    <= config.scene_memory_cap_bytes
            {
                reserved_steps = reserved_steps.saturating_add(cached.steps_executed);
                reserved_bytes = reserved_bytes.saturating_add(cached.pub_memory_bytes);
                wave_plan.push(WavePlan::Cached {
                    block_idx,
                    block_hash: hash,
                    output: cached,
                });
                continue;
            }

            let diag_count_before = diagnostics.len();
            let Some(program) =
                lower_evolve_block(block, timeline, config, &transient_series, diagnostics)
            else {
                record_upstream_hashes(block, &[], None, &mut upstream_hashes);
                continue;
            };
            let budget =
                resolve_block_budget(&program, config, reserved_steps, reserved_bytes, diagnostics);
            let had_lowering_diags = diagnostics.len() > diag_count_before;
            reserved_steps = reserved_steps.saturating_add(budget.num_steps);
            reserved_bytes = reserved_bytes.saturating_add(budget.estimated_bytes);
            let exec_idx = prepared.len();
            prepared.push((program, budget));
            wave_plan.push(WavePlan::Executed {
                block_idx,
                block_hash,
                exec_idx,
                had_lowering_diags,
            });
        }

        let mut wave_results: Vec<Option<BlockExecResult>> = if prepared.is_empty() {
            Vec::new()
        } else {
            execute_wave(prepared, timeline, &transient_series, &coupled_names)
                .into_iter()
                .map(Some)
                .collect()
        };

        for item in wave_plan {
            match item {
                WavePlan::Cached {
                    block_idx,
                    block_hash,
                    output,
                } => {
                    outcome.total_steps += output.steps_executed;
                    outcome.cache_hits += 1;
                    record_upstream_hashes(
                        &blocks[block_idx],
                        &output.baked_pub_series,
                        Some(block_hash),
                        &mut upstream_hashes,
                    );
                    commit_block_series(
                        output.baked_pub_series,
                        output.transient_step_series,
                        timeline,
                        &mut transient_series,
                        &mut outcome,
                    );
                },
                WavePlan::Executed {
                    block_idx,
                    block_hash,
                    exec_idx,
                    had_lowering_diags,
                } => {
                    let block_result =
                        wave_results[exec_idx].take().expect("wave execution result missing");
                    let had_exec_diags = !block_result.diagnostics.is_empty();
                    let pub_memory_bytes: usize =
                        block_result.baked_pub_series.iter().map(|(_, s)| s.memory_bytes()).sum();
                    outcome.total_steps += block_result.steps_executed;
                    diagnostics.extend(block_result.diagnostics);

                    let cacheable_hash = if had_lowering_diags || had_exec_diags {
                        None
                    } else {
                        block_hash
                    };
                    if let (Some(bake_cache), Some(hash)) = (cache, cacheable_hash) {
                        bake_cache.insert(
                            hash,
                            CachedBlockOutput {
                                baked_pub_series: block_result.baked_pub_series.clone(),
                                transient_step_series: block_result.transient_step_series.clone(),
                                steps_executed: block_result.steps_executed,
                                pub_memory_bytes,
                            },
                        );
                    }
                    record_upstream_hashes(
                        &blocks[block_idx],
                        &block_result.baked_pub_series,
                        cacheable_hash,
                        &mut upstream_hashes,
                    );
                    commit_block_series(
                        block_result.baked_pub_series,
                        block_result.transient_step_series,
                        timeline,
                        &mut transient_series,
                        &mut outcome,
                    );
                },
            }
        }
    }

    outcome
}

fn record_upstream_hashes(
    block: &PendingEvolveBlock,
    baked_pub_series: &[(String, BakedSeries)],
    hash: Option<u128>,
    upstream_hashes: &mut HashMap<String, Option<u128>>,
) {
    for name in &block.pub_state_names {
        upstream_hashes.insert(name.clone(), hash);
    }
    for (name, _) in baked_pub_series {
        upstream_hashes.insert(name.clone(), hash);
    }
}

fn commit_block_series(
    baked_pub_series: Vec<(String, BakedSeries)>,
    transient_step_series: Vec<(String, BakedSeries)>,
    timeline: &mut Timeline,
    transient_series: &mut HashMap<String, BakedSeries>,
    outcome: &mut EvolveBakeOutcome,
) {
    for (name, series) in baked_pub_series {
        outcome.total_memory_bytes += series.memory_bytes();
        timeline.has_evolve_tracks = true;
        if let Some(track) = std::sync::Arc::make_mut(&mut timeline.variable_tracks).get_mut(&name)
        {
            track.upgrade_to_baked(series);
        } else {
            let mut track = VariableTrack::default();
            track.upgrade_to_baked(series);
            std::sync::Arc::make_mut(&mut timeline.variable_tracks).insert(name, track);
        }
    }

    for (name, series) in transient_step_series {
        transient_series.insert(name, series);
    }

    outcome.blocks_baked += 1;
}

struct ResolvedDep<'a> {
    name: String,
    kind: StateKind,
    series: &'a BakedSeries,
    slot_start: usize,
}

fn resolve_program_deps<'a>(
    program: &LoweredEvolveProgram,
    timeline: &'a Timeline,
    transient_series: &'a HashMap<String, BakedSeries>,
) -> Vec<ResolvedDep<'a>> {
    program
        .upstream_deps
        .iter()
        .filter_map(|dep| {
            let series = transient_series.get(&dep.name).or_else(|| {
                timeline.variable_tracks.get(&dep.name).and_then(|t| match &t.baked {
                    Some(BakedTrackState::Baked(s)) => Some(s),
                    _ => None,
                })
            })?;
            Some(ResolvedDep {
                name: dep.name.clone(),
                kind: dep.kind,
                series,
                slot_start: dep.slot_start,
            })
        })
        .collect()
}

fn execute_wave(
    prepared: Vec<(LoweredEvolveProgram, BlockBudget)>,
    timeline: &Timeline,
    transient_series: &HashMap<String, BakedSeries>,
    coupled_names: &HashSet<String>,
) -> Vec<BlockExecResult> {
    let resolved_per_block: Vec<Vec<ResolvedDep<'_>>> = prepared
        .iter()
        .map(|(program, _)| resolve_program_deps(program, timeline, transient_series))
        .collect();

    #[cfg(not(target_arch = "wasm32"))]
    {
        let total_wave_steps: usize = prepared.iter().map(|(_, b)| b.num_steps).sum();
        if prepared.len() > 1 && total_wave_steps >= 4_000 {
            return std::thread::scope(|scope| {
                let handles: Vec<_> = prepared
                    .into_iter()
                    .zip(resolved_per_block.iter())
                    .map(|((program, budget), deps)| {
                        scope.spawn(move || execute_block(&program, budget, deps, coupled_names))
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("evolve worker thread panicked"))
                    .collect()
            });
        }
    }

    prepared
        .into_iter()
        .zip(resolved_per_block.iter())
        .map(|((program, budget), deps)| execute_block(&program, budget, deps, coupled_names))
        .collect()
}

struct BlockExecResult {
    baked_pub_series: Vec<(String, BakedSeries)>,
    transient_step_series: Vec<(String, BakedSeries)>,
    diagnostics: Vec<Diagnostic>,
    steps_executed: usize,
}

#[derive(Clone, Copy)]
struct BlockBudget {
    num_steps: usize,
    expected_samples: usize,
    estimated_bytes: usize,
}

fn resolve_block_budget(
    program: &LoweredEvolveProgram,
    config: &EvolveBakeConfig,
    accumulated_steps: usize,
    accumulated_bytes: usize,
    diagnostics: &mut Vec<Diagnostic>,
) -> BlockBudget {
    let timing = program.timing;
    let duration_s = (timing.end_s - timing.from_s).max(0.0);
    let mut num_steps = if duration_s <= 0.0 {
        0
    } else {
        (duration_s / timing.dt_s - 1e-9).ceil().max(0.0) as usize
    };

    if num_steps > config.per_block_step_cap {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::ModifierRuntimeError,
                DiagnosticPhase::Build,
                format!(
                    "`evolve` block requires {num_steps} steps, exceeding per-block cap of {}; truncating simulation.",
                    config.per_block_step_cap
                ),
            )
            .with_ast_span(program.span),
        );
        num_steps = config.per_block_step_cap;
    }

    let remaining_scene_steps = config.scene_step_cap.saturating_sub(accumulated_steps);
    if num_steps > remaining_scene_steps {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::ModifierRuntimeError,
                DiagnosticPhase::Build,
                format!(
                    "`evolve` scene step budget ({}) exhausted; clamping block to {remaining_scene_steps} steps.",
                    config.scene_step_cap
                ),
            )
            .with_ast_span(program.span),
        );
        num_steps = remaining_scene_steps;
    }

    let expected_samples = if num_steps == 0 || duration_s <= 0.0 {
        1
    } else {
        ((duration_s * timing.sample_rate_hz - 1e-9).ceil().max(0.0) as usize).saturating_add(1)
    };
    let bytes_per_sample: usize = program
        .states
        .iter()
        .filter(|s| s.is_pub)
        .map(|s| s.kind.bytes_per_sample())
        .sum();
    let estimated_bytes = expected_samples.saturating_mul(bytes_per_sample);

    if accumulated_bytes.saturating_add(estimated_bytes) > config.scene_memory_cap_bytes {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::ModifierRuntimeError,
                DiagnosticPhase::Build,
                format!(
                    "`evolve` baked series would exceed scene memory cap ({} bytes); emitting initial sample only.",
                    config.scene_memory_cap_bytes
                ),
            )
            .with_ast_span(program.span),
        );
        num_steps = 0;
    }

    BlockBudget {
        num_steps,
        expected_samples,
        estimated_bytes: if num_steps == 0 {
            bytes_per_sample
        } else {
            estimated_bytes
        },
    }
}

fn execute_block(
    program: &LoweredEvolveProgram,
    budget: BlockBudget,
    resolved_deps: &[ResolvedDep<'_>],
    coupled_names: &HashSet<String>,
) -> BlockExecResult {
    let timing = program.timing;
    let dt = timing.dt_s;
    let from_s = timing.from_s;
    let sample_rate_hz = timing.sample_rate_hz;
    let pub_states: Vec<&StateSlotMeta> = program.states.iter().filter(|s| s.is_pub).collect();
    let BlockBudget {
        num_steps,
        expected_samples,
        ..
    } = budget;

    let mut f_regs = vec![0.0; program.f_reg_count];
    for st in &program.states {
        let arity = st.kind.arity();
        f_regs[st.slot_start..st.slot_start + arity].copy_from_slice(&st.init_vals[..arity]);
    }
    if let Some(dt_reg) = program.slot_dt {
        f_regs[dt_reg] = dt;
    }

    let state_slot_end =
        program.states.iter().map(|s| s.slot_start + s.kind.arity()).max().unwrap_or(0);
    let mut prev_state_slots = vec![0.0; state_slot_end];

    let mut o_regs = match &program.step {
        EvolveStepProgram::Compiled(c) if c.o_reg_count > 0 => {
            vec![ObjVal::Empty; c.o_reg_count as usize]
        },
        _ => Vec::new(),
    };
    let mut scratch_env = match &program.step {
        EvolveStepProgram::Fallback { initial_env, .. } => Some((**initial_env).clone()),
        EvolveStepProgram::Compiled(_) => None,
    };

    let prev_copy_pairs: Vec<(usize, usize)> = program
        .states
        .iter()
        .filter_map(|st| st.prev_slot_start.map(|p| (st, p)))
        .flat_map(|(st, p)| (0..st.kind.arity()).map(move |o| (st.slot_start + o, p + o)))
        .collect();

    let mut pub_bufs: Vec<SeriesBuf> = pub_states
        .iter()
        .map(|s| {
            let mut buf = SeriesBuf::with_capacity(s.kind, expected_samples);
            buf.push_exact(&f_regs, s.slot_start);
            buf
        })
        .collect();

    let mut transient_bufs: Vec<(usize, SeriesBuf)> = pub_states
        .iter()
        .enumerate()
        .filter(|(_, st)| coupled_names.contains(&st.name))
        .map(|(i, st)| {
            let mut buf = SeriesBuf::with_capacity(st.kind, num_steps + 1);
            buf.push_exact(&f_regs, st.slot_start);
            (i, buf)
        })
        .collect();

    let mut diagnostics = Vec::new();
    let mut next_sample_idx: usize = 1;
    let mut final_recorded = num_steps == 0;
    let mut last_recorded_t = from_s;
    let mut actual_end_s = from_s;
    let mut steps_executed: usize = 0;

    let fast_compiled = match &program.step {
        EvolveStepProgram::Compiled(compiled) if o_regs.is_empty() => {
            compiled.init_f_consts(&mut f_regs);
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
            prev_state_slots[st.slot_start..end].copy_from_slice(&f_regs[st.slot_start..end]);
        }
        if let Some(r) = program.slot_t {
            f_regs[r] = t_prev;
        }
        if let Some(r) = program.slot_elapsed {
            f_regs[r] = elapsed_prev;
        }
        if let Some(r) = program.slot_step {
            f_regs[r] = step_idx;
        }
        for &(src, dst) in &prev_copy_pairs {
            f_regs[dst] = prev_state_slots[src];
        }

        let fallback_error = if let Some(compiled) = fast_compiled {
            compiled.exec_slots_preinit(&mut f_regs);
            None
        } else {
            match &program.step {
                EvolveStepProgram::Compiled(compiled) => {
                    compiled.exec_full(&mut f_regs, &mut o_regs, &mut NoopHost);
                    None
                },
                EvolveStepProgram::Fallback { stmts, .. } => {
                    let env = scratch_env.as_mut().expect("fallback scratch_env missing");
                    exec_fallback_step(
                        stmts,
                        &program.states,
                        resolved_deps,
                        t_prev,
                        elapsed_prev,
                        dt,
                        step_idx,
                        &mut f_regs,
                        env,
                    )
                    .err()
                },
            }
        };
        steps_executed += 1;

        let early_stop = if fallback_error.is_none()
            && program.states.iter().all(|st| {
                f_regs[st.slot_start..st.slot_start + st.kind.arity()]
                    .iter()
                    .all(|v| v.is_finite())
            }) {
            None
        } else {
            check_step_early_stop(program, &f_regs, t_curr, fallback_error)
        };
        if let Some(diag) = early_stop {
            diagnostics.push(diag);
            for st in &program.states {
                let end = st.slot_start + st.kind.arity();
                f_regs[st.slot_start..end].copy_from_slice(&prev_state_slots[st.slot_start..end]);
            }
            if !final_recorded && t_prev > last_recorded_t + 1e-9 {
                for (buf, st) in pub_bufs.iter_mut().zip(pub_states.iter()) {
                    buf.push_exact(&prev_state_slots, st.slot_start);
                }
                last_recorded_t = t_prev;
            }
            actual_end_s = last_recorded_t;
            final_recorded = true;
            break;
        }

        for (pub_idx, buf) in &mut transient_bufs {
            buf.push_exact(&f_regs, pub_states[*pub_idx].slot_start);
        }

        record_step_samples(
            timing,
            t_prev,
            t_curr,
            &prev_state_slots,
            &f_regs,
            &pub_states,
            &mut pub_bufs,
            &mut next_sample_idx,
            &mut final_recorded,
            &mut last_recorded_t,
            &mut actual_end_s,
        );
    }

    if !final_recorded {
        let t_reached = from_s + steps_executed as f64 * dt;
        if t_reached > last_recorded_t + 1e-9 {
            for (buf, st) in pub_bufs.iter_mut().zip(pub_states.iter()) {
                buf.push_exact(&f_regs, st.slot_start);
            }
            last_recorded_t = t_reached;
        }
        actual_end_s = last_recorded_t;
    }

    finalize_block_result(
        &pub_states,
        pub_bufs,
        transient_bufs,
        from_s,
        actual_end_s,
        sample_rate_hz,
        dt,
        steps_executed,
        diagnostics,
    )
}

#[allow(clippy::too_many_arguments)]
fn record_step_samples(
    timing: super::lower::EvolveTiming,
    t_prev: f64,
    t_curr: f64,
    prev_state_slots: &[f64],
    f_regs: &[f64],
    pub_states: &[&StateSlotMeta],
    pub_bufs: &mut [SeriesBuf],
    next_sample_idx: &mut usize,
    final_recorded: &mut bool,
    last_recorded_t: &mut f64,
    actual_end_s: &mut f64,
) {
    let dt = timing.dt_s;
    while !*final_recorded {
        let (t_target, is_final) = next_sample_target(
            timing.from_s,
            timing.end_s,
            timing.sample_rate_hz,
            *next_sample_idx,
        );
        if t_curr + 1e-9 * dt >= t_target {
            let alpha = if (t_curr - t_target).abs() <= 1e-9 * dt {
                1.0
            } else {
                ((t_target - t_prev) / dt).clamp(0.0, 1.0)
            };
            for (buf, st) in pub_bufs.iter_mut().zip(pub_states.iter()) {
                buf.push_lerped(prev_state_slots, f_regs, st.slot_start, alpha);
            }
            *last_recorded_t = t_target;
            *next_sample_idx += 1;
            if is_final {
                *final_recorded = true;
                *actual_end_s = t_target;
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

#[allow(clippy::too_many_arguments)]
fn finalize_block_result(
    pub_states: &[&StateSlotMeta],
    pub_bufs: Vec<SeriesBuf>,
    transient_bufs: Vec<(usize, SeriesBuf)>,
    from_s: f64,
    actual_end_s: f64,
    sample_rate_hz: f64,
    dt: f64,
    steps_executed: usize,
    diagnostics: Vec<Diagnostic>,
) -> BlockExecResult {
    let baked_pub_series = pub_states
        .iter()
        .zip(pub_bufs)
        .map(|(st, buf)| {
            (
                st.name.clone(),
                BakedSeries {
                    start_s: from_s,
                    end_s: actual_end_s,
                    sample_rate_hz,
                    data: buf.into_baked_data(),
                },
            )
        })
        .collect();

    let transient_end_s = from_s + steps_executed as f64 * dt;
    let transient_step_series = transient_bufs
        .into_iter()
        .map(|(pub_idx, buf)| {
            (
                pub_states[pub_idx].name.clone(),
                BakedSeries {
                    start_s: from_s,
                    end_s: transient_end_s,
                    sample_rate_hz: 1.0 / dt,
                    data: buf.into_baked_data(),
                },
            )
        })
        .collect();

    BlockExecResult {
        baked_pub_series,
        transient_step_series,
        diagnostics,
        steps_executed,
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

#[allow(clippy::too_many_arguments)]
fn exec_fallback_step(
    stmts: &[Stmt],
    states: &[StateSlotMeta],
    deps: &[ResolvedDep<'_>],
    t_prev: f64,
    elapsed_prev: f64,
    dt: f64,
    step_idx: f64,
    slots: &mut [f64],
    env: &mut Environment,
) -> Result<(), String> {
    env.set("t", Value::Num(t_prev));
    env.set("elapsed", Value::Num(elapsed_prev));
    env.set("dt", Value::Num(dt));
    env.set("step", Value::Num(step_idx));

    for st in states {
        env.set(&st.name, st.kind.read_value(slots, st.slot_start));
        if let Some(prev_start) = st.prev_slot_start {
            env.set(&format!("__prev${}", st.name), st.kind.read_value(slots, prev_start));
        }
    }
    for dep in deps {
        dep.series.evaluate_into_slots(t_prev, slots, dep.slot_start);
        env.set(&dep.name, dep.kind.read_value(slots, dep.slot_start));
    }

    for stmt in stmts {
        eval_fallback_stmt_tree(stmt, env)?;
    }

    for st in states {
        if let Some(val) = env.get_path(&st.name) {
            st.kind.write_value(slots, st.slot_start, &val);
        }
    }
    Ok(())
}

fn eval_fallback_stmt_tree(stmt: &Stmt, env: &mut Environment) -> Result<(), String> {
    match stmt {
        Stmt::LetDecl { name, value, .. } => {
            let val = utils::evaluate_expr(value, env).map_err(|e| e.to_string())?;
            env.set(name, val);
            Ok(())
        },
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            ..
        } => {
            let rhs = utils::evaluate_expr(value, env).map_err(|e| e.to_string())?;
            if target.is_empty() {
                let next = if *op == AssignOp::Set {
                    Some(rhs)
                } else {
                    env.get_path(property).and_then(|lhs| apply_compound_value(&lhs, *op, &rhs))
                };
                if let Some(v) = next {
                    env.set(property, v);
                }
            } else if target.len() == 1
                && let TargetSegment::Static(var_name) = &target[0]
                && let (Some(cur), Value::Num(rhs_num)) = (env.get_path(var_name), rhs)
            {
                let updated = update_vec_component(cur, property, *op, rhs_num);
                if let Some(v) = updated {
                    env.set(var_name, v);
                }
            }
            Ok(())
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            let truthy =
                utils::evaluate_expr(condition, env).map_err(|e| e.to_string())?.is_truthy();
            let branch = if truthy {
                Some(then_branch.as_slice())
            } else {
                else_branch.as_deref()
            };
            if let Some(stmts) = branch {
                for s in stmts {
                    eval_fallback_stmt_tree(s, env)?;
                }
            }
            Ok(())
        },
        Stmt::Block { body, .. } => {
            for s in body {
                eval_fallback_stmt_tree(s, env)?;
            }
            Ok(())
        },
        _ => Ok(()),
    }
}

fn apply_compound_value(lhs: &Value, op: AssignOp, rhs: &Value) -> Option<Value> {
    match (lhs, op, rhs) {
        (Value::Num(a), AssignOp::AddAssign, Value::Num(b)) => Some(Value::Num(a + b)),
        (Value::Num(a), AssignOp::SubAssign, Value::Num(b)) => Some(Value::Num(a - b)),
        (Value::Num(a), AssignOp::MulAssign, Value::Num(b)) => Some(Value::Num(a * b)),
        (Value::Vec2(a), AssignOp::AddAssign, Value::Vec2(b)) => {
            Some(Value::Vec2([a[0] + b[0], a[1] + b[1]]))
        },
        (Value::Vec2(a), AssignOp::SubAssign, Value::Vec2(b)) => {
            Some(Value::Vec2([a[0] - b[0], a[1] - b[1]]))
        },
        (Value::Vec2(a), AssignOp::MulAssign, Value::Num(s)) => {
            Some(Value::Vec2([a[0] * s, a[1] * s]))
        },
        (Value::Vec3(a), AssignOp::AddAssign, Value::Vec3(b)) => {
            Some(Value::Vec3([a[0] + b[0], a[1] + b[1], a[2] + b[2]]))
        },
        (Value::Vec3(a), AssignOp::SubAssign, Value::Vec3(b)) => {
            Some(Value::Vec3([a[0] - b[0], a[1] - b[1], a[2] - b[2]]))
        },
        (Value::Vec3(a), AssignOp::MulAssign, Value::Num(s)) => {
            Some(Value::Vec3([a[0] * s, a[1] * s, a[2] * s]))
        },
        _ => None,
    }
}

fn update_vec_component(val: Value, field: &str, op: AssignOp, rhs: f64) -> Option<Value> {
    let apply = |cur: f64| match op {
        AssignOp::Set => rhs,
        AssignOp::AddAssign => cur + rhs,
        AssignOp::SubAssign => cur - rhs,
        AssignOp::MulAssign => cur * rhs,
    };
    match (val, field) {
        (Value::Vec2([x, y]), "x") => Some(Value::Vec2([apply(x), y])),
        (Value::Vec2([x, y]), "y") => Some(Value::Vec2([x, apply(y)])),
        (Value::Vec3([x, y, z]), "x") => Some(Value::Vec3([apply(x), y, z])),
        (Value::Vec3([x, y, z]), "y") => Some(Value::Vec3([x, apply(y), z])),
        (Value::Vec3([x, y, z]), "z") => Some(Value::Vec3([x, y, apply(z)])),
        _ => None,
    }
}

/// Partition `blocks` into consecutive dependency waves where blocks inside a
/// wave do not depend on any `pub state` produced by an earlier block in the
/// same wave.
fn partition_dependency_waves(blocks: &[PendingEvolveBlock]) -> Vec<Vec<usize>> {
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
fn collect_coupled_pub_states(blocks: &[PendingEvolveBlock]) -> HashSet<String> {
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
        _ => {},
    }
}
