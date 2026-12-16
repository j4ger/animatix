//! Fast-slot VM execution and fix-your-timestep sampling for `evolve` blocks.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ast::{AssignOp, Expr, Stmt, TargetSegment};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::Timeline;
use crate::timeline::env::{Environment, Value};
use crate::timeline::types::VariableTrack;
use crate::timeline::utils;

use super::lower::{
    EvolveOp, LoweredEvolveProgram, StateKind, StateSlotMeta, SyncVar, lower_evolve_block,
};
use super::series::{BakedData, BakedSeries, BakedTrackState};
use super::{EvolveBakeConfig, PendingEvolveBlock};

/// Summary statistics from baking all `evolve` blocks in a scene.
#[derive(Debug, Clone, Default)]
pub struct EvolveBakeOutcome {
    /// Number of `evolve` blocks successfully lowered and baked.
    pub blocks_baked: usize,
    /// Total integration steps executed across all blocks.
    pub total_steps: usize,
    /// Total backing memory (bytes) allocated across all baked series.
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

    fn push_exact(&mut self, slots: &[f64], start: usize) {
        match self {
            Self::Number(v) => v.push(slots[start]),
            Self::Vec2(v) => v.push([slots[start], slots[start + 1]]),
            Self::Vec3(v) => v.push([slots[start], slots[start + 1], slots[start + 2]]),
            Self::Bool(v) => v.push(u8::from(slots[start] != 0.0)),
        }
    }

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

/// Bake all deferred `evolve` blocks in declaration order, upgrading their
/// `pub state` tracks in `timeline.variable_tracks` from `Pending` to `Baked`.
pub(crate) fn bake_evolve_blocks(
    blocks: &[PendingEvolveBlock],
    timeline: &mut Timeline,
    config: &EvolveBakeConfig,
    diagnostics: &mut Vec<Diagnostic>,
) -> EvolveBakeOutcome {
    let mut outcome = EvolveBakeOutcome::default();
    if blocks.is_empty() {
        return outcome;
    }

    let coupled_names = collect_coupled_pub_states(blocks);
    let mut transient_series: HashMap<String, BakedSeries> = HashMap::new();

    for block in blocks {
        let Some(program) =
            lower_evolve_block(block, timeline, config, &transient_series, diagnostics)
        else {
            continue;
        };

        let block_result = execute_block(
            &program,
            timeline,
            config,
            &transient_series,
            &coupled_names,
            &mut outcome,
            diagnostics,
        );

        for (name, series) in block_result.baked_pub_series {
            outcome.total_memory_bytes += series.memory_bytes();
            if let Some(track) = timeline.variable_tracks.get_mut(&name) {
                track.upgrade_to_baked(series);
            } else {
                let mut track = VariableTrack::default();
                track.upgrade_to_baked(series);
                timeline.variable_tracks.insert(name, track);
            }
        }

        for (name, series) in block_result.transient_step_series {
            transient_series.insert(name, series);
        }

        outcome.blocks_baked += 1;
    }

    outcome
}

struct BlockExecResult {
    baked_pub_series: Vec<(String, BakedSeries)>,
    transient_step_series: Vec<(String, BakedSeries)>,
}

struct BlockBudget {
    num_steps: usize,
    expected_samples: usize,
}

fn resolve_block_budget(
    program: &LoweredEvolveProgram,
    pub_states: &[&StateSlotMeta],
    config: &EvolveBakeConfig,
    outcome: &EvolveBakeOutcome,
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

    let remaining_scene_steps = config.scene_step_cap.saturating_sub(outcome.total_steps);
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
        (duration_s * timing.sample_rate_hz - 1e-9).ceil().max(0.0) as usize + 1
    };
    let bytes_per_sample: usize = pub_states.iter().map(|s| s.kind.bytes_per_sample()).sum();
    let estimated_bytes = expected_samples.saturating_mul(bytes_per_sample);

    if outcome.total_memory_bytes.saturating_add(estimated_bytes) > config.scene_memory_cap_bytes {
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
    }
}

