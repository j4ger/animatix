//! Lowering pass for `evolve` blocks into unified static-typed [`CompiledProgram`]
//! step kernels (with minimal AST fallback for unsupported dynamic statements).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::ast::{
    AssignOp, BinaryOp, CallArgument, Expr, LoopPattern, Modifier, Span, Stmt, TargetSegment,
    TypeAnnotation,
};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::Timeline;
use crate::timeline::compiler::{
    CompileContext, HirConst, HirTy, TypedList, UserFnDef, compile_evolve_step,
};
use crate::timeline::env::{Environment, Value};
use crate::timeline::utils;
use crate::timeline::vm::CompiledProgram;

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

/// Compiled step kernel or minimal AST fallback for an `evolve` block.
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
    config: &EvolveBakeConfig,
    transient_series: &HashMap<String, BakedSeries>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<LoweredEvolveProgram> {
    let timing = parse_evolve_modifiers(block, timeline, config, diagnostics)?;

    let mut init_env = block.initial_env.clone();
    init_env.set("t", Value::Num(timing.from_s));
    init_env.set("elapsed", Value::Num(0.0));
    init_env.set("dt", Value::Num(timing.dt_s));
    init_env.set("step", Value::Num(0.0));
    // Expose upstream baked tracks at `from_s` for state initializers.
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

    let mut prev_refs: BTreeSet<String> = BTreeSet::new();
    let preprocessed: Vec<Stmt> = raw_step_stmts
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

    // Minimal fallback layout for unsupported legacy dynamic statements.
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
            || matches!(name.as_str(), "t" | "elapsed" | "dt" | "step")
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

fn build_compile_context<'a>(
    stmts: &[Stmt],
    states: &[StateSlotMeta],
    state_index: &HashMap<String, usize>,
    prev_refs: &BTreeSet<String>,
    initial_env: &Environment,
    timeline: &Timeline,
    transient_series: &HashMap<String, BakedSeries>,
) -> CompileContext<'a> {
    let mut ctx = CompileContext::default();

    for builtin_name in ["t", "elapsed", "dt", "step"] {
        if !state_index.contains_key(builtin_name) {
            ctx = ctx.with_param(builtin_name, HirTy::Scalar);
        }
    }
    for state_name in prev_refs {
        if let Some(&idx) = state_index.get(state_name) {
            ctx = ctx.with_param(format!("__prev${state_name}"), states[idx].kind.hir_ty());
        }
    }

    let mut worklist: Vec<String> = {
        let mut refs = BTreeSet::new();
        for s in stmts {
            collect_stmt_idents(s, &mut refs);
        }
        refs.into_iter().collect()
    };
    let mut visited: HashSet<String> = HashSet::new();

    while let Some(name) = worklist.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        if state_index.contains_key(&name)
            || matches!(name.as_str(), "t" | "elapsed" | "dt" | "step")
            || name.starts_with("__prev$")
        {
            continue;
        }

        if let Some(series) = transient_series.get(&name).or_else(|| {
            timeline.variable_tracks.get(&name).and_then(|t| match &t.baked {
                Some(BakedTrackState::Baked(s)) => Some(s),
                _ => None,
            })
        }) {
            ctx.series.insert(name, Arc::new(series.clone()));
            continue;
        }

        let Some(val) = initial_env.get_path(&name) else {
            continue;
        };

        if let Some(hir_const) = value_to_hir_const(&val) {
            ctx.consts.insert(name, hir_const);
        } else if let Value::UserFn {
            name: fn_name,
            params,
            return_type,
            body,
            component_scope: None,
            ..
        } = val
            && let Some(def) = user_fn_to_def(&fn_name, &params, return_type.as_ref(), &body)
        {
            let mut fn_refs = BTreeSet::new();
            for s in &def.body {
                collect_stmt_idents(s, &mut fn_refs);
            }
            if let Some(tail) = &def.tail {
                collect_expr_idents(tail, &mut fn_refs);
            }
            for param_name in def.params.iter().map(|(p, _)| p) {
                fn_refs.remove(param_name);
            }
            for dep in fn_refs {
                if !visited.contains(&dep) {
                    worklist.push(dep);
                }
            }
            ctx.functions.insert(name, def);
        }
    }

    ctx
}

