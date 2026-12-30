//! Direct-AST fallback executor for modifier (`always`) statements.
//!
//! Used when a modifier block contains dynamic constructs not lowered by the
//! strict Dual-Rail VM compiler (`timeline::compiler` + `timeline::vm`).
//! Expression evaluation delegates directly to `evaluate_expr_with_points`.

use super::block::{ModifierBlock, TargetKind, classify_target};
use super::geometry::{FrameGeometry, ModifierGeometry};
use super::overrides::{ModifierOverrides, OverrideSink, resolve_property_id};
use crate::ast::{AssignOp, Expr, LoopPattern, MatchPattern, Stmt, TargetSegment};
use crate::timeline::frame_env::apply_override_incremental;
use crate::timeline::utils::evaluate_expr_with_points;
use crate::timeline::{EntityId, Environment, EvalError, Value};

thread_local! {
    static OVERRIDE_LABEL: std::cell::RefCell<String> =
        std::cell::RefCell::new(String::with_capacity(64));
}

enum StmtFlow {
    Continue,
    Return,
}

/// Execute a validated [`ModifierBlock`] directly against a frame environment.
pub fn execute_modifier_block(
    block: &ModifierBlock,
    frame_env: &mut Environment,
    overrides: &mut ModifierOverrides,
) -> Result<(), EvalError> {
    execute_stmts_with_geometry(&block.statements, frame_env, overrides, None)
}

/// Execute modifier AST statements directly into any [`OverrideSink`].
pub(crate) fn execute_stmts_with_geometry<S: OverrideSink + ?Sized>(
    stmts: &[Stmt],
    frame_env: &mut Environment,
    overrides: &mut S,
    geometry: Option<ModifierGeometry<'_>>,
) -> Result<(), EvalError> {
    let mut locals = Vec::new();
    let _ = execute_block(stmts, &mut locals, frame_env, overrides, geometry)?;
    Ok(())
}

fn execute_block<'a, S: OverrideSink + ?Sized>(
    stmts: &'a [Stmt],
    locals: &mut Vec<&'a str>,
    frame_env: &mut Environment,
    overrides: &mut S,
    geometry: Option<ModifierGeometry<'_>>,
) -> Result<StmtFlow, EvalError> {
    for stmt in stmts {
        if let StmtFlow::Return = execute_stmt(stmt, locals, frame_env, overrides, geometry)? {
            return Ok(StmtFlow::Return);
        }
    }
    Ok(StmtFlow::Continue)
}

