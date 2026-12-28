//! Build-time `always` modifier compilation and per-frame Dual-Rail VM execution.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

use animatix_syntax::ast::{Expr, Stmt, TypeAnnotation};

use super::geometry::ModifierGeometry;
use crate::timeline::compiler::{
    CompileContext, HirConst, HirTy, TypedList, UserFnDef, UserFnMeta, compile_modifier_block,
};
use crate::timeline::evolve::BakedTrackState;
use crate::timeline::vm::{CompiledProgram, ObjVal};
use crate::timeline::{Environment, SceneDimensions, Timeline, Value};

/// Execution plan produced by [`compile_timeline_modifiers`].
#[derive(Clone, Debug)]
pub(crate) enum CompiledModifierPlan {
    /// Entire `always` body compiled into a single Dual-Rail VM program.
    Full(Arc<CompiledProgram>),
    /// Mixed sequence of VM-compiled segments and AST fallback segments.
    Mixed(Vec<CompiledModifierSegment>),
}

/// One segment in a [`CompiledModifierPlan::Mixed`] execution plan.
#[derive(Clone, Debug)]
pub(crate) enum CompiledModifierSegment {
    /// Compiled Dual-Rail VM segment with its original statements kept for runtime fallback.
    Vm {
        program: Arc<CompiledProgram>,
        fallback: Vec<Stmt>,
    },
    /// Statements that use dynamic constructs executed by the direct-AST evaluator.
    Ast(Vec<Stmt>),
}

use super::host::{ModifierVmHost, value_to_obj_val, write_value_to_f_regs};
use super::overrides::FrameOverrides;

thread_local! {
    static VM_SCRATCH: RefCell<(Vec<f64>, Vec<ObjVal>)> =
        RefCell::new((Vec::with_capacity(64), Vec::with_capacity(16)));
}

/// Compile the scene's `always` modifier statements into 8-byte Dual-Rail VM programs.
///
/// Returns an empty vector when there are no modifiers, when a procedural plot reads
/// frame-written `let` variables directly from `frame_env`, or when a modifier body
/// uses a dynamic construct not yet lowered by [`compile_modifier_block`] (in which
/// case `modifier_exec` transparently falls back to `execute_with_geometry`).
pub(crate) fn compile_timeline_modifiers(timeline: &Timeline) -> Vec<CompiledModifierPlan> {
    if timeline.modifiers.is_empty() {
        return Vec::new();
    }
    if has_dynamic_plot_reading_frame_vars(timeline) {
        return Vec::new();
    }

    let mut ctx = CompileContext::default();
    let mut param_names: HashSet<String> = HashSet::new();
    let mut add_param = |ctx: &mut CompileContext<'_>, name: &str, ty: HirTy| {
        if param_names.insert(name.to_string()) {
            ctx.slots.push((name.to_string(), ty, true, false));
        }
    };

    // Standard per-frame parameters.
    add_param(&mut ctx, "t", HirTy::Scalar);
    add_param(&mut ctx, "time", HirTy::Scalar);
    add_param(&mut ctx, "progress", HirTy::Scalar);
    add_param(&mut ctx, "scene_width", HirTy::Scalar);
    add_param(&mut ctx, "scene_height", HirTy::Scalar);

    // Runtime input overrides are dynamic per frame.
    for name in &timeline.runtime_input_names {
        add_param(&mut ctx, name, HirTy::Scalar);
    }

    // Variable tracks: baked `evolve` series bind directly into `ctx.series`;
    // keyframed variables become per-frame parameter slots.
    for (name, track) in timeline.variable_tracks.iter() {
        if let Some(BakedTrackState::Baked(series)) = &track.baked {
            ctx.series.insert(name.clone(), Arc::new(series.clone()));
            continue;
        }
        if let Some(first_ty) = track.keyframes.values().next().and_then(value_to_hir_ty)
            && track.keyframes.values().all(|v| value_to_hir_ty(v) == Some(first_ty))
        {
            add_param(&mut ctx, name, first_ty);
        }
    }

    // Frozen scene constants from `env_base` (excluding dynamic/shadowed names).
    for (name, val) in timeline.env_base.iter() {
        if let Some((target, prop)) = name.rsplit_once('.') {
            if let Some(ty) = value_to_hir_ty(val) {
                ctx.host_prop_types.insert((target.to_string(), prop.to_string()), ty);
            }
            continue;
        }
        if param_names.contains(name)
            || ctx.series.contains_key(name)
            || timeline.frame_written_vars.contains(name)
        {
            continue;
        }
        if let Some(c) = value_to_hir_const(val) {
            ctx.consts.insert(name.clone(), c);
        } else if let Some(rows) = value_to_nested_const_list(val) {
            ctx.nested_consts.insert(name.clone(), rows);
        } else if let Some((def, meta)) =
            value_to_user_fn_def(name, val, timeline, &param_names, &ctx.series)
        {
            ctx.fn_meta.insert(name.clone(), meta);
            ctx.functions.insert(name.clone(), def);
        }
    }

    // Scene anchor properties (`scene.center`, `scene.top_left`, ...) are `Vec2`.
    for &anchor in animatix_core::builtins::members::BOX_POINT_MEMBERS {
        ctx.host_prop_types
            .insert(("scene".to_string(), anchor.to_string()), HirTy::Vec2);
    }
    ctx.host_prop_types
        .insert(("scene".to_string(), "width".to_string()), HirTy::Scalar);
    ctx.host_prop_types
        .insert(("scene".to_string(), "height".to_string()), HirTy::Scalar);

    // Actor anchor points (`actor.top`, `actor.center`, etc.) are `Vec2`.
    for (label, _) in timeline.world.tracks.iter() {
        for &anchor in animatix_core::builtins::members::BOX_POINT_MEMBERS {
            ctx.host_prop_types.insert((label.to_string(), anchor.to_string()), HirTy::Vec2);
        }
    }

    if let Ok(mut program) = compile_modifier_block(&timeline.modifiers, &ctx)
        && !writes_to_object_binding(timeline, &program)
    {
        pre_resolve_host_descs(timeline, &mut program);
        if !has_unresolved_host_read(timeline, &program) {
            return vec![CompiledModifierPlan::Full(Arc::new(program))];
        }
    }

    // Per-segment compilation: retain each VM-eligible statement's compiled
    // program from Pass 2 so no redundant Pass-3 recompilation is needed.
    if timeline.modifiers.len() > 1 {
        let mut segments: Vec<CompiledModifierSegment> = Vec::new();
        let mut pending_ast: Vec<Stmt> = Vec::new();
        let mut ast_defined_vars: HashSet<String> = HashSet::new();
        let mut vm_count = 0usize;

        let flush_ast = |pending: &mut Vec<Stmt>, segments: &mut Vec<CompiledModifierSegment>| {
            if !pending.is_empty() {
                segments.push(CompiledModifierSegment::Ast(std::mem::take(pending)));
            }
        };

        for stmt in &timeline.modifiers {
            let referenced =
                crate::timeline::plan_value::referenced_statement_names(std::slice::from_ref(stmt));
            let depends_on_ast = referenced.iter().any(|n| ast_defined_vars.contains(n));
            let is_top_decl = matches!(stmt, Stmt::LetDecl { .. } | Stmt::StateDecl { .. });
            let compiled = if !depends_on_ast && !is_top_decl {
                compile_modifier_block(std::slice::from_ref(stmt), &ctx).ok().and_then(|mut p| {
                    if writes_to_object_binding(timeline, &p) {
                        return None;
                    }
                    pre_resolve_host_descs(timeline, &mut p);
                    if has_unresolved_host_read(timeline, &p) {
                        return None;
                    }
                    Some(Arc::new(p))
                })
            } else {
                None
            };
            if let Some(program) = compiled {
                flush_ast(&mut pending_ast, &mut segments);
                vm_count += 1;
                segments.push(CompiledModifierSegment::Vm {
                    program,
                    fallback: vec![stmt.clone()],
                });
            } else {
                match stmt {
                    Stmt::LetDecl { name, .. } | Stmt::StateDecl { name, .. } => {
                        ast_defined_vars.insert(name.clone());
                    },
                    Stmt::Assignment { target, .. } | Stmt::ReactiveBinding { target, .. } => {
                        if let Some(seg) = target.first() {
                            match seg {
                                crate::ast::TargetSegment::Static(name)
                                | crate::ast::TargetSegment::Indexed { base: name, .. }
                                | crate::ast::TargetSegment::Wildcard { base: name }
                                | crate::ast::TargetSegment::Slice { base: name, .. } => {
                                    ast_defined_vars.insert(name.clone());
                                },
                            }
                        }
                    },
                    _ => {},
                }
                pending_ast.push(stmt.clone());
            }
        }
        flush_ast(&mut pending_ast, &mut segments);

        if vm_count > 0 {
            return vec![CompiledModifierPlan::Mixed(segments)];
        }
    }

    Vec::new()
}