fn value_to_hir_const(val: &Value) -> Option<HirConst> {
    match val {
        Value::Unit => Some(HirConst::Unit),
        Value::Num(n) | Value::Duration(n) => Some(HirConst::Scalar(*n)),
        Value::Bool(b) => Some(HirConst::Bool(*b)),
        Value::Vec2(v) => Some(HirConst::Vec2(*v)),
        Value::Vec3(v) => Some(HirConst::Vec3(*v)),
        Value::Vec4(v) | Value::Color(v) => Some(HirConst::Vec4(*v)),
        Value::Str(s) => Some(HirConst::Str(Arc::from(s.as_str()))),
        Value::List(items) => {
            let Some(first) = items.first() else {
                return Some(HirConst::List(TypedList::Scalar(Arc::from([]))));
            };
            match first {
                Value::Num(_) | Value::Duration(_) => {
                    let mut out = Vec::with_capacity(items.len());
                    for item in items.iter() {
                        match item {
                            Value::Num(n) | Value::Duration(n) => out.push(*n),
                            _ => return None,
                        }
                    }
                    Some(HirConst::List(TypedList::Scalar(Arc::from(out))))
                },
                Value::Vec2(_) => {
                    let mut out = Vec::with_capacity(items.len());
                    for item in items.iter() {
                        match item {
                            Value::Vec2(v) => out.push(*v),
                            _ => return None,
                        }
                    }
                    Some(HirConst::List(TypedList::Vec2(Arc::from(out))))
                },
                Value::Vec3(_) => {
                    let mut out = Vec::with_capacity(items.len());
                    for item in items.iter() {
                        match item {
                            Value::Vec3(v) => out.push(*v),
                            _ => return None,
                        }
                    }
                    Some(HirConst::List(TypedList::Vec3(Arc::from(out))))
                },
                Value::Vec4(_) | Value::Color(_) => {
                    let mut out = Vec::with_capacity(items.len());
                    for item in items.iter() {
                        match item {
                            Value::Vec4(v) | Value::Color(v) => out.push(*v),
                            _ => return None,
                        }
                    }
                    Some(HirConst::List(TypedList::Vec4(Arc::from(out))))
                },
                Value::Str(_) => {
                    let mut out = Vec::with_capacity(items.len());
                    for item in items.iter() {
                        match item {
                            Value::Str(s) => out.push(Arc::from(s.as_str())),
                            _ => return None,
                        }
                    }
                    Some(HirConst::List(TypedList::Str(Arc::from(out))))
                },
                _ => None,
            }
        },
        _ => None,
    }
}

fn type_annotation_to_hir_ty(ann: &TypeAnnotation) -> Option<HirTy> {
    match ann {
        TypeAnnotation::Num | TypeAnnotation::Duration => Some(HirTy::Scalar),
        TypeAnnotation::Bool => Some(HirTy::Bool),
        TypeAnnotation::Vec2 => Some(HirTy::Vec2),
        TypeAnnotation::Vec3 => Some(HirTy::Vec3),
        TypeAnnotation::Vec4 | TypeAnnotation::Color => Some(HirTy::Vec4),
        TypeAnnotation::Str => Some(HirTy::Str),
        TypeAnnotation::Unit => Some(HirTy::Unit),
        _ => None,
    }
}

fn user_fn_to_def(
    name: &str,
    params: &[crate::ast::ParamDef],
    return_type: Option<&TypeAnnotation>,
    body: &[Stmt],
) -> Option<UserFnDef> {
    let mut hir_params = Vec::with_capacity(params.len());
    for p in params {
        let ty = match &p.param_type {
            Some(ann) => type_annotation_to_hir_ty(ann)?,
            None => HirTy::Scalar,
        };
        hir_params.push((p.name.clone(), ty));
    }

    let ret_ty = match return_type {
        Some(ann) => type_annotation_to_hir_ty(ann)?,
        None => infer_fn_return_ty(body),
    };

    let (fn_body, tail) = match body.last() {
        Some(Stmt::Expr { expr, .. }) => (body[..body.len() - 1].to_vec(), Some(expr.clone())),
        _ => (body.to_vec(), None),
    };

    Some(UserFnDef {
        name: name.to_string(),
        params: hir_params,
        ret_ty,
        body: fn_body,
        tail,
    })
}

