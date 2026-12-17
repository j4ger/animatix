//! Compiled scalar & Vec2 DAG plans supporting `BakedSeries` (`evolve` signals),
//! evaluate-once `LetChain` bindings, and inlined pure `UserFn` / `Closure` calls.

use std::cell::RefCell;
use std::sync::Arc;

use animatix_core::callable::{ArgumentParameter, ArgumentSlot, bind_arguments};
use smallvec::SmallVec;

use super::super::lower::compile_expr;
use super::super::types::{BuiltinFn, CompiledExpr};
use super::FastScalarExpr;
use super::compile::{
    build_binary_expr, build_unary_expr, builtin_name, compile_builtin_call,
    fast_scalar_intrinsics_are_standard,
};
use crate::ast::{BinaryOp, Expr, Stmt, TypeAnnotation, UnaryOp};
use crate::module::FunctionModule;
use crate::timeline::env::CapturedEnv;
use crate::timeline::evolve::{BakedSeries, BakedTrackState};
use crate::timeline::{Environment, Value};

/// Maximum recursion depth when inlining `Value::UserFn` and `Value::Closure` calls.
pub(crate) const MAX_INLINE_DEPTH: usize = 8;

/// Straight-line pre-step writing one intermediate `f64` into the scratch slot array.
#[derive(Clone, Debug)]
pub(crate) enum FastPlanStep {
    /// Evaluate `expr` once and store into `slots[dst]`.
    Let { dst: usize, expr: FastScalarExpr },
    /// Sample `series` component at `time` (in seconds) and store into `slots[dst]`.
    SampleBakedSeries {
        dst: usize,
        series: Arc<BakedSeries>,
        component: u8,
        time: FastScalarExpr,
    },
}

/// Compiled scalar plan evaluating `(arg0, extra_args...) -> f64` with zero `Value` boxing.
#[derive(Clone, Debug)]
pub(crate) struct FastScalarPlan {
    pub(crate) num_slots: usize,
    pub(crate) extra_param_slots: SmallVec<[usize; 4]>,
    pub(crate) steps: Vec<FastPlanStep>,
    pub(crate) output: FastScalarExpr,
    pub(crate) is_bool: bool,
}

/// Compiled 2D vector plan evaluating `(arg0, extra_args...) -> [f64; 2]` with shared pre-steps.
#[derive(Clone, Debug)]
pub(crate) struct FastVec2Plan {
    pub(crate) num_slots: usize,
    pub(crate) extra_param_slots: SmallVec<[usize; 4]>,
    pub(crate) steps: Vec<FastPlanStep>,
    pub(crate) x_out: FastScalarExpr,
    pub(crate) y_out: FastScalarExpr,
}

/// Frozen callable plan returning either a scalar `Num` or 2D `Vec2`.
#[derive(Clone, Debug)]
pub(crate) enum FastCallablePlan {
    Scalar(FastScalarPlan),
    Vec2(FastVec2Plan),
}

/// External bindings referenced while compiling a frozen scene-base callable.
#[derive(Clone, Debug, Default)]
pub(crate) struct FrozenPlanDeps {
    pub(crate) caller_builtins: Vec<&'static str>,
    pub(crate) caller_names: Vec<String>,
    pub(crate) module_lets: Vec<String>,
}

impl FrozenPlanDeps {
    fn record_caller_builtin(&mut self, name: &'static str) {
        if !self.caller_builtins.contains(&name) {
            self.caller_builtins.push(name);
        }
    }

    fn record_caller_name(&mut self, name: &str) {
        if !self.caller_names.iter().any(|existing| existing == name) {
            self.caller_names.push(name.to_string());
        }
    }

    fn record_module_let(&mut self, name: &str) {
        if !self.module_lets.iter().any(|existing| existing == name) {
            self.module_lets.push(name.to_string());
        }
    }
}

#[inline]
fn run_plan_steps(steps: &[FastPlanStep], arg0: f64, slots: &mut [f64]) {
    for step in steps {
        match step {
            FastPlanStep::Let { dst, expr } => {
                slots[*dst] = expr.eval(arg0, slots);
            },
            FastPlanStep::SampleBakedSeries {
                dst,
                series,
                component,
                time,
            } => {
                let t_s = time.eval(arg0, slots);
                slots[*dst] =
                    series.evaluate_component(t_s, *component as usize).unwrap_or(f64::NAN);
            },
        }
    }
}

impl FastScalarPlan {
    /// Evaluate a 1-parameter scalar plan at `x` using caller-owned `scratch` storage.
    #[inline]
    pub(crate) fn eval_1(&self, x: f64, scratch: &mut SmallVec<[f64; 16]>) -> f64 {
        if scratch.len() < self.num_slots {
            scratch.resize(self.num_slots, 0.0);
        }
        let slots = &mut scratch[..self.num_slots];
        run_plan_steps(&self.steps, x, slots);
        self.output.eval(x, slots)
    }

    /// Evaluate a 2-parameter scalar plan at `(x, y)` using caller-owned `scratch` storage.
    #[inline]
    pub(crate) fn eval_2(&self, x: f64, y: f64, scratch: &mut SmallVec<[f64; 16]>) -> f64 {
        if scratch.len() < self.num_slots {
            scratch.resize(self.num_slots, 0.0);
        }
        let slots = &mut scratch[..self.num_slots];
        if let Some(&y_slot) = self.extra_param_slots.first() {
            slots[y_slot] = y;
        }
        run_plan_steps(&self.steps, x, slots);
        self.output.eval(x, slots)
    }

    /// Evaluate an N-parameter scalar plan against `args` (`args.len() == arity`).
    #[inline]
    pub(crate) fn eval_args(&self, args: &[f64], scratch: &mut SmallVec<[f64; 16]>) -> f64 {
        if scratch.len() < self.num_slots {
            scratch.resize(self.num_slots, 0.0);
        }
        let arg0 = args.first().copied().unwrap_or(0.0);
        let slots = &mut scratch[..self.num_slots];
        for (&slot, &val) in self.extra_param_slots.iter().zip(args.iter().skip(1)) {
            slots[slot] = val;
        }
        run_plan_steps(&self.steps, arg0, slots);
        self.output.eval(arg0, slots)
    }
}

impl FastVec2Plan {
    /// Evaluate a 1-parameter Vec2 plan at `s` using caller-owned `scratch` storage.
    #[inline]
    pub(crate) fn eval_1(&self, s: f64, scratch: &mut SmallVec<[f64; 16]>) -> [f64; 2] {
        if scratch.len() < self.num_slots {
            scratch.resize(self.num_slots, 0.0);
        }
        let slots = &mut scratch[..self.num_slots];
        run_plan_steps(&self.steps, s, slots);
        [self.x_out.eval(s, slots), self.y_out.eval(s, slots)]
    }