fn type_annotation_to_hir_ty(ann: &TypeAnnotation) -> Option<HirTy> {
    match ann {
        TypeAnnotation::Unit => Some(HirTy::Unit),
        TypeAnnotation::Num | TypeAnnotation::Duration => Some(HirTy::Scalar),
        TypeAnnotation::Bool => Some(HirTy::Bool),
        TypeAnnotation::Vec2 => Some(HirTy::Vec2),
        TypeAnnotation::Vec3 => Some(HirTy::Vec3),
        TypeAnnotation::Vec4 | TypeAnnotation::Color => Some(HirTy::Vec4),
        TypeAnnotation::Str => Some(HirTy::Str),
        TypeAnnotation::List(inner) => type_annotation_to_hir_ty(inner).and_then(HirTy::list_of),
        _ => None,
    }
}

fn collect_expr_free_idents(
    expr: &Expr,
    bound: &mut Vec<String>,
    free: &mut HashSet<String>,
) -> bool {
    match expr {
        Expr::Num(_)
        | Expr::Duration(_)
        | Expr::Percent(_)
        | Expr::Angle(_)
        | Expr::Bool(_)
        | Expr::Str(_)
        | Expr::Unit
        | Expr::Color(_) => true,
        Expr::Ident(name) => {
            if !bound.iter().any(|b| b == name) {
                free.insert(name.clone());
            }
            true
        },
        Expr::Path(parts) | Expr::QualifiedPath(parts) => {
            if let Some(first) = parts.first()
                && !bound.iter().any(|b| b == first)
            {
                free.insert(first.clone());
            }
            true
        },
        Expr::Closure(params, body) => {
            let saved = bound.len();
            bound.extend(params.iter().cloned());
            let ok = collect_expr_free_idents(body, bound, free);
            bound.truncate(saved);
            ok
        },
        Expr::Field(base, _) => collect_expr_free_idents(base, bound, free),
        Expr::Tuple(items) | Expr::List(items) => {
            items.iter().all(|e| collect_expr_free_idents(e, bound, free))
        },
        Expr::Index(base, idx) => {
            collect_expr_free_idents(base, bound, free)
                && collect_expr_free_idents(idx, bound, free)
        },
        Expr::Unary(_, inner) => collect_expr_free_idents(inner, bound, free),
        Expr::Binary(lhs, _, rhs) => {
            collect_expr_free_idents(lhs, bound, free) && collect_expr_free_idents(rhs, bound, free)
        },
        Expr::Conditional(cond, yes, no) => {
            collect_expr_free_idents(cond, bound, free)
                && collect_expr_free_idents(yes, bound, free)
                && collect_expr_free_idents(no, bound, free)
        },
        Expr::LetChain(bindings, tail) => {
            let saved = bound.len();
            for (name, val) in bindings {
                if !collect_expr_free_idents(val, bound, free) {
                    bound.truncate(saved);
                    return false;
                }
                bound.push(name.clone());
            }
            let ok = collect_expr_free_idents(tail, bound, free);
            bound.truncate(saved);
            ok
        },
        Expr::Call(callee, args) => {
            collect_expr_free_idents(callee, bound, free)
                && args.iter().all(|a| collect_expr_free_idents(&a.value, bound, free))
        },
        _ => false,
    }
}