fn infer_fn_return_ty(body: &[Stmt]) -> HirTy {
    for stmt in body.iter().rev() {
        match stmt {
            Stmt::Return {
                value: Some(expr), ..
            }
            | Stmt::Expr { expr, .. } => {
                if let Expr::Tuple(elems) = expr
                    && let Some(vty) = HirTy::vec_of_len(elems.len())
                {
                    return vty;
                }
                if matches!(expr, Expr::Bool(_)) {
                    return HirTy::Bool;
                }
                break;
            },
            _ => {},
        }
    }
    HirTy::Scalar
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

fn check_outer_var_mutations(
    stmts: &[Stmt],
    state_index: &HashMap<String, usize>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut scopes: Vec<HashSet<String>> = vec![HashSet::new()];
    check_outer_var_mutations_inner(stmts, state_index, &mut scopes, diagnostics);
}

fn check_outer_var_mutations_inner(
    stmts: &[Stmt],
    state_index: &HashMap<String, usize>,
    scopes: &mut Vec<HashSet<String>>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for stmt in stmts {
        match stmt {
            Stmt::LetDecl { name, .. } => {
                if let Some(scope) = scopes.last_mut() {
                    scope.insert(name.clone());
                }
            },
            Stmt::Assignment {
                target,
                property,
                span,
                ..
            } if target.is_empty() => {
                let is_local_or_state = state_index.contains_key(property)
                    || scopes.iter().rev().any(|s| s.contains(property));
                if !is_local_or_state {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::EvolveCannotMutateOuterVar,
                            DiagnosticPhase::Build,
                            format!("Cannot mutate outer variable `{property}` inside `evolve`."),
                        )
                        .with_subject(property)
                        .with_ast_span(*span),
                    );
                }
            },
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                scopes.push(HashSet::new());
                check_outer_var_mutations_inner(then_branch, state_index, scopes, diagnostics);
                scopes.pop();
                if let Some(eb) = else_branch {
                    scopes.push(HashSet::new());
                    check_outer_var_mutations_inner(eb, state_index, scopes, diagnostics);
                    scopes.pop();
                }
            },
            Stmt::Block { body, .. } => {
                scopes.push(HashSet::new());
                check_outer_var_mutations_inner(body, state_index, scopes, diagnostics);
                scopes.pop();
            },
            Stmt::ForLoop {
                var,
                index_var,
                body,
                ..
            } => {
                let mut loop_scope = HashSet::new();
                match var {
                    LoopPattern::Single(n) => {
                        loop_scope.insert(n.clone());
                    },
                    LoopPattern::Tuple(names) => {
                        for n in names {
                            loop_scope.insert(n.clone());
                        }
                    },
                }
                if let Some(idx) = index_var {
                    loop_scope.insert(idx.clone());
                }
                scopes.push(loop_scope);
                check_outer_var_mutations_inner(body, state_index, scopes, diagnostics);
                scopes.pop();
            },
            _ => {},
        }
    }
}