    /// Evaluate an N-parameter Vec2 plan against `args` (`args.len() == arity`).
    #[inline]
    pub(crate) fn eval_args(&self, args: &[f64], scratch: &mut SmallVec<[f64; 16]>) -> [f64; 2] {
        if scratch.len() < self.num_slots {
            scratch.resize(self.num_slots, 0.0);
        }
        let arg0 = args.first().copied().unwrap_or(0.0);
        let slots = &mut scratch[..self.num_slots];
        for (&slot, &val) in self.extra_param_slots.iter().zip(args.iter().skip(1)) {
            slots[slot] = val;
        }
        run_plan_steps(&self.steps, arg0, slots);
        [self.x_out.eval(arg0, slots), self.y_out.eval(arg0, slots)]
    }
}

#[derive(Clone)]
enum PlanVal {
    Scalar(FastScalarExpr),
    Bool(FastScalarExpr),
    Vec2([FastScalarExpr; 2]),
    Vec3([FastScalarExpr; 3]),
    ConstList(Arc<[Value]>),
}

impl PlanVal {
    fn into_scalar(self) -> Option<FastScalarExpr> {
        match self {
            Self::Scalar(e) => Some(e),
            _ => None,
        }
    }

    fn into_condition(self) -> Option<FastScalarExpr> {
        match self {
            Self::Scalar(e) | Self::Bool(e) => Some(e),
            _ => None,
        }
    }

    fn into_vec2(self) -> Option<[FastScalarExpr; 2]> {
        match self {
            Self::Vec2(v) => Some(v),
            _ => None,
        }
    }

    fn from_runtime_value(val: &Value) -> Option<Self> {
        match val {
            Value::Num(n) => Some(Self::Scalar(FastScalarExpr::Const(*n))),
            Value::Bool(b) => Some(Self::Bool(FastScalarExpr::Const(if *b { 1.0 } else { 0.0 }))),
            Value::Vec2([x, y]) => {
                Some(Self::Vec2([FastScalarExpr::Const(*x), FastScalarExpr::Const(*y)]))
            },
            Value::Vec3([x, y, z]) => Some(Self::Vec3([
                FastScalarExpr::Const(*x),
                FastScalarExpr::Const(*y),
                FastScalarExpr::Const(*z),
            ])),
            Value::List(items) => Some(Self::ConstList(Arc::clone(items))),
            _ => None,
        }
    }
}

struct PlanBuilder {
    next_slot: usize,
    steps: Vec<FastPlanStep>,
}

impl PlanBuilder {
    fn new() -> Self {
        Self {
            next_slot: 0,
            steps: Vec::new(),
        }
    }

    #[inline]
    fn alloc_slot(&mut self) -> usize {
        let idx = self.next_slot;
        self.next_slot += 1;
        idx
    }

    /// Materialize a non-leaf expression into a `Let` slot so it executes at most once.
    fn materialize_scalar(&mut self, expr: FastScalarExpr) -> FastScalarExpr {
        let folded = expr.fold_slots_preserve_dynamic();
        if matches!(
            folded,
            FastScalarExpr::Const(_) | FastScalarExpr::Arg | FastScalarExpr::Slot(_)
        ) {
            folded
        } else {
            let dst = self.alloc_slot();
            self.steps.push(FastPlanStep::Let { dst, expr: folded });
            FastScalarExpr::Slot(dst)
        }
    }

    fn materialize_val(&mut self, val: PlanVal) -> PlanVal {
        match val {
            PlanVal::Scalar(e) => PlanVal::Scalar(self.materialize_scalar(e)),
            PlanVal::Bool(e) => PlanVal::Bool(self.materialize_scalar(e)),
            PlanVal::Vec2([x, y]) => {
                PlanVal::Vec2([self.materialize_scalar(x), self.materialize_scalar(y)])
            },
            PlanVal::Vec3([x, y, z]) => PlanVal::Vec3([
                self.materialize_scalar(x),
                self.materialize_scalar(y),
                self.materialize_scalar(z),
            ]),
            PlanVal::ConstList(items) => PlanVal::ConstList(items),
        }
    }
}

#[derive(Clone, Copy)]
struct ModuleScope<'a> {
    context: &'a Arc<crate::module::FunctionContext>,
    module: &'a FunctionModule,
}

struct ScopeCtx<'a> {
    locals: &'a [(String, PlanVal)],
    captures: Option<&'a CapturedEnv>,
    module_scope: Option<ModuleScope<'a>>,
    root_env: &'a Environment,
    deps: Option<&'a RefCell<FrozenPlanDeps>>,
}

impl<'a> ScopeCtx<'a> {
    fn is_builtin_standard(&self, name: &'static str) -> bool {
        if self.locals.iter().any(|(k, _)| k == name) {
            return false;
        }
        if let Some(cap) = self.captures
            && let Some(val) = cap.0.get(name)
        {
            return crate::timeline::builtins::is_standard_binding(name, Some(val));
        }
        if let Some(ms) = &self.module_scope {
            if ms.module.visible_functions.contains_key(name)
                || ms
                    .module
                    .statements
                    .iter()
                    .any(|s| matches!(s, Stmt::LetDecl { name: n, .. } if n == name))
            {
                return false;
            }
            return crate::timeline::builtins::is_standard_callable(name, self.root_env);
        }
        let ok = crate::timeline::builtins::is_standard_callable(name, self.root_env);
        if ok && let Some(deps) = self.deps {
            deps.borrow_mut().record_caller_builtin(name);
        }
        ok
    }

    fn lookup_callable(&self, name: &str) -> Option<Value> {
        let unqualified = name.strip_prefix("std::").unwrap_or(name);
        if let Some(cap) = self.captures
            && let Some(v) = cap.0.get(name)
        {
            return Some(v.clone());
        }
        if let Some(ms) = &self.module_scope {
            if let Some(tmpl) = ms.module.visible_functions.get(name) {
                return Some(crate::timeline::fn_eval::user_function_value(
                    name,
                    tmpl,
                    Some(Arc::clone(ms.context)),
                ));
            }
            return None;
        }
        let found = if name.starts_with("std::") {
            self.root_env.get(name)
        } else {
            self.root_env.get(name).or_else(|| self.root_env.get(unqualified))
        };
        if found.is_some()
            && let Some(deps) = self.deps
        {
            deps.borrow_mut().record_caller_name(name);
        }
        found
    }
}