fn value_to_nested_const_list(val: &Value) -> Option<Vec<TypedList>> {
    let Value::List(rows) = val else {
        return None;
    };
    if rows.is_empty() {
        return None;
    }
    let mut typed_rows = Vec::with_capacity(rows.len());
    let mut expected_ty = None;
    for row in rows.iter() {
        let Value::List(items) = row else {
            return None;
        };
        let typed = crate::timeline::compiler::bridge::list_to_typed_list(items)?;
        let row_ty = typed.ty();
        match expected_ty {
            None => expected_ty = Some(row_ty),
            Some(prev) if prev == row_ty => {},
            Some(_) => return None,
        }
        typed_rows.push(typed);
    }
    Some(typed_rows)
}

fn captured_value_matches_env(captured: &Value, base: Option<&Value>) -> bool {
    let Some(base) = base else {
        return false;
    };
    match (captured, base) {
        (Value::NativeFn(a), Value::NativeFn(b)) => Arc::ptr_eq(a, b),
        (
            Value::RegisteredFn {
                name: na,
                descriptor: da,
                ..
            },
            Value::RegisteredFn {
                name: nb,
                descriptor: db,
                ..
            },
        ) => na == nb && Arc::ptr_eq(da, db),
        (Value::Closure(pa, ba, ca), Value::Closure(pb, bb, cb)) => {
            pa == pb && Arc::ptr_eq(ba, bb) && Arc::ptr_eq(&ca.0, &cb.0)
        },
        (
            Value::UserFn {
                name: na,
                params: pa,
                body: ba,
                ..
            },
            Value::UserFn {
                name: nb,
                params: pb,
                body: bb,
                ..
            },
        ) => na == nb && Arc::ptr_eq(pa, pb) && Arc::ptr_eq(ba, bb),
        (a, b) => a == b,
    }
}

fn value_to_user_fn_def(
    name: &str,
    val: &Value,
    timeline: &Timeline,
    param_names: &HashSet<String>,
    series: &std::collections::HashMap<String, Arc<crate::timeline::evolve::BakedSeries>>,
) -> Option<(UserFnDef, UserFnMeta)> {
    match val {
        Value::Closure(params, body, captures) => {
            let mut bound = params.clone();
            let mut free = HashSet::new();
            if !collect_expr_free_idents(body, &mut bound, &mut free) {
                return None;
            }
            let mut static_captures = Vec::new();
            for ident in &free {
                if let Some(captured_val) = captures.0.get(ident) {
                    if param_names.contains(ident)
                        || series.contains_key(ident)
                        || timeline.frame_written_vars.contains(ident)
                    {
                        return None;
                    }
                    let base_val = timeline
                        .env_base
                        .get(ident)
                        .or_else(|| timeline.env.host_globals_arc().get(ident));
                    if !captured_value_matches_env(captured_val, base_val) {
                        return None;
                    }
                    if let Some(c) = value_to_hir_const(captured_val) {
                        static_captures.push((ident.clone(), c));
                    } else if value_to_nested_const_list(captured_val).is_none()
                        && !matches!(
                            captured_val,
                            Value::Closure(..)
                                | Value::UserFn { .. }
                                | Value::NativeFn(_)
                                | Value::RegisteredFn { .. }
                        )
                    {
                        return None;
                    }
                }
            }
            let def = UserFnDef {
                name: name.to_string(),
                params: params.iter().map(|p| (p.clone(), HirTy::Scalar)).collect(),
                ret_ty: HirTy::Scalar,
                body: Vec::new(),
                tail: Some((**body).clone()),
            };
            let meta = UserFnMeta {
                param_tys: vec![None; params.len()],
                ret_ty: None,
                captures: static_captures,
            };
            Some((def, meta))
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
            if component_scope.is_some() {
                return None;
            }
            let root_source = timeline.env.source_path();
            let is_root_module = match (definition_path.as_deref(), root_source) {
                (None, _) => true,
                (Some(def_p), Some(root_p)) => def_p == root_p,
                (Some(def_p), None) => {
                    def_p == std::path::Path::new("<animatix-memory-root>")
                        || function_context.as_ref().is_some_and(|fc| {
                            fc.modules.len() == 1 && fc.modules.contains_key(def_p)
                        })
                },
            };
            if !is_root_module {
                return None;
            }
            let mut typed_params = Vec::with_capacity(params.len());
            let mut meta_params = Vec::with_capacity(params.len());
            for p in params.iter() {
                if p.default.is_some() {
                    return None;
                }
                let ty = match &p.param_type {
                    Some(ann) => Some(type_annotation_to_hir_ty(ann)?),
                    None => None,
                };
                typed_params.push((p.name.clone(), ty.unwrap_or(HirTy::Scalar)));
                meta_params.push(ty);
            }
            let ret_ty = match return_type {
                Some(ann) => Some(type_annotation_to_hir_ty(ann)?),
                None => None,
            };
            let (fn_body, tail) = match body.last() {
                Some(Stmt::Expr {
                    expr, modifiers, ..
                }) if modifiers.is_empty() => (body[..body.len() - 1].to_vec(), Some(expr.clone())),
                _ => ((**body).clone(), None),
            };
            let def = UserFnDef {
                name: name.to_string(),
                params: typed_params,
                ret_ty: ret_ty.unwrap_or(HirTy::Scalar),
                body: fn_body,
                tail,
            };
            let meta = UserFnMeta {
                param_tys: meta_params,
                ret_ty,
                captures: Vec::new(),
            };
            Some((def, meta))
        },
        _ => None,
    }
}

