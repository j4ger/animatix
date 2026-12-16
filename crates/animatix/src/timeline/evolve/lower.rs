//! Lowering pass for `evolve` blocks into flat-slot [`EvolveOp`] programs.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::ast::{AssignOp, BinaryOp, Expr, Modifier, Span, Stmt, TargetSegment};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::Timeline;
use crate::timeline::env::{Environment, Value};
use crate::timeline::modifier_runtime::ir::FastScalarExpr;
use crate::timeline::utils;

use super::lower_expr::{FastVal, lower_expr};
use super::series::{BakedData, BakedSeries, BakedTrackState};
use super::{EvolveBakeConfig, PendingEvolveBlock};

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
    pub slot_start: usize,
    pub prev_slot_start: Option<usize>,
}

/// Read-only dependency on an upstream `evolve` block's `pub state`.
#[derive(Debug, Clone)]
pub(crate) struct UpstreamDep {
    pub name: String,
    pub kind: StateKind,
    pub slot_start: usize,
}

/// Slot-to-environment binding used by [`EvolveOp::FallbackStmt`].
#[derive(Debug, Clone)]
pub(crate) struct SyncVar {
    pub env_name: String,
    pub kind: StateKind,
    pub slot_start: usize,
}

/// Single step-body operation in the unboxed fast-slot VM.
#[derive(Debug, Clone)]
pub(crate) enum EvolveOp {
    AssignScalar {
        dst: usize,
        expr: FastScalarExpr,
    },
    AssignVec2 {
        dst: usize,
        exprs: [FastScalarExpr; 2],
    },
    AssignVec3 {
        dst: usize,
        exprs: [FastScalarExpr; 3],
    },
    AssignBool {
        dst: usize,
        expr: FastScalarExpr,
    },
    Branch {
        cond: FastScalarExpr,
        then_ops: Vec<EvolveOp>,
        else_ops: Vec<EvolveOp>,
    },
    FallbackStmt {
        stmt: Box<Stmt>,
        sync_in: Vec<SyncVar>,
        sync_out: Vec<SyncVar>,
    },
}

/// Fully lowered `evolve` block ready for constant-`dt` integration.
pub(crate) struct LoweredEvolveProgram {
    pub timing: EvolveTiming,
    pub span: Option<Span>,
    pub states: Vec<StateSlotMeta>,
    pub upstream_deps: Vec<UpstreamDep>,
    pub slot_t: usize,
    pub slot_elapsed: usize,
    pub slot_dt: usize,
    pub slot_init: Vec<f64>,
    pub ops: Vec<EvolveOp>,
    pub has_fallback: bool,
    pub initial_env: Environment,
}

/// Mutable lowering context shared with `lower_expr`.
pub(super) struct LowerCtx<'a> {
    pub initial_env: &'a Environment,
    timeline: &'a Timeline,
    transient_series: &'a HashMap<String, BakedSeries>,
    pub slot_t: usize,
    pub slot_elapsed: usize,
    pub slot_dt: usize,
    pub slot_init: Vec<f64>,
    states: Vec<StateSlotMeta>,
    state_index: HashMap<String, usize>,
    locals: Vec<HashMap<String, (StateKind, usize)>>,
    upstream_deps: Vec<UpstreamDep>,
    upstream_index: HashMap<String, usize>,
    has_fallback: bool,
}

impl<'a> LowerCtx<'a> {
    fn alloc_slots(&mut self, values: &[f64]) -> usize {
        let start = self.slot_init.len();
        self.slot_init.extend_from_slice(values);
        start
    }

    pub(super) fn lookup_local_or_state(&self, name: &str) -> Option<(StateKind, usize)> {
        for scope in self.locals.iter().rev() {
            if let Some(&entry) = scope.get(name) {
                return Some(entry);
            }
        }
        let &idx = self.state_index.get(name)?;
        let st = &self.states[idx];
        Some((st.kind, st.slot_start))
    }

