//! Dual-rail VM execution and fix-your-timestep sampling for `evolve` blocks.

mod fallback;
mod step;
mod waves;

use std::collections::{HashMap, HashSet};

use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::Timeline;
use crate::timeline::types::VariableTrack;

use super::cache::{CachedBlockOutput, EvolveBakeCache, compute_block_hash};
use super::lower::{LoweredEvolveProgram, StateKind, lower_evolve_block};
use super::series::{BakedSeries, BakedTrackState};
use super::{EvolveBakeConfig, PendingEvolveBlock};

use step::execute_block;
use waves::{collect_coupled_pub_states, partition_dependency_waves};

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

    // Snapshot inferred scene playback duration once before any wave commits
    // baked tracks so Wave 1 does not feedback-shift Wave 2's inferred end time.
    let fallback_end_s = timeline.playback_duration_seconds();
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
                compute_block_hash(block, fallback_end_s, config, &coupled_names, &upstream_hashes)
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
            let Some(program) = lower_evolve_block(
                block,
                timeline,
                fallback_end_s,
                config,
                &transient_series,
                diagnostics,
            ) else {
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

pub(super) struct ResolvedDep<'a> {
    pub name: String,
    pub kind: StateKind,
    pub series: &'a BakedSeries,
    pub slot_start: usize,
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

pub(super) struct BlockExecResult {
    pub baked_pub_series: Vec<(String, BakedSeries)>,
    pub transient_step_series: Vec<(String, BakedSeries)>,
    pub diagnostics: Vec<Diagnostic>,
    pub steps_executed: usize,
}

#[derive(Clone, Copy)]
pub(super) struct BlockBudget {
    pub num_steps: usize,
    pub expected_samples: usize,
    pub estimated_bytes: usize,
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