fn resolve_world_entity(
    world: &crate::timeline::World,
    target: &str,
) -> Option<crate::timeline::EntityId> {
    if let Some(id) = world.get_id(target) {
        return Some(id);
    }
    if target.contains('.') {
        let segments: smallvec::SmallVec<[&str; 4]> = target.split('.').collect();
        if let Some(resolved) = world.resolve_path(&segments) {
            return world.get_id(&resolved);
        }
    }
    None
}

fn subchannel_index(prop: &str) -> Option<u8> {
    match prop {
        "x" | "r" => Some(0),
        "y" | "g" => Some(1),
        "z" | "b" => Some(2),
        "w" | "a" => Some(3),
        _ => None,
    }
}

fn pre_resolve_host_descs(timeline: &Timeline, program: &mut CompiledProgram) {
    let world = &timeline.world;
    for desc in &mut program.host_reads {
        if desc.target.is_empty() {
            continue;
        }
        desc.entity_id = resolve_world_entity(world, &desc.target);
        if let Some(ch) = subchannel_index(&desc.property)
            && let Some((actor_target, parent_prop)) = desc.target.rsplit_once('.')
        {
            desc.parent_entity_id = resolve_world_entity(world, actor_target);
            desc.parent_property_id = super::overrides::resolve_property_id(parent_prop);
            desc.subchannel_idx = Some(ch);
        }
    }
    for desc in &mut program.host_writes {
        let root = desc.target.split('.').next().unwrap_or(&desc.target);
        desc.is_object_binding =
            timeline.env_base.get(root).is_some_and(|v| matches!(v, Value::Object(..)));
        if !desc.is_object_binding
            && let Some(id) = resolve_world_entity(world, &desc.target)
        {
            desc.entity_id = Some(id);
            let canonical_label = world.label(id).unwrap_or(desc.target.as_str());
            desc.needs_env_override =
                Some(timeline.needs_env_override(canonical_label, &desc.property));
        }
    }
}

/// Execute a compiled `always` modifier program via [`CompiledProgram::exec_full`]
/// and [`ModifierVmHost`]. Returns `false` if a required per-frame parameter slot
/// is missing or has an incompatible runtime type (triggering interpreter fallback).
pub(crate) fn execute_compiled_modifier(
    prog: &CompiledProgram,
    time_ms: u64,
    duration_s: f64,
    scene_dimensions: SceneDimensions,
    frame_env: &mut Environment,
    overrides: &mut FrameOverrides,
    geometry: Option<ModifierGeometry<'_>>,
) -> bool {
    VM_SCRATCH.with(|cell| {
        let mut guard = cell.borrow_mut();
        let (f_regs, o_regs) = &mut *guard;

        let f_len = prog.f_reg_count as usize;
        if f_regs.len() < f_len {
            f_regs.resize(f_len, 0.0);
        } else {
            f_regs[..f_len].fill(0.0);
        }

        let o_len = prog.o_reg_count as usize;
        if o_regs.len() < o_len {
            o_regs.resize(o_len, ObjVal::Empty);
        } else {
            for slot in &mut o_regs[..o_len] {
                *slot = ObjVal::Empty;
            }
        }

        let quantized_t_s = time_ms as f64 / 1000.0;
        let env_t_s = frame_env.get_ref("t").map(|v| v.as_num()).unwrap_or(quantized_t_s);
        let t_s = if (env_t_s - quantized_t_s).abs() <= f64::EPSILON
            && let Some(g) = geometry
        {
            let cached = g.timeline.eval_caches.frame_time_s.get();
            if crate::timeline::utils::sample_tick_millis(cached) == time_ms {
                cached
            } else {
                env_t_s
            }
        } else {
            env_t_s
        };

        for slot in &prog.param_slots {
            let r = slot.reg as usize;
            match slot.name.as_str() {
                "t" | "time" => f_regs[r] = t_s,
                "progress" => {
                    f_regs[r] =
                        frame_env.get_ref("progress").map(|v| v.as_num()).unwrap_or_else(|| {
                            if duration_s > 0.0 {
                                (t_s / duration_s).clamp(0.0, 1.0)
                            } else {
                                0.0
                            }
                        });
                },
                "scene_width" => f_regs[r] = scene_dimensions.width as f64,
                "scene_height" => f_regs[r] = scene_dimensions.height as f64,
                name => {
                    let Some(val) = frame_env.get_ref(name) else {
                        return false;
                    };
                    if slot.ty.is_obj() {
                        let obj = value_to_obj_val(val);
                        if matches!(obj, ObjVal::Empty) {
                            return false;
                        }
                        o_regs[r] = obj;
                    } else {
                        let w = slot.ty.f_width() as usize;
                        if !write_value_to_f_regs(val, slot.ty, &mut f_regs[r..r + w]) {
                            return false;
                        }
                    }
                },
            }
        }

        let mut host = ModifierVmHost::new(frame_env, overrides, geometry);
        prog.exec_full(&mut f_regs[..f_len], &mut o_regs[..o_len], &mut host);
        true
    })
}