fn execute_block(
    program: &LoweredEvolveProgram,
    timeline: &Timeline,
    config: &EvolveBakeConfig,
    transient_series: &HashMap<String, BakedSeries>,
    coupled_names: &HashSet<String>,
    outcome: &mut EvolveBakeOutcome,
    diagnostics: &mut Vec<Diagnostic>,
) -> BlockExecResult {
    let timing = program.timing;
    let dt = timing.dt_s;
    let from_s = timing.from_s;
    let end_s = timing.end_s;
    let sample_rate_hz = timing.sample_rate_hz;
    let pub_states: Vec<&StateSlotMeta> = program.states.iter().filter(|s| s.is_pub).collect();
    let BlockBudget {
        num_steps,
        expected_samples,
    } = resolve_block_budget(program, &pub_states, config, outcome, diagnostics);

    let mut slots = program.slot_init.clone();
    let mut prev_step_slots = slots.clone();
    let mut scratch_env = program.has_fallback.then(|| program.initial_env.clone());

    let mut pub_bufs: Vec<SeriesBuf> = pub_states
        .iter()
        .map(|s| {
            let mut buf = SeriesBuf::with_capacity(s.kind, expected_samples);
            buf.push_exact(&slots, s.slot_start);
            buf
        })
        .collect();

    let coupled_pub_indices: Vec<usize> = pub_states
        .iter()
        .enumerate()
        .filter_map(|(i, s)| coupled_names.contains(&s.name).then_some(i))
        .collect();
    let mut transient_bufs: Vec<(usize, SeriesBuf)> = coupled_pub_indices
        .iter()
        .map(|&pub_idx| {
            let st = pub_states[pub_idx];
            let mut buf = SeriesBuf::with_capacity(st.kind, num_steps + 1);
            buf.push_exact(&slots, st.slot_start);
            (pub_idx, buf)
        })
        .collect();

    let mut next_sample_idx: usize = 1;
    let mut final_recorded = num_steps == 0;
    let mut last_recorded_t = from_s;
    let mut actual_end_s = from_s;
    let mut steps_executed: usize = 0;

    for k in 1..=num_steps {
        let t_prev = from_s + (k - 1) as f64 * dt;
        let t_curr = from_s + k as f64 * dt;

        prev_step_slots.copy_from_slice(&slots);
        slots[program.slot_t] = t_prev;
        slots[program.slot_elapsed] = (k - 1) as f64 * dt;
        slots[program.slot_dt] = dt;

        // Selective `prev(x)` snapshotting.
        for st in &program.states {
            if let Some(prev_start) = st.prev_slot_start {
                let arity = st.kind.arity();
                for offset in 0..arity {
                    slots[prev_start + offset] = prev_step_slots[st.slot_start + offset];
                }
            }
        }

        // Sample upstream `evolve` dependencies at `t_prev`.
        for dep in &program.upstream_deps {
            let val = transient_series.get(&dep.name).map(|s| s.evaluate(t_prev)).or_else(|| {
                timeline.variable_tracks.get(&dep.name).and_then(|t| match &t.baked {
                    Some(BakedTrackState::Baked(s)) => Some(s.evaluate(t_prev)),
                    _ => None,
                })
            });
            if let Some(v) = val {
                dep.kind.write_value(&mut slots, dep.slot_start, &v);
            }
        }

        exec_ops(&program.ops, &mut slots, scratch_env.as_mut());
        steps_executed += 1;

        // Divergence guard: check all state slots for NaN / Inf.
        if let Some(bad_state) = find_non_finite_state(&program.states, &slots) {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::ModifierRuntimeError,
                    DiagnosticPhase::Build,
                    format!(
                        "`evolve` state `{bad_state}` diverged to a non-finite value at t={t_curr:.4}s; stopping simulation early."
                    ),
                )
                .with_subject(bad_state)
                .with_ast_span(program.span),
            );
            slots.copy_from_slice(&prev_step_slots);
            if !final_recorded && t_prev > last_recorded_t + 1e-9 {
                for (buf, st) in pub_bufs.iter_mut().zip(pub_states.iter()) {
                    buf.push_exact(&prev_step_slots, st.slot_start);
                }
                last_recorded_t = t_prev;
            }
            actual_end_s = last_recorded_t;
            final_recorded = true;
            break;
        }

        for (pub_idx, buf) in &mut transient_bufs {
            buf.push_exact(&slots, pub_states[*pub_idx].slot_start);
        }

        while !final_recorded {
            let (t_target, is_final) =
                next_sample_target(from_s, end_s, sample_rate_hz, next_sample_idx);
            if t_curr + 1e-9 * dt >= t_target {
                let alpha = if (t_curr - t_target).abs() <= 1e-9 * dt {
                    1.0
                } else {
                    ((t_target - t_prev) / dt).clamp(0.0, 1.0)
                };
                for (buf, st) in pub_bufs.iter_mut().zip(pub_states.iter()) {
                    buf.push_lerped(&prev_step_slots, &slots, st.slot_start, alpha);
                }
                last_recorded_t = t_target;
                next_sample_idx += 1;
                if is_final {
                    final_recorded = true;
                    actual_end_s = t_target;
                }
            } else {
                break;
            }
        }
    }

    if !final_recorded {
        let t_reached = from_s + steps_executed as f64 * dt;
        if t_reached > last_recorded_t + 1e-9 {
            for (buf, st) in pub_bufs.iter_mut().zip(pub_states.iter()) {
                buf.push_exact(&slots, st.slot_start);
            }
            last_recorded_t = t_reached;
        }
        actual_end_s = last_recorded_t;
    }

    outcome.total_steps += steps_executed;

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
    }
}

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