    pub(super) fn ensure_prev_slot(&mut self, state_name: &str) -> Option<(StateKind, usize)> {
        let &idx = self.state_index.get(state_name)?;
        let kind = self.states[idx].kind;
        if let Some(prev_start) = self.states[idx].prev_slot_start {
            return Some((kind, prev_start));
        }
        let arity = kind.arity();
        let src_start = self.states[idx].slot_start;
        let init_vals: Vec<f64> = self.slot_init[src_start..src_start + arity].to_vec();
        let prev_start = self.alloc_slots(&init_vals);
        self.states[idx].prev_slot_start = Some(prev_start);
        Some((kind, prev_start))
    }

    pub(super) fn resolve_upstream_dep(&mut self, name: &str) -> Option<(StateKind, usize)> {
        if let Some(&idx) = self.upstream_index.get(name) {
            let dep = &self.upstream_deps[idx];
            return Some((dep.kind, dep.slot_start));
        }
        let series = self.transient_series.get(name).or_else(|| {
            self.timeline.variable_tracks.get(name).and_then(|t| match &t.baked {
                Some(BakedTrackState::Baked(s)) => Some(s),
                _ => None,
            })
        })?;
        let kind = StateKind::from_baked_data(&series.data);
        let zeros = [0.0; 3];
        let slot_start = self.alloc_slots(&zeros[..kind.arity()]);
        let idx = self.upstream_deps.len();
        self.upstream_deps.push(UpstreamDep {
            name: name.to_string(),
            kind,
            slot_start,
        });
        self.upstream_index.insert(name.to_string(), idx);
        Some((kind, slot_start))
    }

    fn declare_local(&mut self, name: String, kind: StateKind) -> usize {
        let zeros = [0.0; 3];
        let slot_start = self.alloc_slots(&zeros[..kind.arity()]);
        if let Some(scope) = self.locals.last_mut() {
            scope.insert(name, (kind, slot_start));
        }
        slot_start
    }
}