/// Compile a 1-parameter numeric expression `(arg_name) -> f64` into a [`FastScalarPlan`].
pub(crate) fn compile_fast_scalar_plan_1(
    body: &CompiledExpr,
    arg_name: &str,
    env: &Environment,
    captures: Option<&CapturedEnv>,
) -> Option<FastScalarPlan> {
    let args = [arg_name.to_string()];
    let plan = compile_fast_scalar_plan_n(body, &args, env, captures, false)?;
    (!plan.is_bool).then_some(plan)
}

/// Compile a 2-parameter numeric expression `(x_name, y_name) -> f64` into a [`FastScalarPlan`].
pub(crate) fn compile_fast_scalar_plan_2(
    body: &CompiledExpr,
    x_name: &str,
    y_name: &str,
    env: &Environment,
    captures: Option<&CapturedEnv>,
) -> Option<FastScalarPlan> {
    let args = [x_name.to_string(), y_name.to_string()];
    let plan = compile_fast_scalar_plan_n(body, &args, env, captures, false)?;
    (!plan.is_bool).then_some(plan)
}

/// Compile an N-parameter scalar/boolean expression into a [`FastScalarPlan`].
pub(crate) fn compile_fast_scalar_plan_n(
    body: &CompiledExpr,
    param_names: &[String],
    env: &Environment,
    captures: Option<&CapturedEnv>,
    allow_bool: bool,
) -> Option<FastScalarPlan> {
    if !env.bindings.iter().all(Option::is_none) || !fast_scalar_intrinsics_are_standard(body, env)
    {
        return None;
    }
    let mut builder = PlanBuilder::new();
    let (locals, extra_param_slots) = seed_param_locals(&mut builder, param_names);
    let scope = ScopeCtx {
        locals: &locals,
        captures,
        module_scope: None,
        root_env: env,
        deps: None,
    };
    let val = compile_val(&mut builder, body, &scope, 0, 0)?;
    let (output, is_bool) = match val {
        PlanVal::Scalar(e) => (e.fold_slots_preserve_dynamic(), false),
        PlanVal::Bool(e) if allow_bool => (e.fold_slots_preserve_dynamic(), true),
        _ => return None,
    };
    Some(FastScalarPlan {
        num_slots: builder.next_slot,
        extra_param_slots,
        steps: builder.steps,
        output,
        is_bool,
    })
}

/// Compile a 1-parameter Vec2 expression `(arg_name) -> (x, y)` into a [`FastVec2Plan`].
pub(crate) fn compile_fast_vec2_plan_1(
    body: &CompiledExpr,
    arg_name: &str,
    env: &Environment,
    captures: Option<&CapturedEnv>,
) -> Option<FastVec2Plan> {
    let args = [arg_name.to_string()];
    compile_fast_vec2_plan_n(body, &args, env, captures)
}

/// Compile an N-parameter Vec2 expression into a [`FastVec2Plan`].
pub(crate) fn compile_fast_vec2_plan_n(
    body: &CompiledExpr,
    param_names: &[String],
    env: &Environment,
    captures: Option<&CapturedEnv>,
) -> Option<FastVec2Plan> {
    if !env.bindings.iter().all(Option::is_none) || !fast_scalar_intrinsics_are_standard(body, env)
    {
        return None;
    }
    let mut builder = PlanBuilder::new();
    let (locals, extra_param_slots) = seed_param_locals(&mut builder, param_names);
    let scope = ScopeCtx {
        locals: &locals,
        captures,
        module_scope: None,
        root_env: env,
        deps: None,
    };
    let [x, y] = compile_val(&mut builder, body, &scope, 0, 0)?.into_vec2()?;
    Some(FastVec2Plan {
        num_slots: builder.next_slot,
        extra_param_slots,
        steps: builder.steps,
        x_out: x.fold_slots_preserve_dynamic(),
        y_out: y.fold_slots_preserve_dynamic(),
    })
}

/// Compile a frozen scene-base `Value::Closure` against an isolated standard `clean_env`.
pub(crate) fn compile_frozen_closure_plan(
    params: &[String],
    body: &CompiledExpr,
    captures: &CapturedEnv,
    clean_env: &Environment,
) -> Option<(FastCallablePlan, FrozenPlanDeps)> {
    if !fast_scalar_intrinsics_are_standard(body, clean_env) {
        return None;
    }
    let mut builder = PlanBuilder::new();
    let (locals, extra_param_slots) = seed_param_locals(&mut builder, params);
    let deps_cell = RefCell::new(FrozenPlanDeps::default());
    let scope = ScopeCtx {
        locals: &locals,
        captures: Some(captures),
        module_scope: None,
        root_env: clean_env,
        deps: Some(&deps_cell),
    };
    let val = compile_val(&mut builder, body, &scope, 0, 0)?;
    let callable = finish_callable_plan(builder, extra_param_slots, val)?;
    Some((callable, deps_cell.into_inner()))
}

/// Compile a frozen scene-base `Value::UserFn` (returning `Num` or `Vec2`) against `clean_env`.
pub(crate) fn compile_frozen_user_fn_plan(
    user_fn: &Value,
    clean_env: &Environment,
) -> Option<(usize, FastCallablePlan, FrozenPlanDeps)> {
    let Value::UserFn {
        params,
        return_type,
        body,
        function_context: Some(ctx),
        definition_path: Some(path),
        component_scope: None,
        ..
    } = user_fn
    else {
        return None;
    };
    if params.iter().any(|p| {
        p.default.is_some()
            || !matches!(p.param_type, None | Some(TypeAnnotation::Num | TypeAnnotation::Any))
    }) || !matches!(
        return_type,
        None | Some(TypeAnnotation::Num | TypeAnnotation::Vec2 | TypeAnnotation::Any)
    ) {
        return None;
    }
    let module = ctx.modules.get(path.as_path())?;
    let lowered = extract_straight_line_user_fn_body(body)?;
    if !fast_scalar_intrinsics_are_standard(&lowered, clean_env) {
        return None;
    }
    let param_names: Vec<String> = params.iter().map(|p| p.name.clone()).collect();
    let mut builder = PlanBuilder::new();
    let (locals, extra_param_slots) = seed_param_locals(&mut builder, &param_names);
    let deps_cell = RefCell::new(FrozenPlanDeps::default());
    let scope = ScopeCtx {
        locals: &locals,
        captures: None,
        module_scope: Some(ModuleScope {
            context: ctx,
            module,
        }),
        root_env: clean_env,
        deps: Some(&deps_cell),
    };
    let val = compile_val(&mut builder, &lowered, &scope, 0, 0)?;
    if !val_matches_annotation(&val, return_type.as_ref()) {
        return None;
    }
    let callable = finish_callable_plan(builder, extra_param_slots, val)?;
    Some((param_names.len(), callable, deps_cell.into_inner()))
}