fn execute_stmt<'a, S: OverrideSink + ?Sized>(
    stmt: &'a Stmt,
    locals: &mut Vec<&'a str>,
    frame_env: &mut Environment,
    overrides: &mut S,
    geometry: Option<ModifierGeometry<'_>>,
) -> Result<StmtFlow, EvalError> {
    match stmt {
        Stmt::Comment(..) => Ok(StmtFlow::Continue),
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            ..
        } => {
            execute_assignment(
                target, property, *op, value, locals, frame_env, overrides, geometry,
            )?;
            Ok(StmtFlow::Continue)
        },
        Stmt::LetDecl { name, value, .. } => {
            let val = eval_expr(value, frame_env, geometry, overrides)?;
            locals.push(name.as_str());
            frame_env.set(name, val);
            Ok(StmtFlow::Continue)
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            let cond = eval_expr(condition, frame_env, geometry, overrides)?;
            let branch = if cond.is_truthy() {
                then_branch.as_slice()
            } else {
                else_branch.as_deref().unwrap_or(&[])
            };
            let saved = locals.len();
            let res = execute_block(branch, locals, frame_env, overrides, geometry);
            locals.truncate(saved);
            res
        },
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            let scrutinee_val = eval_expr(scrutinee, frame_env, geometry, overrides)?;
            for (pat, body) in arms {
                if match_pattern(&scrutinee_val, pat) {
                    let saved = locals.len();
                    let res = execute_block(body, locals, frame_env, overrides, geometry);
                    locals.truncate(saved);
                    return res;
                }
            }
            Ok(StmtFlow::Continue)
        },
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            ..
        } => {
            let iter_val = eval_expr(iterable, frame_env, geometry, overrides)?;
            let mut returned = false;
            execute_loop(frame_env, var, index_var.as_deref(), iter_val, |env, _| {
                if returned {
                    return Ok(());
                }
                let saved = locals.len();
                insert_loop_locals(locals, var, index_var.as_deref());
                let res = execute_block(body, locals, env, overrides, geometry);
                locals.truncate(saved);
                if let StmtFlow::Return = res? {
                    returned = true;
                }
                Ok(())
            })?;
            Ok(if returned {
                StmtFlow::Return
            } else {
                StmtFlow::Continue
            })
        },
        Stmt::Block { body, .. } => {
            let saved = locals.len();
            let res = execute_block(body, locals, frame_env, overrides, geometry);
            locals.truncate(saved);
            res
        },
        Stmt::Return { .. } => Ok(StmtFlow::Return),
        Stmt::Expr { expr, .. } => {
            let _ = eval_expr(expr, frame_env, geometry, overrides)?;
            Ok(StmtFlow::Continue)
        },
        _ => Err(EvalError::UnsupportedConstruct(
            "unsupported statement in modifier block".into(),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_assignment<'a, S: OverrideSink + ?Sized>(
    target: &[TargetSegment],
    property: &'a str,
    op: AssignOp,
    value: &Expr,
    locals: &mut Vec<&'a str>,
    frame_env: &mut Environment,
    overrides: &mut S,
    geometry: Option<ModifierGeometry<'_>>,
) -> Result<(), EvalError> {
    if op != AssignOp::Set {
        return Err(EvalError::UnsupportedConstruct(
            "compound assignment is not allowed in `always` blocks".into(),
        ));
    }
    if target.is_empty() {
        let val = eval_expr(value, frame_env, geometry, overrides)?;
        locals.push(property);
        frame_env.set(property, val);
        return Ok(());
    }
    if target.iter().any(TargetSegment::is_broadcast) {
        return Err(EvalError::UnsupportedConstruct(
            "broadcast target is not allowed in `always` blocks".into(),
        ));
    }
    match classify_target(target) {
        Some(TargetKind::Static(parts)) => {
            let target_key = parts.join(".");
            let val =
                eval_property_assign_value(property, value, locals, frame_env, geometry, overrides)
                    .map_err(|e| e.at_modifier_assignment(&target_key, property))?;
            write_static_override(frame_env, overrides, &target_key, property, val, geometry);
            Ok(())
        },
        Some(TargetKind::Indexed {
            base,
            index_position,
            index,
        }) => {
            let with_target = |e: EvalError| e.at_modifier_assignment(&base, property);
            let val =
                eval_property_assign_value(property, value, locals, frame_env, geometry, overrides)
                    .map_err(with_target)?;
            let idx_val = eval_expr(index, frame_env, geometry, overrides).map_err(with_target)?;
            if let Some(idx) = modifier_index(&base, idx_val) {
                write_indexed_override(
                    frame_env,
                    overrides,
                    &base,
                    index_position,
                    idx,
                    property,
                    val,
                    geometry,
                );
            }
            Ok(())
        },
        None => Err(EvalError::UnsupportedConstruct(
            "unsupported assignment target in modifier block".into(),
        )),
    }
}

fn eval_property_assign_value<S: OverrideSink + ?Sized>(
    property: &str,
    value: &Expr,
    locals: &[&str],
    env: &Environment,
    geometry: Option<ModifierGeometry<'_>>,
    overrides: &S,
) -> Result<Value, EvalError> {
    if let Expr::Ident(name) = value
        && !locals.contains(&name.as_str())
        && let Some(desc) = animatix_core::property::descriptor(property)
        && let Some(variants) = desc.authored_type.enum_variants()
        && variants.contains(&name.as_str())
    {
        return Ok(Value::Str(name.clone()));
    }
    eval_expr(value, env, geometry, overrides)
}

fn eval_expr<S: OverrideSink + ?Sized>(
    expr: &Expr,
    env: &Environment,
    geometry: Option<ModifierGeometry<'_>>,
    overrides: &S,
) -> Result<Value, EvalError> {
    let Some(geometry) = geometry else {
        return evaluate_expr_with_points(expr, env, None);
    };
    let frame_geometry = FrameGeometry::new(
        geometry.timeline,
        geometry.time_ms,
        geometry.dimensions,
        overrides.as_frame_overrides_ref(),
    );
    evaluate_expr_with_points(expr, env, Some(&frame_geometry))
}

pub(crate) fn match_pattern(scrutinee: &Value, pat: &MatchPattern) -> bool {
    match pat {
        MatchPattern::Wildcard => true,
        MatchPattern::Num(n) => matches!(scrutinee, Value::Num(v) if *v == *n),
        MatchPattern::Str(s) => matches!(scrutinee, Value::Str(v) if v == s),
        MatchPattern::Bool(b) => matches!(scrutinee, Value::Bool(v) if *v == *b),
        MatchPattern::Range(lo, hi) => {
            let (MatchPattern::Num(lo_v), MatchPattern::Num(hi_v)) = (lo.as_ref(), hi.as_ref())
            else {
                return false;
            };
            matches!(scrutinee, Value::Num(v) if *v >= *lo_v && *v <= *hi_v)
        },
        MatchPattern::Or(pats) => pats.iter().any(|p| match_pattern(scrutinee, p)),
        MatchPattern::Tuple(pats) => {
            if pats.is_empty() {
                return true;
            }
            match scrutinee {
                Value::List(items) if items.len() >= pats.len() => {
                    pats.iter().zip(items.iter()).all(|(p, v)| match_pattern(v, p))
                },
                Value::Vec2([x, y]) if pats.len() == 2 => {
                    match_pattern(&Value::Num(*x), &pats[0])
                        && match_pattern(&Value::Num(*y), &pats[1])
                },
                Value::Vec3([x, y, z]) if pats.len() == 3 => {
                    match_pattern(&Value::Num(*x), &pats[0])
                        && match_pattern(&Value::Num(*y), &pats[1])
                        && match_pattern(&Value::Num(*z), &pats[2])
                },
                Value::Vec4([x, y, z, w]) if pats.len() == 4 => {
                    match_pattern(&Value::Num(*x), &pats[0])
                        && match_pattern(&Value::Num(*y), &pats[1])
                        && match_pattern(&Value::Num(*z), &pats[2])
                        && match_pattern(&Value::Num(*w), &pats[3])
                },
                _ => false,
            }
        },
    }
}

fn write_static_override<S: OverrideSink + ?Sized>(
    env: &mut Environment,
    overrides: &mut S,
    target_key: &str,
    property: &str,
    value: Value,
    geometry: Option<ModifierGeometry<'_>>,
) {
    let mut effective_property: std::borrow::Cow<'_, str> = std::borrow::Cow::Borrowed(property);
    let mut resolved_entity: Option<EntityId> = None;
    let label = if let Some((root, rest)) = target_key.split_once('.') {
        if env.is_object_binding(root) {
            let path: Vec<_> = rest.split('.').map(str::to_string).collect();
            if env.set_object_path(&path, root, property, value.clone()) {
                return;
            }
        }
        geometry.and_then(|geometry| {
            let world = &geometry.timeline.world;
            if let Some(id) = world.get_id(target_key) {
                resolved_entity = Some(id);
                return None;
            }
            let segments: smallvec::SmallVec<[&str; 4]> =
                std::iter::once(root).chain(rest.split('.')).collect();
            if let Some(resolved) = world.resolve_path(&segments) {
                resolved_entity = world.get_id(&resolved);
                return Some(resolved);
            }
            if segments.len() >= 2 && segments.last() == Some(&"view") {
                let prefix = &segments[..segments.len() - 1];
                let space_label = (prefix.len() == 1 && world.get_id(prefix[0]).is_some())
                    .then(|| prefix[0].to_string())
                    .or_else(|| world.resolve_path(prefix));
                if let Some(space_label) = space_label
                    && let Some(id) = world.get_id(&space_label)
                    && world.spatial_role(id) == animatix_core::spatial::SpatialRole::Space
                {
                    resolved_entity = Some(id);
                    effective_property = std::borrow::Cow::Owned(format!("view.{property}"));
                    return Some(space_label);
                }
            }
            None
        })
    } else {
        if env.is_object_binding(target_key)
            && env.set_object_field(target_key, property, value.clone())
        {
            return;
        }
        resolved_entity = geometry.and_then(|g| g.timeline.world.get_id(target_key));
        None
    };
    let target = label.as_deref().unwrap_or(target_key);
    let world = geometry.map(|g| g.timeline.world.as_ref());
    let prop_id = resolve_property_id(&effective_property);
    overrides.record_resolved(world, resolved_entity, target, prop_id, &effective_property, &value);
    if geometry.is_none_or(|g| g.timeline.needs_env_override(target, &effective_property)) {
        apply_override_incremental(env, target, &effective_property, None, value);
    }
}

fn modifier_index(base: &str, index: Value) -> Option<usize> {
    match index {
        Value::Num(n)
            if n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n < (usize::MAX as f64) =>
        {
            Some(n as usize)
        },
        Value::Num(n) => {
            tracing::warn!("Array index for '{base}' must be a non-negative integer, got {n}");
            None
        },
        other => {
            tracing::warn!("Array index for '{base}' must evaluate to a number, got {other:?}");
            None
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn write_indexed_override<S: OverrideSink + ?Sized>(
    env: &mut Environment,
    overrides: &mut S,
    base: &str,
    index_position: usize,
    index: usize,
    property: &str,
    value: Value,
    geometry: Option<ModifierGeometry<'_>>,
) {
    OVERRIDE_LABEL.with_borrow_mut(|label_buf| {
        label_buf.clear();
        use std::fmt::Write;
        for (position, segment) in base.split('.').enumerate() {
            if position > 0 {
                label_buf.push('.');
            }
            if position == index_position {
                let _ = write!(label_buf, "{segment}__{index}");
            } else {
                label_buf.push_str(segment);
            }
        }
        let world = geometry.map(|g| g.timeline.world.as_ref());
        if let Some(world) = world {
            let direct_or_resolved = if let Some(entity_id) = world.get_id(label_buf) {
                Some((std::borrow::Cow::Borrowed(label_buf.as_str()), entity_id))
            } else if label_buf.contains('.') {
                let segments: smallvec::SmallVec<[&str; 4]> = label_buf.split('.').collect();
                world.resolve_path(&segments).and_then(|resolved| {
                    world.get_id(&resolved).map(|id| (std::borrow::Cow::Owned(resolved), id))
                })
            } else {
                None
            };
            if let Some((target, entity_id)) = direct_or_resolved {
                let prop_id = resolve_property_id(property);
                overrides.record_resolved(
                    Some(world),
                    Some(entity_id),
                    &target,
                    prop_id,
                    property,
                    &value,
                );
                if geometry.is_none_or(|g| g.timeline.needs_env_override(&target, property)) {
                    apply_override_incremental(env, &target, property, None, value);
                }
                return;
            }
            if let Some(space_raw) = label_buf.strip_suffix(".view")
                && let Some((space_label, entity_id)) = world
                    .get_id(space_raw)
                    .map(|id| (std::borrow::Cow::Borrowed(space_raw), id))
                    .or_else(|| {
                        space_raw.contains('.').then(|| {
                            let segments: smallvec::SmallVec<[&str; 4]> =
                                space_raw.split('.').collect();
                            world.resolve_path(&segments).and_then(|r| {
                                world.get_id(&r).map(|id| (std::borrow::Cow::Owned(r), id))
                            })
                        })?
                    })
                && world.spatial_role(entity_id) == animatix_core::spatial::SpatialRole::Space
            {
                let sub_prop = format!("view.{property}");
                let prop_id = resolve_property_id(&sub_prop);
                overrides.record_resolved(
                    Some(world),
                    Some(entity_id),
                    &space_label,
                    prop_id,
                    &sub_prop,
                    &value,
                );
                if geometry.is_none_or(|g| g.timeline.needs_env_override(&space_label, &sub_prop)) {
                    apply_override_incremental(env, &space_label, &sub_prop, None, value);
                }
                return;
            }
        }
        let prop_id = resolve_property_id(property);
        overrides.record_resolved(world, None, label_buf, prop_id, property, &value);
        if geometry.is_none_or(|g| g.timeline.needs_env_override(label_buf, property)) {
            apply_override_incremental(env, label_buf, property, None, value);
        }
    });
}

fn execute_loop(
    env: &mut Environment,
    pattern: &LoopPattern,
    index_var: Option<&str>,
    iterable: Value,
    mut body: impl FnMut(&mut Environment, usize) -> Result<(), EvalError>,
) -> Result<(), EvalError> {
    let scope = crate::timeline::env::LoopScope::capture(env, pattern, index_var);
    let mut step = |(index, value)| {
        if index >= 100_000 {
            return Err(EvalError::TypeMismatch("for-loop exceeded 100,000 iterations".into()));
        }
        bind_loop_var(env, pattern, value);
        if let Some(name) = index_var {
            env.set(name, Value::Num(index as f64));
        }
        body(env, index)
    };
    let result = match iterable {
        Value::List(list) => list.iter().cloned().enumerate().try_for_each(&mut step),
        Value::Vec2(v) => v.into_iter().map(Value::Num).enumerate().try_for_each(&mut step),
        Value::Vec3(v) => v.into_iter().map(Value::Num).enumerate().try_for_each(&mut step),
        Value::Vec4(v) => v.into_iter().map(Value::Num).enumerate().try_for_each(&mut step),
        other => step((0, other)),
    };
    scope.restore(env);
    result
}

fn insert_loop_locals<'a>(
    locals: &mut Vec<&'a str>,
    pattern: &'a LoopPattern,
    index_var: Option<&'a str>,
) {
    match pattern {
        LoopPattern::Single(name) => {
            locals.push(name.as_str());
        },
        LoopPattern::Tuple(names) => {
            for name in names {
                locals.push(name.as_str());
            }
        },
    }
    if let Some(idx) = index_var {
        locals.push(idx);
    }
}

pub(crate) fn bind_loop_var(frame_env: &mut Environment, pattern: &LoopPattern, value: Value) {
    match pattern {
        LoopPattern::Single(name) => {
            frame_env.set(name, value);
        },
        LoopPattern::Tuple(names) => match value {
            Value::List(items) => {
                for (name, item) in names.iter().zip(items.iter()) {
                    frame_env.set(name, item.clone());
                }
            },
            Value::Vec2([x, y]) if names.len() == 2 => {
                frame_env.set(&names[0], Value::Num(x));
                frame_env.set(&names[1], Value::Num(y));
            },
            Value::Vec3([x, y, z]) if names.len() == 3 => {
                frame_env.set(&names[0], Value::Num(x));
                frame_env.set(&names[1], Value::Num(y));
                frame_env.set(&names[2], Value::Num(z));
            },
            Value::Vec4([x, y, z, w]) if names.len() == 4 => {
                frame_env.set(&names[0], Value::Num(x));
                frame_env.set(&names[1], Value::Num(y));
                frame_env.set(&names[2], Value::Num(z));
                frame_env.set(&names[3], Value::Num(w));
            },
            Value::Color([r, g, b, a]) if names.len() == 4 => {
                frame_env.set(&names[0], Value::Num(r));
                frame_env.set(&names[1], Value::Num(g));
                frame_env.set(&names[2], Value::Num(b));
                frame_env.set(&names[3], Value::Num(a));
            },
            _ => {
                if let Some(name) = names.first() {
                    frame_env.set(name, value);
                }
            },
        },
    }
}