/// Lower a [`PendingEvolveBlock`] into a [`LoweredEvolveProgram`].
/// Returns `None` if fatal modifier or state-declaration errors prevent execution.
pub(crate) fn lower_evolve_block(
    block: &PendingEvolveBlock,
    timeline: &Timeline,
    config: &EvolveBakeConfig,
    transient_series: &HashMap<String, BakedSeries>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<LoweredEvolveProgram> {
    let timing = parse_evolve_modifiers(block, timeline, config, diagnostics)?;

    let mut init_env = block.initial_env.clone();
    init_env.set("t", Value::Num(timing.from_s));
    init_env.set("elapsed", Value::Num(0.0));
    init_env.set("dt", Value::Num(timing.dt_s));
    // Expose upstream baked tracks at `from_s` for state initializers.
    for (name, track) in &timeline.variable_tracks {
        if let Some(BakedTrackState::Baked(series)) = &track.baked {
            init_env.set(name, series.evaluate(timing.from_s));
        }
    }
    for (name, series) in transient_series {
        init_env.set(name, series.evaluate(timing.from_s));
    }

    let mut slot_init = Vec::new();
    let slot_t = 0;
    slot_init.push(timing.from_s);
    let slot_elapsed = 1;
    slot_init.push(0.0);
    let slot_dt = 2;
    slot_init.push(timing.dt_s);

    let (states, state_index, step_start_idx) =
        extract_states(&block.body, &mut init_env, &mut slot_init, block.span, diagnostics)?;

    let mut ctx = LowerCtx {
        initial_env: &block.initial_env,
        timeline,
        transient_series,
        slot_t,
        slot_elapsed,
        slot_dt,
        slot_init,
        states,
        state_index,
        locals: vec![HashMap::new()],
        upstream_deps: Vec::new(),
        upstream_index: HashMap::new(),
        has_fallback: false,
    };

    let ops = lower_stmts(&mut ctx, &block.body[step_start_idx..], diagnostics);

    Some(LoweredEvolveProgram {
        timing,
        span: block.span,
        states: ctx.states,
        upstream_deps: ctx.upstream_deps,
        slot_t: ctx.slot_t,
        slot_elapsed: ctx.slot_elapsed,
        slot_dt: ctx.slot_dt,
        slot_init: ctx.slot_init,
        ops,
        has_fallback: ctx.has_fallback,
        initial_env: init_env,
    })
}

fn eval_modifier_seconds(modifier: &Modifier, env: &Environment) -> Option<f64> {
    let val = utils::evaluate_expr(&modifier.value, env).ok()?;
    match val {
        Value::Duration(s) | Value::Num(s) if s.is_finite() => Some(s),
        _ => None,
    }
}

fn parse_evolve_modifiers(
    block: &PendingEvolveBlock,
    timeline: &Timeline,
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
                Some(v) if v > 0.0 => dt_s = v,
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
            None => match eval_modifier_seconds(modifier, &block.initial_env) {
                Some(v) if v >= 0.0 => duration_s = Some(v),
                _ => {
                    push_modifier_error(
                        diagnostics,
                        block.span,
                        "Positional `evolve` modifier must be a finite non-negative duration.",
                    );
                    return None;
                },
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

    let mut end_s = if let Some(to) = to_s {
        to
    } else if let Some(dur) = duration_s {
        from_s + dur
    } else {
        timeline.playback_duration_seconds()
    };

    if !end_s.is_finite() || end_s < from_s {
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

fn extract_states(
    body: &[Stmt],
    init_env: &mut Environment,
    slot_init: &mut Vec<f64>,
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
                let slot_start = slot_init.len();
                slot_init.extend_from_slice(&scalars[..arity]);
                init_env.set(name, eval_val);

                let pos = states.len();
                states.push(StateSlotMeta {
                    name: name.clone(),
                    is_pub: *is_pub,
                    kind,
                    slot_start,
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

fn lower_stmts(
    ctx: &mut LowerCtx<'_>,
    stmts: &[Stmt],
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<EvolveOp> {
    let mut ops = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            Stmt::Comment(..) => {},
            Stmt::LetDecl { name, value, .. } => {
                if let Some(fast_val) = lower_expr(ctx, value, &[], 0) {
                    let kind = fast_val.kind();
                    let dst = ctx.declare_local(name.clone(), kind);
                    ops.push(emit_assign_op(dst, fast_val));
                } else {
                    ops.push(build_fallback_stmt(ctx, stmt));
                }
            },
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                span,
                ..
            } => {
                if let Some(op_node) =
                    try_lower_assignment(ctx, target, property, *op, value, *span, diagnostics)
                {
                    ops.push(op_node);
                } else {
                    let desugared = desugar_assignment_stmt(stmt);
                    ops.push(build_fallback_stmt(ctx, &desugared));
                }
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                if let Some(cond) =
                    lower_expr(ctx, condition, &[], 0).and_then(FastVal::into_condition)
                {
                    ctx.locals.push(HashMap::new());
                    let then_ops = lower_stmts(ctx, then_branch, diagnostics);
                    ctx.locals.pop();

                    let else_ops = if let Some(else_stmts) = else_branch {
                        ctx.locals.push(HashMap::new());
                        let res = lower_stmts(ctx, else_stmts, diagnostics);
                        ctx.locals.pop();
                        res
                    } else {
                        Vec::new()
                    };
                    ops.push(EvolveOp::Branch {
                        cond,
                        then_ops,
                        else_ops,
                    });
                } else {
                    ops.push(build_fallback_stmt(ctx, stmt));
                }
            },
            Stmt::Block { body, .. } => {
                ctx.locals.push(HashMap::new());
                ops.extend(lower_stmts(ctx, body, diagnostics));
                ctx.locals.pop();
            },
            _ => {
                ops.push(build_fallback_stmt(ctx, stmt));
            },
        }
    }
    ops
}

fn try_lower_assignment(
    ctx: &mut LowerCtx<'_>,
    target: &[TargetSegment],
    property: &str,
    op: AssignOp,
    value: &Expr,
    span: Option<Span>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<EvolveOp> {
    if target.is_empty() {
        let Some((dst_kind, dst_slot)) = ctx.lookup_local_or_state(property) else {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::EvolveCannotMutateOuterVar,
                    DiagnosticPhase::Build,
                    format!("Cannot mutate outer variable `{property}` inside `evolve`."),
                )
                .with_subject(property)
                .with_ast_span(span),
            );
            return None;
        };
        let rhs_expr = desugar_rhs(Expr::Ident(property.to_string()), op, value);
        let fast_val = lower_expr(ctx, &rhs_expr, &[], 0)?;
        if fast_val.kind() != dst_kind {
            return None;
        }
        return Some(emit_assign_op(dst_slot, fast_val));
    }

    if target.len() == 1
        && let TargetSegment::Static(var_name) = &target[0]
        && let Some((dst_kind, dst_slot)) = ctx.lookup_local_or_state(var_name)
    {
        let comp_offset = match (dst_kind, property) {
            (StateKind::Vec2 | StateKind::Vec3, "x") => Some(0),
            (StateKind::Vec2 | StateKind::Vec3, "y") => Some(1),
            (StateKind::Vec3, "z") => Some(2),
            _ => None,
        }?;
        let lhs = Expr::Field(Box::new(Expr::Ident(var_name.clone())), property.to_string());
        let rhs_expr = desugar_rhs(lhs, op, value);
        let scalar = lower_expr(ctx, &rhs_expr, &[], 0)?.into_scalar()?;
        return Some(EvolveOp::AssignScalar {
            dst: dst_slot + comp_offset,
            expr: scalar,
        });
    }

    None
}

fn desugar_rhs(lhs: Expr, op: AssignOp, rhs: &Expr) -> Expr {
    match op {
        AssignOp::Set => rhs.clone(),
        AssignOp::AddAssign => Expr::Binary(Box::new(lhs), BinaryOp::Add, Box::new(rhs.clone())),
        AssignOp::SubAssign => Expr::Binary(Box::new(lhs), BinaryOp::Sub, Box::new(rhs.clone())),
        AssignOp::MulAssign => Expr::Binary(Box::new(lhs), BinaryOp::Mul, Box::new(rhs.clone())),
    }
}

fn desugar_assignment_stmt(stmt: &Stmt) -> Stmt {
    let Stmt::Assignment {
        target,
        property,
        op,
        value,
        modifiers,
        easing,
        span,
        value_span,
    } = stmt
    else {
        return stmt.clone();
    };
    if *op == AssignOp::Set || !target.is_empty() {
        return stmt.clone();
    }
    Stmt::Assignment {
        target: target.clone(),
        property: property.clone(),
        op: AssignOp::Set,
        value: desugar_rhs(Expr::Ident(property.clone()), *op, value),
        modifiers: modifiers.clone(),
        easing: *easing,
        span: *span,
        value_span: *value_span,
    }
}

fn emit_assign_op(dst: usize, val: FastVal) -> EvolveOp {
    match val {
        FastVal::Scalar(expr) => EvolveOp::AssignScalar { dst, expr },
        FastVal::Bool(expr) => EvolveOp::AssignBool { dst, expr },
        FastVal::Vec2(exprs) => EvolveOp::AssignVec2 { dst, exprs },
        FastVal::Vec3(exprs) => EvolveOp::AssignVec3 { dst, exprs },
    }
}

fn build_fallback_stmt(ctx: &mut LowerCtx<'_>, stmt: &Stmt) -> EvolveOp {
    ctx.has_fallback = true;
    let mut prev_refs = HashSet::new();
    let rewritten = rewrite_prev_in_stmt(stmt, &mut prev_refs);
    for state_name in &prev_refs {
        ctx.ensure_prev_slot(state_name);
    }

    let mut read_names = HashSet::new();
    let mut write_names = HashSet::new();
    collect_stmt_vars(&rewritten, &mut read_names, &mut write_names);

    let mut sync_in_map: BTreeMap<String, SyncVar> = BTreeMap::new();
    for name in &read_names {
        if let Some(state_name) = name.strip_prefix("__prev$") {
            if let Some((kind, prev_slot)) = ctx.ensure_prev_slot(state_name) {
                sync_in_map.insert(
                    name.clone(),
                    SyncVar {
                        env_name: name.clone(),
                        kind,
                        slot_start: prev_slot,
                    },
                );
            }
            continue;
        }
        if name == "t" {
            sync_in_map.insert(
                "t".to_string(),
                SyncVar {
                    env_name: "t".to_string(),
                    kind: StateKind::Number,
                    slot_start: ctx.slot_t,
                },
            );
        } else if name == "elapsed" {
            sync_in_map.insert(
                "elapsed".to_string(),
                SyncVar {
                    env_name: "elapsed".to_string(),
                    kind: StateKind::Number,
                    slot_start: ctx.slot_elapsed,
                },
            );
        } else if name == "dt" {
            sync_in_map.insert(
                "dt".to_string(),
                SyncVar {
                    env_name: "dt".to_string(),
                    kind: StateKind::Number,
                    slot_start: ctx.slot_dt,
                },
            );
        } else if let Some((kind, slot_start)) = ctx.lookup_local_or_state(name) {
            sync_in_map.insert(
                name.clone(),
                SyncVar {
                    env_name: name.clone(),
                    kind,
                    slot_start,
                },
            );
        } else if let Some((kind, slot_start)) = ctx.resolve_upstream_dep(name) {
            sync_in_map.insert(
                name.clone(),
                SyncVar {
                    env_name: name.clone(),
                    kind,
                    slot_start,
                },
            );
        }
    }

    let mut sync_out_map: BTreeMap<String, SyncVar> = BTreeMap::new();
    for name in &write_names {
        if let Some((kind, slot_start)) = ctx.lookup_local_or_state(name) {
            sync_out_map.insert(
                name.clone(),
                SyncVar {
                    env_name: name.clone(),
                    kind,
                    slot_start,
                },
            );
        }
    }

    EvolveOp::FallbackStmt {
        stmt: Box::new(rewritten),
        sync_in: sync_in_map.into_values().collect(),
        sync_out: sync_out_map.into_values().collect(),
    }
}

fn rewrite_prev_in_expr(expr: &Expr, prev_refs: &mut HashSet<String>) -> Expr {
    match expr {
        Expr::Call(callee, args)
            if callee.callable_name().as_deref() == Some("prev")
                && args.len() == 1
                && args[0].name.is_none() =>
        {
            if let Expr::Ident(state_name) = &args[0].value {
                prev_refs.insert(state_name.clone());
                return Expr::Ident(format!("__prev${state_name}"));
            }
            expr.clone()
        },
        Expr::Call(callee, args) => Expr::Call(
            Box::new(rewrite_prev_in_expr(callee, prev_refs)),
            args.iter()
                .map(|a| crate::ast::CallArgument {
                    name: a.name.clone(),
                    value: rewrite_prev_in_expr(&a.value, prev_refs),
                    byte_span: a.byte_span,
                })
                .collect(),
        ),
        Expr::Binary(l, op, r) => Expr::Binary(
            Box::new(rewrite_prev_in_expr(l, prev_refs)),
            op.clone(),
            Box::new(rewrite_prev_in_expr(r, prev_refs)),
        ),
        Expr::Unary(op, e) => Expr::Unary(op.clone(), Box::new(rewrite_prev_in_expr(e, prev_refs))),
        Expr::Field(e, f) => Expr::Field(Box::new(rewrite_prev_in_expr(e, prev_refs)), f.clone()),
        Expr::Index(e, i) => Expr::Index(
            Box::new(rewrite_prev_in_expr(e, prev_refs)),
            Box::new(rewrite_prev_in_expr(i, prev_refs)),
        ),
        Expr::Tuple(items) => {
            Expr::Tuple(items.iter().map(|i| rewrite_prev_in_expr(i, prev_refs)).collect())
        },
        Expr::List(items) => {
            Expr::List(items.iter().map(|i| rewrite_prev_in_expr(i, prev_refs)).collect())
        },
        Expr::Conditional(c, t, e) => Expr::Conditional(
            Box::new(rewrite_prev_in_expr(c, prev_refs)),
            Box::new(rewrite_prev_in_expr(t, prev_refs)),
            Box::new(rewrite_prev_in_expr(e, prev_refs)),
        ),
        _ => expr.clone(),
    }
}

fn rewrite_prev_in_stmt(stmt: &Stmt, prev_refs: &mut HashSet<String>) -> Stmt {
    match stmt {
        Stmt::LetDecl {
            is_pub,
            name,
            value,
            span,
        } => Stmt::LetDecl {
            is_pub: *is_pub,
            name: name.clone(),
            value: rewrite_prev_in_expr(value, prev_refs),
            span: *span,
        },
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            modifiers,
            easing,
            span,
            value_span,
        } => Stmt::Assignment {
            target: target.clone(),
            property: property.clone(),
            op: *op,
            value: rewrite_prev_in_expr(value, prev_refs),
            modifiers: modifiers.clone(),
            easing: *easing,
            span: *span,
            value_span: *value_span,
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            span,
        } => Stmt::Conditional {
            condition: rewrite_prev_in_expr(condition, prev_refs),
            then_branch: then_branch.iter().map(|s| rewrite_prev_in_stmt(s, prev_refs)).collect(),
            else_branch: else_branch
                .as_ref()
                .map(|b| b.iter().map(|s| rewrite_prev_in_stmt(s, prev_refs)).collect()),
            span: *span,
        },
        Stmt::Block {
            body,
            span,
            instance_scope,
        } => Stmt::Block {
            body: body.iter().map(|s| rewrite_prev_in_stmt(s, prev_refs)).collect(),
            span: *span,
            instance_scope: instance_scope.clone(),
        },
        _ => stmt.clone(),
    }
}

fn collect_expr_idents(expr: &Expr, reads: &mut HashSet<String>) {
    animatix_syntax::walk::walk_expr(expr, &mut |e| match e {
        Expr::Ident(name) => {
            reads.insert(name.clone());
        },
        Expr::Path(parts) if !parts.is_empty() => {
            reads.insert(parts[0].clone());
        },
        _ => {},
    });
}

fn collect_stmt_vars(stmt: &Stmt, reads: &mut HashSet<String>, writes: &mut HashSet<String>) {
    match stmt {
        Stmt::LetDecl { name, value, .. } => {
            collect_expr_idents(value, reads);
            writes.insert(name.clone());
        },
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            ..
        } => {
            collect_expr_idents(value, reads);
            if target.is_empty() {
                if op.is_compound() {
                    reads.insert(property.clone());
                }
                writes.insert(property.clone());
            } else if let Some(TargetSegment::Static(var)) = target.first() {
                reads.insert(var.clone());
                writes.insert(var.clone());
            }
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            collect_expr_idents(condition, reads);
            for s in then_branch {
                collect_stmt_vars(s, reads, writes);
            }
            if let Some(else_b) = else_branch {
                for s in else_b {
                    collect_stmt_vars(s, reads, writes);
                }
            }
        },
        Stmt::Block { body, .. } => {
            for s in body {
                collect_stmt_vars(s, reads, writes);
            }
        },
        Stmt::ForLoop { iterable, body, .. } => {
            collect_expr_idents(iterable, reads);
            for s in body {
                collect_stmt_vars(s, reads, writes);
            }
        },
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            collect_expr_idents(scrutinee, reads);
            for (_, arm_body) in arms {
                for s in arm_body {
                    collect_stmt_vars(s, reads, writes);
                }
            }
        },
        _ => {},
    }
}