fn finish_callable_plan(
    builder: PlanBuilder,
    extra_param_slots: SmallVec<[usize; 4]>,
    val: PlanVal,
) -> Option<FastCallablePlan> {
    match val {
        PlanVal::Scalar(out) => Some(FastCallablePlan::Scalar(FastScalarPlan {
            num_slots: builder.next_slot,
            extra_param_slots,
            steps: builder.steps,
            output: out.fold_slots_preserve_dynamic(),
            is_bool: false,
        })),
        PlanVal::Vec2([x, y]) => Some(FastCallablePlan::Vec2(FastVec2Plan {
            num_slots: builder.next_slot,
            extra_param_slots,
            steps: builder.steps,
            x_out: x.fold_slots_preserve_dynamic(),
            y_out: y.fold_slots_preserve_dynamic(),
        })),
        _ => None,
    }
}

fn seed_param_locals(
    builder: &mut PlanBuilder,
    param_names: &[String],
) -> (Vec<(String, PlanVal)>, SmallVec<[usize; 4]>) {
    let mut locals = Vec::with_capacity(param_names.len());
    let mut extra_slots = SmallVec::new();
    for (idx, name) in param_names.iter().enumerate() {
        let expr = if idx == 0 {
            FastScalarExpr::Arg
        } else {
            let slot = builder.alloc_slot();
            extra_slots.push(slot);
            FastScalarExpr::Slot(slot)
        };
        locals.push((name.clone(), PlanVal::Scalar(expr)));
    }
    (locals, extra_slots)
}

fn compile_val(
    builder: &mut PlanBuilder,
    expr: &CompiledExpr,
    scope: &ScopeCtx<'_>,
    depth: usize,
    let_depth: usize,
) -> Option<PlanVal> {
    if let_depth > 16 {
        return None;
    }
    match expr {
        CompiledExpr::Const(v) => PlanVal::from_runtime_value(v),
        CompiledExpr::LoadEnv(name) => resolve_ident(builder, name, scope, depth, let_depth),
        CompiledExpr::Field(base, field) => {
            let base_val = compile_val(builder, base, scope, depth, let_depth)?;
            extract_field(base_val, field)
        },
        CompiledExpr::Index(container, index) => {
            let base_val = compile_val(builder, container, scope, depth, let_depth)?;
            let idx_expr = compile_val(builder, index, scope, depth, let_depth)?.into_scalar()?;
            extract_const_index(base_val, &idx_expr)
        },
        CompiledExpr::MakeVec(items) => match items.as_slice() {
            [a, b] => Some(PlanVal::Vec2([
                compile_val(builder, a, scope, depth, let_depth)?.into_scalar()?,
                compile_val(builder, b, scope, depth, let_depth)?.into_scalar()?,
            ])),
            [a, b, c] => Some(PlanVal::Vec3([
                compile_val(builder, a, scope, depth, let_depth)?.into_scalar()?,
                compile_val(builder, b, scope, depth, let_depth)?.into_scalar()?,
                compile_val(builder, c, scope, depth, let_depth)?.into_scalar()?,
            ])),
            _ => None,
        },
        CompiledExpr::Unary(op, inner) => {
            let v = compile_val(builder, inner, scope, depth, let_depth)?;
            compile_unary(op, v)
        },
        CompiledExpr::Binary(l, op, r) => {
            let lv = compile_val(builder, l, scope, depth, let_depth)?;
            let rv = compile_val(builder, r, scope, depth, let_depth)?;
            compile_binary(op, lv, rv)
        },
        CompiledExpr::Select(cond, yes, no) => {
            let c = compile_val(builder, cond, scope, depth, let_depth)?
                .into_condition()?
                .fold_slots_preserve_dynamic();
            if let FastScalarExpr::Const(k) = c {
                let chosen = if k != 0.0 { yes } else { no };
                return compile_val(builder, chosen, scope, depth, let_depth);
            }
            let yv = compile_val(builder, yes, scope, depth, let_depth)?;
            let nv = compile_val(builder, no, scope, depth, let_depth)?;
            compile_select(c, yv, nv)
        },
        CompiledExpr::LetChain(bindings, tail) => {
            let mut extended = scope.locals.to_vec();
            for (name, rhs) in bindings {
                let sub_scope = ScopeCtx {
                    locals: &extended,
                    captures: scope.captures,
                    module_scope: scope.module_scope,
                    root_env: scope.root_env,
                    deps: scope.deps,
                };
                let compiled_rhs = compile_val(builder, rhs, &sub_scope, depth, let_depth)?;
                let once = builder.materialize_val(compiled_rhs);
                extended.push((name.clone(), once));
            }
            let tail_scope = ScopeCtx {
                locals: &extended,
                captures: scope.captures,
                module_scope: scope.module_scope,
                root_env: scope.root_env,
                deps: scope.deps,
            };
            compile_val(builder, tail, &tail_scope, depth, let_depth)
        },
        CompiledExpr::CallBuiltin(builtin, args) => {
            compile_plan_builtin(builder, builtin, args, scope, depth, let_depth)
        },
        CompiledExpr::CallNamed(name, call_args) => {
            compile_named_call(builder, name, call_args, scope, depth, let_depth)
        },
        CompiledExpr::CallValue(callee, call_args) => {
            compile_value_call(builder, callee, call_args, scope, depth, let_depth)
        },
        _ => None,
    }
}