fn object_path_resolves(timeline: &Timeline, target: &str, property: &str) -> bool {
    let mut parts = target.split('.');
    let Some(root) = parts.next() else {
        return false;
    };
    let Some(mut cur) = timeline.env_base.get(root) else {
        return false;
    };
    for seg in parts {
        match cur {
            Value::Object(_, map) => {
                let Some(next) = map.get(seg) else {
                    return false;
                };
                cur = next;
            },
            _ => return false,
        }
    }
    match cur {
        Value::Object(_, map) => map.contains_key(property),
        Value::Vec2(_) => matches!(property, "x" | "y"),
        Value::Vec3(_) => matches!(property, "x" | "y" | "z"),
        Value::Vec4(_) | Value::Color(_) => {
            matches!(property, "x" | "y" | "z" | "w" | "r" | "g" | "b" | "a")
        },
        _ => false,
    }
}

fn has_unresolved_host_read(timeline: &Timeline, program: &CompiledProgram) -> bool {
    program.host_reads.iter().any(|r| {
        if r.target.contains(".faces.") || r.target.ends_with(".faces") || r.property == "faces" {
            return true;
        }
        if r.entity_id.is_some() || r.parent_entity_id.is_some() || r.target == "scene" {
            return false;
        }
        if object_path_resolves(timeline, &r.target, &r.property)
            || timeline.env_base.contains_key(&format!("{}.{}", r.target, r.property))
            || (r.property.is_empty() && timeline.env_base.contains_key(&r.target))
            || timeline.variable_tracks.contains_key(&r.target)
        {
            return false;
        }
        true
    })
}

fn writes_to_object_binding(timeline: &Timeline, program: &CompiledProgram) -> bool {
    program.host_writes.iter().any(|w| {
        let root = w.target.split('.').next().unwrap_or(&w.target);
        timeline.env_base.get(root).is_some_and(|v| matches!(v, Value::Object(..)))
            || timeline
                .variable_tracks
                .get(root)
                .is_some_and(|t| t.keyframes.values().any(|v| matches!(v, Value::Object(..))))
    })
}

fn has_dynamic_plot_reading_frame_vars(timeline: &Timeline) -> bool {
    if timeline.frame_written_vars.is_empty() {
        return false;
    }
    timeline.world.tracks.iter().any(|(_, id)| {
        timeline
            .world
            .procedural_plot(id)
            .is_some_and(|plot| plot.is_dynamic(&timeline.frame_written_vars))
    })
}

use crate::timeline::compiler::bridge::value_to_hir_ty;

#[inline]
fn value_to_hir_const(val: &Value) -> Option<HirConst> {
    crate::timeline::compiler::bridge::value_to_hir_const_with_options(val, true, false)
}

#[cfg(test)]
mod tests {
    use crate::timeline::tests::build_timeline;
    use crate::timeline::{SceneDimensions, Value};

    #[test]
    fn always_block_compiles_and_executes_on_vm_with_format_and_select() {
        let source = r#"
config { duration: 2s }
dot: Circle, radius: 10, at: (100, 200), opacity: 1.0
label: Text, text: "init", at: (100, 100), opacity: 1.0
always {
    let x = 100.0 + t * 50.0
    dot.at = (x, 200.0)
    dot.opacity = if t >= 1.0 { 0.5 } else { 1.0 }
    let tag = if t >= 1.0 { "late" } else { "early" }
    label.text = format("{}: {:.1}", tag, dot.at.x)
}
"#;
        let timeline = build_timeline(source);
        assert_eq!(
            timeline.compiled_modifiers.len(),
            1,
            "always block should compile to Dual-Rail VM program"
        );

        let dims = SceneDimensions::default();
        let mut overrides = super::FrameOverrides::new();
        let mut env = timeline.build_frame_env(500, dims, &overrides);
        for prog in &timeline.modifier_programs {
            timeline
                .apply_modifier_program(prog, 500, dims, &mut env, &mut overrides)
                .expect("execute at 500ms");
        }
        assert_eq!(overrides.get_value(&timeline, "dot", "at"), Some(&Value::Vec2([125.0, 200.0])));
        assert_eq!(overrides.get_value(&timeline, "dot", "opacity"), Some(&Value::Num(1.0)));
        assert_eq!(
            overrides.get_value(&timeline, "label", "text"),
            Some(&Value::Str("early: 125.0".to_string()))
        );

        let mut overrides_late = super::FrameOverrides::new();
        let mut env_late = timeline.build_frame_env(1500, dims, &overrides_late);
        for prog in &timeline.modifier_programs {
            timeline
                .apply_modifier_program(prog, 1500, dims, &mut env_late, &mut overrides_late)
                .expect("execute at 1500ms");
        }
        assert_eq!(
            overrides_late.get_value(&timeline, "dot", "at"),
            Some(&Value::Vec2([175.0, 200.0]))
        );
        assert_eq!(overrides_late.get_value(&timeline, "dot", "opacity"), Some(&Value::Num(0.5)));
        assert_eq!(
            overrides_late.get_value(&timeline, "label", "text"),
            Some(&Value::Str("late: 175.0".to_string()))
        );
    }