fn exec_ops(ops: &[EvolveOp], slots: &mut [f64], mut scratch_env: Option<&mut Environment>) {
    for op in ops {
        match op {
            EvolveOp::AssignScalar { dst, expr } => {
                slots[*dst] = expr.eval(0.0, slots);
            },
            EvolveOp::AssignVec2 { dst, exprs } => {
                let x = exprs[0].eval(0.0, slots);
                let y = exprs[1].eval(0.0, slots);
                slots[*dst] = x;
                slots[*dst + 1] = y;
            },
            EvolveOp::AssignVec3 { dst, exprs } => {
                let x = exprs[0].eval(0.0, slots);
                let y = exprs[1].eval(0.0, slots);
                let z = exprs[2].eval(0.0, slots);
                slots[*dst] = x;
                slots[*dst + 1] = y;
                slots[*dst + 2] = z;
            },
            EvolveOp::AssignBool { dst, expr } => {
                slots[*dst] = if expr.eval(0.0, slots) != 0.0 {
                    1.0
                } else {
                    0.0
                };
            },
            EvolveOp::Branch {
                cond,
                then_ops,
                else_ops,
            } => {
                if cond.eval(0.0, slots) != 0.0 {
                    exec_ops(then_ops, slots, scratch_env.as_deref_mut());
                } else if !else_ops.is_empty() {
                    exec_ops(else_ops, slots, scratch_env.as_deref_mut());
                }
            },
            EvolveOp::FallbackStmt {
                stmt,
                sync_in,
                sync_out,
            } => {
                if let Some(env) = scratch_env.as_deref_mut() {
                    exec_fallback_stmt(stmt, sync_in, sync_out, slots, env);
                }
            },
        }
    }
}

fn exec_fallback_stmt(
    stmt: &Stmt,
    sync_in: &[SyncVar],
    sync_out: &[SyncVar],
    slots: &mut [f64],
    env: &mut Environment,
) {
    for var in sync_in {
        env.set(&var.env_name, var.kind.read_value(slots, var.slot_start));
    }
    eval_fallback_stmt_tree(stmt, env);
    for var in sync_out {
        if let Some(val) = env.get_path(&var.env_name) {
            var.kind.write_value(slots, var.slot_start, &val);
        }
    }
}

fn eval_fallback_stmt_tree(stmt: &Stmt, env: &mut Environment) {
    match stmt {
        Stmt::LetDecl { name, value, .. } => {
            if let Ok(val) = utils::evaluate_expr(value, env) {
                env.set(name, val);
            }
        },
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            ..
        } => {
            let Ok(rhs) = utils::evaluate_expr(value, env) else {
                return;
            };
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
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            let truthy =
                utils::evaluate_expr(condition, env).map(|v| v.is_truthy()).unwrap_or(false);
            let branch = if truthy {
                Some(then_branch.as_slice())
            } else {
                else_branch.as_deref()
            };
            if let Some(stmts) = branch {
                for s in stmts {
                    eval_fallback_stmt_tree(s, env);
                }
            }
        },
        Stmt::Block { body, .. } => {
            for s in body {
                eval_fallback_stmt_tree(s, env);
            }
        },
        _ => {},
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

/// Identify `pub state` names produced by an earlier `evolve` block that are
/// referenced by a subsequent `evolve` block, so we keep transient step-rate
/// series for exact substep coupling.
fn collect_coupled_pub_states(blocks: &[PendingEvolveBlock]) -> HashSet<String> {
    let mut produced = HashSet::new();
    let mut coupled = HashSet::new();
    for block in blocks {
        if !produced.is_empty() {
            let mut refs = HashSet::new();
            for stmt in &block.body {
                collect_idents_in_stmt(stmt, &mut refs);
            }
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

fn collect_idents_in_stmt(stmt: &Stmt, out: &mut HashSet<String>) {
    let mut scan_expr = |expr: &Expr| {
        animatix_syntax::walk::walk_expr(expr, &mut |e| match e {
            Expr::Ident(n) => {
                out.insert(n.clone());
            },
            Expr::Path(p) if !p.is_empty() => {
                out.insert(p[0].clone());
            },
            _ => {},
        });
    };
    match stmt {
        Stmt::StateDecl { value, .. } | Stmt::LetDecl { value, .. } => scan_expr(value),
        Stmt::Assignment { value, .. } => scan_expr(value),
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            scan_expr(condition);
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
        _ => {},
    }
}