fn resolve_ident(
    builder: &mut PlanBuilder,
    name: &str,
    scope: &ScopeCtx<'_>,
    depth: usize,
    let_depth: usize,
) -> Option<PlanVal> {
    if name == crate::timeline::env::FRAME_TIME_IDENT {
        return scope
            .root_env
            .frame_time_seconds
            .map(|s| PlanVal::Scalar(FastScalarExpr::Const(s)));
    }
    for (local_name, val) in scope.locals.iter().rev() {
        if local_name == name {
            return Some(val.clone());
        }
    }
    if let Some((head, tail)) = name.split_once('.') {
        for (local_name, val) in scope.locals.iter().rev() {
            if local_name == head {
                let mut cur = val.clone();
                for part in tail.split('.') {
                    cur = extract_field(cur, part)?;
                }
                return Some(cur);
            }
        }
        if let Some(cap) = scope.captures
            && let Some(mut v) = cap.0.get(head).cloned()
        {
            for part in tail.split('.') {
                v = v.read_field(part)?;
            }
            return PlanVal::from_runtime_value(&v);
        }
    }
    if let Some(cap) = scope.captures
        && let Some(v) = cap.0.get(name)
    {
        return PlanVal::from_runtime_value(v);
    }
    if let Some(ms) = scope.module_scope {
        return resolve_module_ident(
            builder,
            name,
            ms,
            scope.root_env,
            scope.deps,
            depth,
            let_depth + 1,
        );
    }
    if let Some(v) = scope.root_env.get_path(name) {
        if let Some(deps) = scope.deps {
            deps.borrow_mut().record_caller_name(name);
        }
        return PlanVal::from_runtime_value(&v);
    }
    if let Some(BakedTrackState::Baked(series)) = scope.root_env.baked_signal(name)
        && let Some(frame_s) = scope.root_env.frame_time_seconds
        && let Some(n) = series.evaluate_scalar(frame_s)
    {
        return Some(PlanVal::Scalar(FastScalarExpr::Const(n)));
    }
    None
}

fn resolve_module_ident(
    builder: &mut PlanBuilder,
    name: &str,
    ms: ModuleScope<'_>,
    root_env: &Environment,
    deps: Option<&RefCell<FrozenPlanDeps>>,
    depth: usize,
    let_depth: usize,
) -> Option<PlanVal> {
    if let Some(inputs) = &root_env.runtime_inputs
        && let Some(v) = inputs.get(name)
    {
        return PlanVal::from_runtime_value(v);
    }
    if root_env.has_host_global(name)
        && let Some(v) = root_env.get_path(name)
    {
        return PlanVal::from_runtime_value(&v);
    }
    let lookup_root = name.split('.').next().unwrap_or(name);
    if let Some(let_expr) = ms.module.statements.iter().rev().find_map(|stmt| match stmt {
        Stmt::LetDecl { name: n, value, .. } if n == lookup_root => Some(value),
        _ => None,
    }) {
        if let Some(deps) = deps {
            deps.borrow_mut().record_module_let(lookup_root);
            if lookup_root != name {
                deps.borrow_mut().record_module_let(name);
            }
        }
        let compiled = compile_expr(let_expr).ok()?;
        let mod_scope = ScopeCtx {
            locals: &[],
            captures: None,
            module_scope: Some(ms),
            root_env,
            deps,
        };
        let mut val = compile_val(builder, &compiled, &mod_scope, depth, let_depth)?;
        if let Some((_, rest)) = name.split_once('.') {
            for part in rest.split('.') {
                val = extract_field(val, part)?;
            }
        }
        return Some(val);
    }
    match name {
        "pi" | "std::pi" => Some(PlanVal::Scalar(FastScalarExpr::Const(std::f64::consts::PI))),
        "tau" | "std::tau" => Some(PlanVal::Scalar(FastScalarExpr::Const(std::f64::consts::TAU))),
        "e" | "std::e" => Some(PlanVal::Scalar(FastScalarExpr::Const(std::f64::consts::E))),
        _ => {
            if let Some(val) = root_env
                .canvas_defaults
                .as_ref()
                .and_then(|c| c.get(name))
                .and_then(PlanVal::from_runtime_value)
            {
                return Some(val);
            }
            if let Some(BakedTrackState::Baked(series)) = root_env.baked_signal(name)
                && let Some(frame_s) = root_env.frame_time_seconds
                && let Some(n) = series.evaluate_scalar(frame_s)
            {
                return Some(PlanVal::Scalar(FastScalarExpr::Const(n)));
            }
            None
        },
    }
}

fn extract_field(base: PlanVal, field: &str) -> Option<PlanVal> {
    match (base, field) {
        (PlanVal::Vec2([x, _]), "x" | "azimuth_deg")
        | (PlanVal::Vec3([x, _, _]), "x" | "azimuth_deg") => Some(PlanVal::Scalar(x)),
        (PlanVal::Vec2([_, y]), "y" | "pitch_deg")
        | (PlanVal::Vec3([_, y, _]), "y" | "pitch_deg") => Some(PlanVal::Scalar(y)),
        (PlanVal::Vec3([_, _, z]), "z" | "distance") => Some(PlanVal::Scalar(z)),
        (PlanVal::Vec2(_), "distance") => Some(PlanVal::Scalar(FastScalarExpr::Const(0.0))),
        (PlanVal::ConstList(items), "length") => {
            Some(PlanVal::Scalar(FastScalarExpr::Const(items.len() as f64)))
        },
        _ => None,
    }
}

fn extract_const_index(base: PlanVal, idx_expr: &FastScalarExpr) -> Option<PlanVal> {
    let FastScalarExpr::Const(raw) = idx_expr.fold_slots_preserve_dynamic() else {
        return None;
    };
    if !raw.is_finite() || raw < 0.0 || raw.fract() != 0.0 || raw >= usize::MAX as f64 {
        return None;
    }
    let idx = raw as usize;
    match base {
        PlanVal::Vec2(v) if idx < 2 => Some(PlanVal::Scalar(v[idx].clone())),
        PlanVal::Vec3(v) if idx < 3 => Some(PlanVal::Scalar(v[idx].clone())),
        PlanVal::ConstList(items) if idx < items.len() => PlanVal::from_runtime_value(&items[idx]),
        _ => None,
    }
}

fn compile_unary(op: &UnaryOp, val: PlanVal) -> Option<PlanVal> {
    match (op, val) {
        (UnaryOp::Neg, PlanVal::Scalar(e)) => Some(PlanVal::Scalar(build_unary_expr(op, e)?)),
        (UnaryOp::Neg, PlanVal::Vec2([x, y])) => Some(PlanVal::Vec2([
            FastScalarExpr::Neg(Box::new(x)),
            FastScalarExpr::Neg(Box::new(y)),
        ])),
        (UnaryOp::Neg, PlanVal::Vec3([x, y, z])) => Some(PlanVal::Vec3([
            FastScalarExpr::Neg(Box::new(x)),
            FastScalarExpr::Neg(Box::new(y)),
            FastScalarExpr::Neg(Box::new(z)),
        ])),
        (UnaryOp::Not, PlanVal::Scalar(e) | PlanVal::Bool(e)) => {
            Some(PlanVal::Bool(build_unary_expr(op, e)?))
        },
        _ => None,
    }
}