    #[test]
    fn pure_closure_and_constant_indexed_target_compile_to_full_vm() {
        let source = r#"
config { duration: 2s }
let smooth = (u) => u^2 * (3 - 2 * u)
#0s
  for i in range(0, 3) {
      cell[i]: Circle, radius: 10, at: (100 + i * 40, 200), opacity: 1.0
      always {
          let u = clamp(t / 2.0, 0.0, 1.0)
          cell[i].opacity = smooth(u)
      }
  }
"#;
        let timeline = build_timeline(source);
        assert!(
            matches!(
                timeline.compiled_modifiers.as_slice(),
                [super::CompiledModifierPlan::Full(_)]
            ),
            "expected pure closure + constant-indexed targets to compile to Full VM plan, got {:?}",
            timeline.compiled_modifiers.len()
        );
        let dims = SceneDimensions::default();
        let mut overrides = super::FrameOverrides::new();
        let mut env = timeline.build_frame_env(1000, dims, &overrides);
        for prog in &timeline.modifier_programs {
            timeline
                .apply_modifier_program(prog, 1000, dims, &mut env, &mut overrides)
                .expect("execute at 1000ms");
        }
        assert_eq!(overrides.get_value(&timeline, "cell__0", "opacity"), Some(&Value::Num(0.5)));
        assert_eq!(overrides.get_value(&timeline, "cell__2", "opacity"), Some(&Value::Num(0.5)));
    }

    #[test]
    fn mixed_vm_and_ast_fallback_executes_both_segments() {
        let source = r#"
config { duration: 2s }
let data = {1.0, 2.0, 3.0}
#0s
  a: Circle, radius: 10, at: (100, 100), opacity: 1.0
  b: Circle, radius: 10, at: (200, 100), opacity: 1.0
  always {
      a.opacity = clamp(t / 2.0, 0.0, 1.0)
  }
  always {
      let doubled = list_map(data, (v) => v * t)
      b.opacity = clamp(doubled[0] / 2.0, 0.0, 1.0)
  }
"#;
        let timeline = build_timeline(source);
        assert!(
            matches!(
                timeline.compiled_modifiers.as_slice(),
                [super::CompiledModifierPlan::Mixed(segs)]
                    if segs.iter().any(|s| matches!(s, super::CompiledModifierSegment::Vm { .. }))
                    && segs.iter().any(|s| matches!(s, super::CompiledModifierSegment::Ast(_)))
            ),
            "expected Mixed VM + AST plan, got {:?}",
            timeline.compiled_modifiers.len()
        );
        let dims = SceneDimensions::default();
        let mut overrides = super::FrameOverrides::new();
        let mut env = timeline.build_frame_env(1000, dims, &overrides);
        for prog in &timeline.modifier_programs {
            timeline
                .apply_modifier_program(prog, 1000, dims, &mut env, &mut overrides)
                .expect("execute at 1000ms");
        }
        assert_eq!(overrides.get_value(&timeline, "a", "opacity"), Some(&Value::Num(0.5)));
        assert_eq!(overrides.get_value(&timeline, "b", "opacity"), Some(&Value::Num(0.5)));
    }

    #[test]
    fn zero_clone_nested_user_fn_and_closure_memo_isolate_scopes_and_frames() {
        let source = r#"
config { duration: 2s }
fn inner(v: Num) -> Num {
    let x = v * 10.0
    for _k in range(0, 1) {
        let z = 999.0
    }
    x
}
fn outer(v: Num) -> Num {
    let x = v + 1.0
    let y = inner(v)
    x + y
}
let f = (u) => list_map({0.0, 1.0}, (k) => outer(u))
#0s
  dot: Circle, radius: 10, at: (100, 100), opacity: 1.0
  always {
      let xs = f(t)
      let ys = f(t)
      dot.opacity = clamp((xs[0] + ys[1]) / 100.0, 0.0, 1.0)
  }
"#;
        let timeline = build_timeline(source);
        let dims = SceneDimensions::default();
        for (ms, expected_t) in [(500u64, 0.5f64), (1500u64, 1.5f64)] {
            let mut overrides = super::FrameOverrides::new();
            let mut env = timeline.build_frame_env(ms, dims, &overrides);
            for prog in &timeline.modifier_programs {
                timeline
                    .apply_modifier_program(prog, ms, dims, &mut env, &mut overrides)
                    .expect("execute");
            }
            let expected = ((2.0 * (11.0 * expected_t + 1.0)) / 100.0).clamp(0.0, 1.0);
            let actual = match overrides.get_value(&timeline, "dot", "opacity") {
                Some(Value::Num(v)) => *v,
                other => panic!("unexpected opacity {other:?}"),
            };
            assert!(
                (actual - expected).abs() < 1e-9,
                "at {ms}ms expected {expected}, got {actual}"
            );
        }
    }