fn preprocess_stmt(
    stmt: &Stmt,
    states: &[StateSlotMeta],
    state_index: &HashMap<String, usize>,
    prev_refs: &mut BTreeSet<String>,
) -> Stmt {
    match stmt {
        Stmt::LetDecl {
            is_pub,
            name,
            value,
            span,
        } => Stmt::LetDecl {
            is_pub: *is_pub,
            name: name.clone(),
            value: rewrite_prev_in_expr(value, state_index, prev_refs),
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
        } => {
            let rewritten_val = rewrite_prev_in_expr(value, state_index, prev_refs);
            if let Some((var_name, tuple_expr)) = desugar_vec_component_assign(
                target,
                property,
                *op,
                &rewritten_val,
                states,
                state_index,
            ) {
                return Stmt::Assignment {
                    target: Vec::new(),
                    property: var_name,
                    op: AssignOp::Set,
                    value: tuple_expr,
                    modifiers: modifiers.clone(),
                    easing: *easing,
                    span: *span,
                    value_span: *value_span,
                };
            }
            Stmt::Assignment {
                target: target.clone(),
                property: property.clone(),
                op: *op,
                value: rewritten_val,
                modifiers: modifiers.clone(),
                easing: *easing,
                span: *span,
                value_span: *value_span,
            }
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            span,
        } => Stmt::Conditional {
            condition: rewrite_prev_in_expr(condition, state_index, prev_refs),
            then_branch: then_branch
                .iter()
                .map(|s| preprocess_stmt(s, states, state_index, prev_refs))
                .collect(),
            else_branch: else_branch.as_ref().map(|b| {
                b.iter().map(|s| preprocess_stmt(s, states, state_index, prev_refs)).collect()
            }),
            span: *span,
        },
        Stmt::Block {
            body,
            span,
            instance_scope,
        } => Stmt::Block {
            body: body
                .iter()
                .map(|s| preprocess_stmt(s, states, state_index, prev_refs))
                .collect(),
            span: *span,
            instance_scope: instance_scope.clone(),
        },
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            modifiers,
            span,
        } => Stmt::ForLoop {
            var: var.clone(),
            index_var: index_var.clone(),
            iterable: rewrite_prev_in_expr(iterable, state_index, prev_refs),
            body: body
                .iter()
                .map(|s| preprocess_stmt(s, states, state_index, prev_refs))
                .collect(),
            modifiers: modifiers.clone(),
            span: *span,
        },
        Stmt::Match {
            scrutinee,
            arms,
            span,
        } => Stmt::Match {
            scrutinee: rewrite_prev_in_expr(scrutinee, state_index, prev_refs),
            arms: arms
                .iter()
                .map(|(pat, arm_body)| {
                    (
                        pat.clone(),
                        arm_body
                            .iter()
                            .map(|s| preprocess_stmt(s, states, state_index, prev_refs))
                            .collect(),
                    )
                })
                .collect(),
            span: *span,
        },
        Stmt::Return { value, span } => Stmt::Return {
            value: value.as_ref().map(|v| rewrite_prev_in_expr(v, state_index, prev_refs)),
            span: *span,
        },
        Stmt::Expr {
            expr,
            modifiers,
            span,
        } => Stmt::Expr {
            expr: rewrite_prev_in_expr(expr, state_index, prev_refs),
            modifiers: modifiers.clone(),
            span: *span,
        },
        _ => stmt.clone(),
    }
}

fn desugar_vec_component_assign(
    target: &[TargetSegment],
    property: &str,
    op: AssignOp,
    rhs: &Expr,
    states: &[StateSlotMeta],
    state_index: &HashMap<String, usize>,
) -> Option<(String, Expr)> {
    if target.len() != 1 {
        return None;
    }
    let TargetSegment::Static(var_name) = &target[0] else {
        return None;
    };
    let &idx = state_index.get(var_name)?;
    let kind = states[idx].kind;
    let comp_offset = match (kind, property) {
        (StateKind::Vec2 | StateKind::Vec3, "x") => 0,
        (StateKind::Vec2 | StateKind::Vec3, "y") => 1,
        (StateKind::Vec3, "z") => 2,
        _ => return None,
    };

    let field_expr =
        |field: &str| Expr::Field(Box::new(Expr::Ident(var_name.clone())), field.to_string());
    let updated_comp = match op {
        AssignOp::Set => rhs.clone(),
        AssignOp::AddAssign => {
            Expr::Binary(Box::new(field_expr(property)), BinaryOp::Add, Box::new(rhs.clone()))
        },
        AssignOp::SubAssign => {
            Expr::Binary(Box::new(field_expr(property)), BinaryOp::Sub, Box::new(rhs.clone()))
        },
        AssignOp::MulAssign => {
            Expr::Binary(Box::new(field_expr(property)), BinaryOp::Mul, Box::new(rhs.clone()))
        },
    };

    let tuple_elems = match (kind, comp_offset) {
        (StateKind::Vec2, 0) => vec![updated_comp, field_expr("y")],
        (StateKind::Vec2, 1) => vec![field_expr("x"), updated_comp],
        (StateKind::Vec3, 0) => vec![updated_comp, field_expr("y"), field_expr("z")],
        (StateKind::Vec3, 1) => vec![field_expr("x"), updated_comp, field_expr("z")],
        (StateKind::Vec3, 2) => vec![field_expr("x"), field_expr("y"), updated_comp],
        _ => return None,
    };

    Some((var_name.clone(), Expr::Tuple(tuple_elems)))
}