fn compile_binary(op: &BinaryOp, lv: PlanVal, rv: PlanVal) -> Option<PlanVal> {
    let is_cmp = matches!(
        op,
        BinaryOp::Eq | BinaryOp::Neq | BinaryOp::Lt | BinaryOp::Gt | BinaryOp::Lte | BinaryOp::Gte
    );
    let is_logic = matches!(op, BinaryOp::And | BinaryOp::Or);
    match (lv, rv) {
        (PlanVal::Scalar(l), PlanVal::Scalar(r)) => {
            let expr = build_binary_expr(op, l, r, true);
            if is_cmp || is_logic {
                Some(PlanVal::Bool(expr))
            } else {
                Some(PlanVal::Scalar(expr))
            }
        },
        (PlanVal::Bool(l), PlanVal::Bool(r))
            if matches!(op, BinaryOp::And | BinaryOp::Or | BinaryOp::Eq | BinaryOp::Neq) =>
        {
            Some(PlanVal::Bool(build_binary_expr(op, l, r, false)))
        },
        (PlanVal::Bool(l), PlanVal::Scalar(r)) | (PlanVal::Scalar(l), PlanVal::Bool(r))
            if is_logic =>
        {
            Some(PlanVal::Bool(build_binary_expr(op, l, r, false)))
        },
        (PlanVal::Vec2([ax, ay]), PlanVal::Vec2([bx, by]))
            if matches!(op, BinaryOp::Add | BinaryOp::Sub) =>
        {
            Some(PlanVal::Vec2([
                build_binary_expr(op, ax, bx, true),
                build_binary_expr(op, ay, by, true),
            ]))
        },
        (PlanVal::Vec2([ax, ay]), PlanVal::Scalar(s))
            if matches!(op, BinaryOp::Mul | BinaryOp::Div) =>
        {
            Some(PlanVal::Vec2([
                build_binary_expr(op, ax, s.clone(), true),
                build_binary_expr(op, ay, s, true),
            ]))
        },
        (PlanVal::Scalar(s), PlanVal::Vec2([ax, ay])) if *op == BinaryOp::Mul => {
            Some(PlanVal::Vec2([
                build_binary_expr(op, s.clone(), ax, true),
                build_binary_expr(op, s, ay, true),
            ]))
        },
        (PlanVal::Vec3([ax, ay, az]), PlanVal::Vec3([bx, by, bz]))
            if matches!(op, BinaryOp::Add | BinaryOp::Sub) =>
        {
            Some(PlanVal::Vec3([
                build_binary_expr(op, ax, bx, true),
                build_binary_expr(op, ay, by, true),
                build_binary_expr(op, az, bz, true),
            ]))
        },
        (PlanVal::Vec3([ax, ay, az]), PlanVal::Scalar(s))
            if matches!(op, BinaryOp::Mul | BinaryOp::Div) =>
        {
            Some(PlanVal::Vec3([
                build_binary_expr(op, ax, s.clone(), true),
                build_binary_expr(op, ay, s.clone(), true),
                build_binary_expr(op, az, s, true),
            ]))
        },
        (PlanVal::Scalar(s), PlanVal::Vec3([ax, ay, az])) if *op == BinaryOp::Mul => {
            Some(PlanVal::Vec3([
                build_binary_expr(op, s.clone(), ax, true),
                build_binary_expr(op, s.clone(), ay, true),
                build_binary_expr(op, s, az, true),
            ]))
        },
        _ => None,
    }
}

fn compile_select(c: FastScalarExpr, yv: PlanVal, nv: PlanVal) -> Option<PlanVal> {
    match (yv, nv) {
        (PlanVal::Scalar(y), PlanVal::Scalar(n)) => {
            Some(PlanVal::Scalar(FastScalarExpr::Select(Box::new(c), Box::new(y), Box::new(n))))
        },
        (PlanVal::Bool(y), PlanVal::Bool(n)) => {
            Some(PlanVal::Bool(FastScalarExpr::Select(Box::new(c), Box::new(y), Box::new(n))))
        },
        (PlanVal::Vec2([yx, yy]), PlanVal::Vec2([nx, ny])) => Some(PlanVal::Vec2([
            FastScalarExpr::Select(Box::new(c.clone()), Box::new(yx), Box::new(nx)),
            FastScalarExpr::Select(Box::new(c), Box::new(yy), Box::new(ny)),
        ])),
        (PlanVal::Vec3([yx, yy, yz]), PlanVal::Vec3([nx, ny, nz])) => Some(PlanVal::Vec3([
            FastScalarExpr::Select(Box::new(c.clone()), Box::new(yx), Box::new(nx)),
            FastScalarExpr::Select(Box::new(c.clone()), Box::new(yy), Box::new(ny)),
            FastScalarExpr::Select(Box::new(c), Box::new(yz), Box::new(nz)),
        ])),
        _ => None,
    }
}

fn compile_plan_builtin(
    builder: &mut PlanBuilder,
    builtin: &BuiltinFn,
    args: &[CompiledExpr],
    scope: &ScopeCtx<'_>,
    depth: usize,
    let_depth: usize,
) -> Option<PlanVal> {
    if !scope.is_builtin_standard(builtin_name(builtin)) {
        return None;
    }
    if *builtin == BuiltinFn::Lerp && args.len() == 3 {
        let a = compile_val(builder, &args[0], scope, depth, let_depth)?;
        let b = compile_val(builder, &args[1], scope, depth, let_depth)?;
        let raw_t = compile_val(builder, &args[2], scope, depth, let_depth)?.into_scalar()?;
        let t = builder.materialize_scalar(raw_t);
        return match (a, b) {
            (PlanVal::Scalar(sa), PlanVal::Scalar(sb)) => {
                Some(PlanVal::Scalar(FastScalarExpr::Lerp(Box::new(sa), Box::new(sb), Box::new(t))))
            },
            (PlanVal::Vec2([ax, ay]), PlanVal::Vec2([bx, by])) => Some(PlanVal::Vec2([
                FastScalarExpr::Lerp(Box::new(ax), Box::new(bx), Box::new(t.clone())),
                FastScalarExpr::Lerp(Box::new(ay), Box::new(by), Box::new(t)),
            ])),
            (PlanVal::Vec3([ax, ay, az]), PlanVal::Vec3([bx, by, bz])) => Some(PlanVal::Vec3([
                FastScalarExpr::Lerp(Box::new(ax), Box::new(bx), Box::new(t.clone())),
                FastScalarExpr::Lerp(Box::new(ay), Box::new(by), Box::new(t.clone())),
                FastScalarExpr::Lerp(Box::new(az), Box::new(bz), Box::new(t)),
            ])),
            _ => None,
        };
    }
    compile_builtin_call(builtin, args, &mut |arg| {
        compile_val(builder, arg, scope, depth, let_depth)?.into_scalar()
    })
    .map(PlanVal::Scalar)
}