    fn assert_values_close(ctx: &str, vm: Option<&Value>, ast: Option<&Value>) {
        match (vm, ast) {
            (Some(Value::Num(a)), Some(Value::Num(b))) => {
                assert!(
                    (a.is_nan() && b.is_nan()) || (a - b).abs() < 1e-6,
                    "{ctx}: vm={a} vs ast={b}"
                );
            },
            (Some(Value::Vec2(a)), Some(Value::Vec2(b))) => {
                for i in 0..2 {
                    assert!((a[i] - b[i]).abs() < 1e-5, "{ctx}[{i}]: vm={} vs ast={}", a[i], b[i]);
                }
            },
            (a, b) => assert_eq!(a, b, "{ctx}: vm={a:?} vs ast={b:?}"),
        }
    }

    #[test]
    fn bar_chart_race_compiles_to_full_vm_and_matches_ast() {
        let source = r#"
config { theme: "studio", appearance: dark, canvas: (960, 540), duration: 8 }
let smooth = (u) => u^2 * (3 - 2 * u)
let soft_gt = (a, b) => 1 / (1 + exp(-(a - b) * 2.0))
let names = {"Python", "TypeScript", "Rust", "Go", "C++", "Swift", "Zig"}
let bar_colors = {#38bdf8, #818cf8, #fb923c, #34d399, #f472b6, #fbbf24, #a78bfa}
let tracks = {
  {62, 74, 86, 98, 112},
  {38, 56, 78, 96, 108},
  {14, 30, 58, 92, 124},
  {34, 48, 62, 74, 86},
  {54, 58, 61, 64, 68},
  {28, 36, 44, 52, 59},
  {6, 12, 26, 48, 72}
}
fn sample5(u: Num, k) -> Num {
  let s = clamp(u, 0, 1) * 4
  k[0]
    + (k[1] - k[0]) * smooth(clamp(s, 0, 1))
    + (k[2] - k[1]) * smooth(clamp(s - 1, 0, 1))
    + (k[3] - k[2]) * smooth(clamp(s - 2, 0, 1))
    + (k[4] - k[3]) * smooth(clamp(s - 3, 0, 1))
}
let all_vals = (u) => list_map(tracks, (k) => sample5(u, k))
let max_of = (vals) => list_max(vals) * 1.06
let rank_of = (vals, vi) => sum(list_map(vals, (v) => soft_gt(v, vi))) - 0.5
let plot_left = 152
let plot_width = 620
let row_top = 128
let row_pitch = 52
let bar_h = 34
#0s
  for g in range(0, 5) {
    let gx = plot_left + g * (plot_width / 4)
    tick[g]: Text("0"), at: (gx, 92), font_size: 12
    always {
      let u = clamp((t - 0.4) / 6.8, 0, 1)
      let tv = round(((max_of(all_vals(u)) * g) / 4) / 5) * 5
      tick[g] = "{tv:.0}"
    }
  }
  for i in range(0, 7) {
    let y0 = row_top + i * row_pitch
    label[i]: Text(names[i]), at: (plot_left - 16, y0), font_size: 16
    bar[i]: Rect((120, bar_h)), at: (plot_left + 60, y0), color: bar_colors[i]
    readout[i]: Text("0"), at: (plot_left + 132, y0), font_size: 14
    always {
      let u = clamp((t - 0.4) / 6.8, 0, 1)
      let vals = all_vals(u)
      let v = vals[i]
      let y = row_top + rank_of(vals, v) * row_pitch
      let w = max(24, (v / max_of(vals)) * plot_width)
      label[i].at = (plot_left - 16, y)
      bar[i].size = (w, bar_h)
      bar[i].at = (plot_left + w * 0.5, y)
      readout[i].at = (plot_left + w + 12, y)
      readout[i] = "{v:.0}"
    }
  }
"#;
        let virtual_path = std::path::PathBuf::from("virtual_bar_chart_race.amx");
        let mut graph = animatix_syntax::module::ModuleGraph::new()
            .with_source_access(animatix_syntax::module::SourceAccess::SourcesOnly);
        graph.add_source(virtual_path.clone(), source);
        let loaded = graph
            .load_program(&virtual_path)
            .expect("load virtual bar_chart_race via ModuleGraph");
        let expanded = loaded.expand_components().expect("expand virtual bar_chart_race");
        let graph_report = crate::timeline::Timeline::build_with_options(
            &expanded.statements,
            &loaded.namespaces,
            crate::timeline::BuildOptions::default()
                .with_function_context(&loaded.function_context)
                .with_expanded(&expanded),
        );
        assert_eq!(
            graph_report.output.compiled_modifier_mode(),
            "full_vm",
            "ModuleGraph-loaded bar_chart_race fixture should compile to full_vm"
        );

        let timeline = build_timeline(source);
        assert_eq!(
            timeline.compiled_modifier_mode(),
            "full_vm",
            "bar-chart-race.amx should compile to full_vm"
        );
        let dims = SceneDimensions::default();
        for ms in [0u64, 400, 1700, 3800, 7200, 8000] {
            let mut vm_ov = super::FrameOverrides::new();
            let mut vm_env = timeline.build_frame_env(ms, dims, &vm_ov);
            for prog in &timeline.modifier_programs {
                timeline
                    .apply_modifier_program(prog, ms, dims, &mut vm_env, &mut vm_ov)
                    .expect("execute vm");
            }
            let mut ast_ov = super::FrameOverrides::new();
            let mut ast_env = timeline.build_frame_env(ms, dims, &ast_ov);
            for prog in &timeline.modifier_programs {
                super::super::fallback::execute_stmts_with_geometry(
                    &prog.statements,
                    &mut ast_env,
                    &mut ast_ov,
                    Some(super::ModifierGeometry {
                        timeline: &timeline,
                        time_ms: ms,
                        dimensions: dims,
                    }),
                )
                .expect("ast fallback execution succeeds");
            }
            for i in 0..5 {
                let target = format!("tick__{i}");
                assert_values_close(
                    &format!("{ms}ms {target}.text"),
                    vm_ov.get_value(&timeline, &target, "text"),
                    ast_ov.get_value(&timeline, &target, "text"),
                );
            }
            for i in 0..7 {
                for prop in ["at", "size"] {
                    let target = format!("bar__{i}");
                    assert_values_close(
                        &format!("{ms}ms {target}.{prop}"),
                        vm_ov.get_value(&timeline, &target, prop),
                        ast_ov.get_value(&timeline, &target, prop),
                    );
                }
                let lbl = format!("label__{i}");
                assert_values_close(
                    &format!("{ms}ms {lbl}.at"),
                    vm_ov.get_value(&timeline, &lbl, "at"),
                    ast_ov.get_value(&timeline, &lbl, "at"),
                );
                for prop in ["at", "text"] {
                    let rd = format!("readout__{i}");
                    assert_values_close(
                        &format!("{ms}ms {rd}.{prop}"),
                        vm_ov.get_value(&timeline, &rd, prop),
                        ast_ov.get_value(&timeline, &rd, prop),
                    );
                }
            }
        }
    }

    #[test]
    fn short_circuit_and_select_isolate_fused_map_loops() {
        let source = r#"
config { duration: 2s }
let xs = {1.0, 2.0, 3.0}
let score = (vals) => sum(list_map(vals, (v) => v * 2.0))
#0s
  dot: Circle, radius: 10, at: (100, 100), opacity: 1.0
  flag: Circle, radius: 10, at: (200, 100), opacity: 1.0
  always {
      dot.opacity = if t < 1.0 { clamp(score(xs) / 20.0, 0.0, 1.0) } else { 0.25 }
      flag.opacity = if t >= 1.0 && score(xs) > 10.0 { 0.8 } else { 0.1 }
  }
"#;
        let timeline = build_timeline(source);
        assert_eq!(timeline.compiled_modifier_mode(), "full_vm");
        let dims = SceneDimensions::default();
        for (ms, exp_dot, exp_flag) in [(500u64, 0.6, 0.1), (1500u64, 0.25, 0.8)] {
            let mut ov = super::FrameOverrides::new();
            let mut env = timeline.build_frame_env(ms, dims, &ov);
            for prog in &timeline.modifier_programs {
                timeline.apply_modifier_program(prog, ms, dims, &mut env, &mut ov).expect("vm");
            }
            assert_values_close(
                &format!("{ms}ms dot.opacity"),
                ov.get_value(&timeline, "dot", "opacity"),
                Some(&Value::Num(exp_dot)),
            );
            assert_values_close(
                &format!("{ms}ms flag.opacity"),
                ov.get_value(&timeline, "flag", "opacity"),
                Some(&Value::Num(exp_flag)),
            );
        }
    }

    #[test]
    fn list_min_max_propagate_nan_and_handle_negatives() {
        use super::{Arc, TypedList};
        assert!(
            TypedList::Scalar(Arc::from(vec![f64::NAN, 1.0]))
                .min_scalar()
                .is_some_and(f64::is_nan)
        );
        assert!(
            TypedList::Scalar(Arc::from(vec![1.0, f64::NAN]))
                .max_scalar()
                .is_some_and(f64::is_nan)
        );
        let source = r#"
config { duration: 2s }
let negs = {-5.0, -2.0, -9.0}
#0s
  a: Circle, radius: 10, at: (0, 0), opacity: 1.0
  b: Circle, radius: 10, at: (0, 0), opacity: 1.0
  c: Circle, radius: 10, at: (0, 0), opacity: 1.0
  d: Circle, radius: 10, at: (0, 0), opacity: 1.0
  always {
      let empty_vals = {}
      a.opacity = list_min(negs)
      b.opacity = list_max(negs)
      c.opacity = list_min({-1.0, list_min(empty_vals), 3.0})
      d.opacity = list_max({-1.0, list_max(empty_vals), 3.0})
  }
"#;
        let timeline = build_timeline(source);
        assert_eq!(timeline.compiled_modifier_mode(), "full_vm");
        let dims = SceneDimensions::default();
        let mut ov = super::FrameOverrides::new();
        let mut env = timeline.build_frame_env(500, dims, &ov);
        for prog in &timeline.modifier_programs {
            timeline.apply_modifier_program(prog, 500, dims, &mut env, &mut ov).expect("vm");
        }
        assert_eq!(ov.get_value(&timeline, "a", "opacity"), Some(&Value::Num(-9.0)));
        assert_eq!(ov.get_value(&timeline, "b", "opacity"), Some(&Value::Num(-2.0)));
        assert!(
            matches!(ov.get_value(&timeline, "c", "opacity"), Some(Value::Num(v)) if v.is_nan())
        );
        assert!(
            matches!(ov.get_value(&timeline, "d", "opacity"), Some(Value::Num(v)) if v.is_nan())
        );
    }
}