fn rewrite_prev_in_expr(
    expr: &Expr,
    state_index: &HashMap<String, usize>,
    prev_refs: &mut BTreeSet<String>,
) -> Expr {
    match expr {
        Expr::Call(callee, args)
            if callee.callable_name().as_deref() == Some("prev")
                && args.len() == 1
                && (args[0].name.is_none() || args[0].name.as_deref() == Some("state")) =>
        {
            if let Expr::Ident(state_name) = &args[0].value
                && state_index.contains_key(state_name)
            {
                prev_refs.insert(state_name.clone());
                return Expr::Ident(format!("__prev${state_name}"));
            }
            expr.clone()
        },
        Expr::Call(callee, args) => Expr::Call(
            Box::new(rewrite_prev_in_expr(callee, state_index, prev_refs)),
            args.iter()
                .map(|a| CallArgument {
                    name: a.name.clone(),
                    value: rewrite_prev_in_expr(&a.value, state_index, prev_refs),
                    byte_span: a.byte_span,
                })
                .collect(),
        ),
        Expr::Binary(l, op, r) => Expr::Binary(
            Box::new(rewrite_prev_in_expr(l, state_index, prev_refs)),
            op.clone(),
            Box::new(rewrite_prev_in_expr(r, state_index, prev_refs)),
        ),
        Expr::Unary(op, e) => {
            Expr::Unary(op.clone(), Box::new(rewrite_prev_in_expr(e, state_index, prev_refs)))
        },
        Expr::Field(e, f) => {
            Expr::Field(Box::new(rewrite_prev_in_expr(e, state_index, prev_refs)), f.clone())
        },
        Expr::Index(e, i) => Expr::Index(
            Box::new(rewrite_prev_in_expr(e, state_index, prev_refs)),
            Box::new(rewrite_prev_in_expr(i, state_index, prev_refs)),
        ),
        Expr::Tuple(items) => Expr::Tuple(
            items.iter().map(|i| rewrite_prev_in_expr(i, state_index, prev_refs)).collect(),
        ),
        Expr::List(items) => Expr::List(
            items.iter().map(|i| rewrite_prev_in_expr(i, state_index, prev_refs)).collect(),
        ),
        Expr::Conditional(c, t, e) => Expr::Conditional(
            Box::new(rewrite_prev_in_expr(c, state_index, prev_refs)),
            Box::new(rewrite_prev_in_expr(t, state_index, prev_refs)),
            Box::new(rewrite_prev_in_expr(e, state_index, prev_refs)),
        ),
        Expr::LetChain(bindings, tail) => Expr::LetChain(
            bindings
                .iter()
                .map(|(n, e)| (n.clone(), rewrite_prev_in_expr(e, state_index, prev_refs)))
                .collect(),
            Box::new(rewrite_prev_in_expr(tail, state_index, prev_refs)),
        ),
        _ => expr.clone(),
    }
}

fn collect_expr_idents(expr: &Expr, out: &mut BTreeSet<String>) {
    animatix_syntax::walk::walk_expr(expr, &mut |e| match e {
        Expr::Ident(name) => {
            out.insert(name.clone());
        },
        Expr::Path(parts) if !parts.is_empty() => {
            out.insert(parts[0].clone());
        },
        _ => {},
    });
}

fn collect_stmt_idents(stmt: &Stmt, out: &mut BTreeSet<String>) {
    match stmt {
        Stmt::LetDecl { value, .. } | Stmt::StateDecl { value, .. } => {
            collect_expr_idents(value, out);
        },
        Stmt::Assignment { value, .. } => collect_expr_idents(value, out),
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            collect_expr_idents(condition, out);
            for s in then_branch {
                collect_stmt_idents(s, out);
            }
            if let Some(eb) = else_branch {
                for s in eb {
                    collect_stmt_idents(s, out);
                }
            }
        },
        Stmt::Block { body, .. } => {
            for s in body {
                collect_stmt_idents(s, out);
            }
        },
        Stmt::ForLoop { iterable, body, .. } => {
            collect_expr_idents(iterable, out);
            for s in body {
                collect_stmt_idents(s, out);
            }
        },
        Stmt::Return {
            value: Some(expr), ..
        }
        | Stmt::Expr { expr, .. } => collect_expr_idents(expr, out),
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            collect_expr_idents(scrutinee, out);
            for (_, arm_body) in arms {
                for s in arm_body {
                    collect_stmt_idents(s, out);
                }
            }
        },
        _ => {},
    }
}