fn compile_named_call(
    builder: &mut PlanBuilder,
    name: &str,
    call_args: &[(Option<String>, CompiledExpr)],
    scope: &ScopeCtx<'_>,
    depth: usize,
    let_depth: usize,
) -> Option<PlanVal> {
    if scope.locals.iter().any(|(local, _)| local == name) {
        return None;
    }
    if let Some(callable) = scope.lookup_callable(name) {
        if matches!(callable, Value::Closure(..) | Value::UserFn { .. }) {
            return inline_callable_value(builder, &callable, name, call_args, scope, depth + 1);
        }
        if matches!(callable, Value::RegisteredFn { .. }) {
            return None;
        }
    }
    if let Some(state) = scope.root_env.baked_signal(name) {
        if scope.module_scope.is_none()
            && scope.captures.is_none_or(|c| !c.0.contains_key(name))
            && let Some(deps) = scope.deps
        {
            deps.borrow_mut().record_caller_name(name);
        }
        return compile_baked_signal_call(builder, state, call_args, scope, depth, let_depth);
    }
    let static_deg = match name {
        "deg_to_rad" => Some(("deg_to_rad", true)),
        "rad_to_deg" => Some(("rad_to_deg", false)),
        _ => None,
    };
    if call_args.len() == 1
        && call_args[0].0.is_none()
        && let Some((builtin_key, is_to_rad)) = static_deg
        && scope.is_builtin_standard(builtin_key)
    {
        let inner =
            compile_val(builder, &call_args[0].1, scope, depth, let_depth)?.into_scalar()?;
        return Some(PlanVal::Scalar(if is_to_rad {
            FastScalarExpr::Deg(Box::new(inner))
        } else {
            FastScalarExpr::Rad(Box::new(inner))
        }));
    }
    None
}

fn compile_value_call(
    builder: &mut PlanBuilder,
    callee: &CompiledExpr,
    call_args: &[(Option<String>, CompiledExpr)],
    scope: &ScopeCtx<'_>,
    depth: usize,
    let_depth: usize,
) -> Option<PlanVal> {
    if depth + 1 > MAX_INLINE_DEPTH {
        return None;
    }
    match callee {
        CompiledExpr::Closure(c_params, c_body) => {
            if call_args.iter().any(|(kw, _)| kw.is_some()) || c_params.len() != call_args.len() {
                return None;
            }
            let mut extended = scope.locals.to_vec();
            for (p_name, (_, arg_expr)) in c_params.iter().zip(call_args.iter()) {
                let compiled_arg = compile_val(builder, arg_expr, scope, depth, let_depth)?;
                extended.push((p_name.clone(), builder.materialize_val(compiled_arg)));
            }
            let sub_scope = ScopeCtx {
                locals: &extended,
                captures: scope.captures,
                module_scope: scope.module_scope,
                root_env: scope.root_env,
                deps: scope.deps,
            };
            compile_val(builder, c_body, &sub_scope, depth + 1, 0)
        },
        CompiledExpr::LoadEnv(name) if !scope.locals.iter().any(|(k, _)| k == name) => {
            let callable = scope.lookup_callable(name)?;
            inline_callable_value(builder, &callable, name, call_args, scope, depth + 1)
        },
        _ => None,
    }
}

fn compile_baked_signal_call(
    builder: &mut PlanBuilder,
    state: &BakedTrackState,
    call_args: &[(Option<String>, CompiledExpr)],
    scope: &ScopeCtx<'_>,
    depth: usize,
    let_depth: usize,
) -> Option<PlanVal> {
    let BakedTrackState::Baked(series) = state else {
        return None;
    };
    if call_args.len() != 1 {
        return None;
    }
    let (arg_label, arg_expr) = &call_args[0];
    if let Some(lbl) = arg_label
        && !matches!(lbl.as_str(), "t" | "time")
    {
        return None;
    }
    let time_expr = if let CompiledExpr::Const(Value::Duration(secs)) = arg_expr {
        FastScalarExpr::Const(*secs)
    } else {
        compile_val(builder, arg_expr, scope, depth, let_depth)?.into_scalar()?
    };
    let count = series.numeric_component_count()?;
    let shared_series = Arc::new(series.clone());
    match count {
        1 => {
            let dst = builder.alloc_slot();
            builder.steps.push(FastPlanStep::SampleBakedSeries {
                dst,
                series: shared_series,
                component: 0,
                time: time_expr.fold_slots_preserve_dynamic(),
            });
            Some(PlanVal::Scalar(FastScalarExpr::Slot(dst)))
        },
        2 => {
            let t_once = builder.materialize_scalar(time_expr);
            let d0 = builder.alloc_slot();
            let d1 = builder.alloc_slot();
            builder.steps.push(FastPlanStep::SampleBakedSeries {
                dst: d0,
                series: Arc::clone(&shared_series),
                component: 0,
                time: t_once.clone(),
            });
            builder.steps.push(FastPlanStep::SampleBakedSeries {
                dst: d1,
                series: shared_series,
                component: 1,
                time: t_once,
            });
            Some(PlanVal::Vec2([FastScalarExpr::Slot(d0), FastScalarExpr::Slot(d1)]))
        },
        3 => {
            let t_once = builder.materialize_scalar(time_expr);
            let d0 = builder.alloc_slot();
            let d1 = builder.alloc_slot();
            let d2 = builder.alloc_slot();
            for (comp, dst) in [(0u8, d0), (1u8, d1), (2u8, d2)] {
                builder.steps.push(FastPlanStep::SampleBakedSeries {
                    dst,
                    series: Arc::clone(&shared_series),
                    component: comp,
                    time: t_once.clone(),
                });
            }
            Some(PlanVal::Vec3([
                FastScalarExpr::Slot(d0),
                FastScalarExpr::Slot(d1),
                FastScalarExpr::Slot(d2),
            ]))
        },
        _ => None,
    }
}

fn inline_callable_value(
    builder: &mut PlanBuilder,
    callable: &Value,
    fn_name: &str,
    call_args: &[(Option<String>, CompiledExpr)],
    caller_scope: &ScopeCtx<'_>,
    next_depth: usize,
) -> Option<PlanVal> {
    if next_depth > MAX_INLINE_DEPTH {
        return None;
    }
    match callable {
        Value::Closure(c_params, c_body, c_captures) => {
            if call_args.iter().any(|(kw, _)| kw.is_some())
                || c_params.len() != call_args.len()
                || !fast_scalar_intrinsics_are_standard(c_body, caller_scope.root_env)
            {
                return None;
            }
            let mut callee_locals = Vec::with_capacity(c_params.len());
            for (p_name, (_, arg_expr)) in c_params.iter().zip(call_args.iter()) {
                let compiled_arg = compile_val(builder, arg_expr, caller_scope, next_depth - 1, 0)?;
                callee_locals.push((p_name.clone(), builder.materialize_val(compiled_arg)));
            }
            let callee_scope = ScopeCtx {
                locals: &callee_locals,
                captures: Some(c_captures),
                module_scope: None,
                root_env: caller_scope.root_env,
                deps: caller_scope.deps,
            };
            compile_val(builder, c_body, &callee_scope, next_depth, 0)
        },
        Value::UserFn {
            params,
            return_type,
            body,
            function_context,
            definition_path,
            component_scope,
            ..
        } => {
            if component_scope.is_some()
                || params.iter().any(|p| !type_annotation_supported(p.param_type.as_ref()))
                || !type_annotation_supported(return_type.as_ref())
            {
                return None;
            }
            let arg_specs: Vec<ArgumentParameter<'_>> = params
                .iter()
                .map(|p| ArgumentParameter {
                    name: &p.name,
                    variadic: false,
                })
                .collect();
            let borrowed_args: Vec<(Option<String>, &CompiledExpr)> =
                call_args.iter().map(|(k, v)| (k.clone(), v)).collect();
            let bound_slots = bind_arguments(fn_name, &arg_specs, borrowed_args).ok()?;

            let module_scope = match (function_context, definition_path) {
                (Some(ctx), Some(path)) => Some(ModuleScope {
                    context: ctx,
                    module: ctx.modules.get(path.as_path())?,
                }),
                _ => None,
            };

            let mut callee_locals = Vec::with_capacity(params.len());
            for (param, slot) in params.iter().zip(bound_slots) {
                let ArgumentSlot::Single(provided) = slot else {
                    return None;
                };
                let arg_val = if let Some(arg_expr) = provided {
                    compile_val(builder, arg_expr, caller_scope, next_depth - 1, 0)?
                } else {
                    let default_ast = param.default.as_ref()?;
                    let default_ir = compile_expr(default_ast).ok()?;
                    let def_scope = ScopeCtx {
                        locals: &callee_locals,
                        captures: None,
                        module_scope,
                        root_env: caller_scope.root_env,
                        deps: caller_scope.deps,
                    };
                    compile_val(builder, &default_ir, &def_scope, next_depth, 0)?
                };
                if !val_matches_annotation(&arg_val, param.param_type.as_ref()) {
                    return None;
                }
                callee_locals.push((param.name.clone(), builder.materialize_val(arg_val)));
            }

            let lowered_body = extract_straight_line_user_fn_body(body)?;
            if !fast_scalar_intrinsics_are_standard(&lowered_body, caller_scope.root_env) {
                return None;
            }
            let callee_scope = ScopeCtx {
                locals: &callee_locals,
                captures: None,
                module_scope,
                root_env: caller_scope.root_env,
                deps: caller_scope.deps,
            };
            let result = compile_val(builder, &lowered_body, &callee_scope, next_depth, 0)?;
            val_matches_annotation(&result, return_type.as_ref()).then_some(result)
        },
        _ => None,
    }
}

fn type_annotation_supported(ann: Option<&TypeAnnotation>) -> bool {
    matches!(
        ann,
        None | Some(
            TypeAnnotation::Num
                | TypeAnnotation::Bool
                | TypeAnnotation::Vec2
                | TypeAnnotation::Vec3
                | TypeAnnotation::Any
        )
    )
}

fn val_matches_annotation(val: &PlanVal, ann: Option<&TypeAnnotation>) -> bool {
    match ann {
        None | Some(TypeAnnotation::Any) => true,
        Some(TypeAnnotation::Num) => matches!(val, PlanVal::Scalar(_)),
        Some(TypeAnnotation::Bool) => matches!(val, PlanVal::Bool(_)),
        Some(TypeAnnotation::Vec2) => matches!(val, PlanVal::Vec2(_)),
        Some(TypeAnnotation::Vec3) => matches!(val, PlanVal::Vec3(_)),
        _ => false,
    }
}

/// Lower a straight-line pure `UserFn` body (`[LetDecl*, Return(expr)]` or nested
/// blocks/conditionals with returning branches) into a single [`CompiledExpr`].
pub(crate) fn extract_straight_line_user_fn_body(stmts: &[Stmt]) -> Option<CompiledExpr> {
    let mut lets: Vec<(String, CompiledExpr)> = Vec::new();
    for stmt in stmts {
        match stmt {
            Stmt::Comment(..) | Stmt::TypeAlias { .. } => {},
            Stmt::LetDecl { name, value, .. } => {
                lets.push((name.clone(), compile_expr(value).ok()?));
            },
            Stmt::Return {
                value: Some(ret_expr),
                ..
            } => {
                let tail = compile_expr(ret_expr).ok()?;
                return Some(wrap_lets(lets, tail));
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch: Some(else_branch),
                ..
            } => {
                let cond = compile_expr(condition).ok()?;
                let yes = extract_straight_line_user_fn_body(then_branch)?;
                let no = extract_straight_line_user_fn_body(else_branch)?;
                let sel = CompiledExpr::Select(Box::new(cond), Box::new(yes), Box::new(no));
                return Some(wrap_lets(lets, sel));
            },
            Stmt::Block {
                body,
                instance_scope: None,
                ..
            } => {
                let inner = extract_straight_line_user_fn_body(body)?;
                return Some(wrap_lets(lets, inner));
            },
            // Any non-pure, loop, void-return, or non-exhaustive branch falls back to fn_eval.
            _ => {
                let _ = Expr::Unit;
                return None;
            },
        }
    }
    None
}

fn wrap_lets(lets: Vec<(String, CompiledExpr)>, tail: CompiledExpr) -> CompiledExpr {
    if lets.is_empty() {
        tail
    } else {
        CompiledExpr::LetChain(lets, Box::new(tail))
    }
}
