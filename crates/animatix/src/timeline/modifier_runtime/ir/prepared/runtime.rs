use std::sync::Arc;

use animatix_core::property::PropertyId;
use smallvec::SmallVec;

use super::super::exec::{
    evaluate, execute_loop, execute_stmt, modifier_index, write_indexed_override,
    write_static_override,
};
use super::super::fast_program::FastValueExpr;
use super::super::overrides::{FrameOverrides, OverrideSink};
use super::{
    FastIndex, FastSlotSource, Index, IndexPath, LoopBody, ModifierGeometry, ModifierIrProgram,
    PreparedFastAssign, PreparedFastExpr, PreparedFastIndexed, PreparedModifiers, Statement,
    StaticTarget, Target, Value, fold,
};
use crate::timeline::frame_env::apply_override_incremental;
use crate::timeline::{Environment, EvalError};

impl PreparedModifiers {
    pub(crate) fn matches(&self, source: &ModifierIrProgram, env: &Environment) -> bool {
        if !std::ptr::eq(self.source.as_ref(), source)
            || !env.is_frame_phase()
            || !env.let_scopes.borrow().is_empty()
            || !env.bindings.iter().all(Option::is_none)
            || !env.has_clean_frame_layers()
            || !env.base.as_ref().is_some_and(|base| Arc::ptr_eq(base, &self.env_base))
        {
            return false;
        }
        let runtime_inputs = env.runtime_inputs.as_deref();
        if !self.actor_roots.iter().all(|root| {
            !env.overrides.contains_key(root)
                && runtime_inputs.is_none_or(|inputs| !inputs.contains_key(root))
        }) {
            return false;
        }
        if !self.fast_builtins.iter().all(|name| {
            !env.overrides.contains_key(name)
                && runtime_inputs.is_none_or(|inputs| !inputs.contains_key(name))
                && !env.has_host_global(name)
        }) {
            return false;
        }
        if !self.locals.matches(env) {
            return false;
        }
        self.guards.iter().all(|(name, expected)| {
            env.get_ref(name).is_some_and(|actual| fold::same_value(expected, actual))
        })
    }

    pub(crate) fn execute(
        &self,
        env: &mut Environment,
        overrides: &mut FrameOverrides,
        geometry: ModifierGeometry<'_>,
    ) -> Result<(), EvalError> {
        overrides.ensure_entities(geometry.timeline.world.len());
        env.modifier_locals.resize_with(self.locals.names.len(), || None);
        let mut slots = SmallVec::<[f64; 8]>::new();
        let result = execute(&self.statements, env, overrides, geometry, &mut slots);
        // Publish even on error: the ordinary VM leaves successful earlier
        // writes visible to later programs and to plots in this frame.
        self.locals.publish(env);
        result
    }
}

fn execute(
    statements: &[Statement],
    env: &mut Environment,
    overrides: &mut FrameOverrides,
    geometry: ModifierGeometry<'_>,
    slots: &mut SmallVec<[f64; 8]>,
) -> Result<(), EvalError> {
    for statement in statements {
        match statement {
            Statement::Generic(stmt) => execute_stmt(stmt, env, overrides, Some(geometry))?,
            Statement::StoreLocal(index, expr) => {
                let value = evaluate(expr, env, Some(geometry), overrides)?;
                env.modifier_locals[*index] = Some(value);
            },
            Statement::FastStoreLocal(index, fast) => {
                let value = eval_prepared_fast(fast, env, overrides, geometry, slots)?;
                env.modifier_locals[*index] = Some(value);
            },
            Statement::Assign(assign) => {
                let value =
                    evaluate(&assign.value, env, Some(geometry), overrides).map_err(|e| {
                        e.at_modifier_assignment(
                            &assign.target.authored_target_key,
                            &assign.target.authored_property,
                        )
                    })?;
                assign.target.write(env, overrides, geometry, value);
            },
            Statement::FastAssign(assign) => {
                execute_fast_assign(assign, env, overrides, geometry, slots)?;
            },
            Statement::Unrolled(bodies) => {
                for body in bodies {
                    execute(body, env, overrides, geometry, slots)?;
                }
            },
            Statement::Branch { condition, yes, no } => {
                let condition = evaluate(condition, env, Some(geometry), overrides)?;
                let branch = if condition.is_truthy() { yes } else { no };
                execute(branch, env, overrides, geometry, slots)?;
            },
            Statement::Loop {
                pattern,
                index_var,
                items,
                body,
            } => {
                let items = evaluate(items, env, Some(geometry), overrides)?;
                if let crate::ast::LoopPattern::Single(var_name) = pattern
                    && let LoopBody::Dynamic(dyn_body) = body
                    && let Value::List(ref list) = items
                    && try_execute_fast_numeric_loop(
                        var_name,
                        index_var.as_deref(),
                        list,
                        dyn_body,
                        env,
                        overrides,
                        geometry,
                        slots,
                    )
                {
                    continue;
                }
                execute_loop(env, pattern, index_var.as_deref(), items, |env, index| {
                    let statements = match body {
                        LoopBody::Fixed(bodies) => &bodies[index],
                        LoopBody::Dynamic(body) => body,
                    };
                    execute(statements, env, overrides, geometry, slots)
                })?;
            },
            Statement::Indexed {
                base,
                property,
                prop_id,
                value,
                index,
            } => {
                let with_target = |e: EvalError| e.at_modifier_assignment(&base.base, property);
                let value = evaluate(value, env, Some(geometry), overrides).map_err(with_target)?;
                let index = match index {
                    Index::Bound(target) => {
                        target.write(env, overrides, geometry, *prop_id, property, value);
                        continue;
                    },
                    Index::Fixed(index) => Some(*index),
                    Index::Dynamic(expr) => modifier_index(
                        &base.base,
                        evaluate(expr, env, Some(geometry), overrides).map_err(with_target)?,
                    ),
                };
                if let Some(index) = index {
                    base.write(env, overrides, geometry, index, *prop_id, property, value);
                }
            },
            Statement::FastIndexed(indexed) => {
                execute_fast_indexed(indexed, env, overrides, geometry, slots)?;
            },
        }
    }
    Ok(())
}

#[inline]
fn try_eval_prepared_fast(
    fast: &PreparedFastExpr,
    env: &Environment,
    slots: &mut SmallVec<[f64; 8]>,
) -> Option<Value> {
    if fast.verify_builtins_per_stmt
        && fast
            .builtin_names
            .iter()
            .any(|name| !crate::timeline::builtins::is_standard_callable(name, env))
    {
        return None;
    }
    slots.clear();
    for source in &fast.slots {
        let num = match source {
            FastSlotSource::Local {
                index,
                name,
                truthy_only,
            } => match env.modifier_locals.get(*index).and_then(Option::as_ref) {
                Some(Value::Num(n)) => Some(*n),
                Some(Value::Bool(b)) if *truthy_only => Some(if *b { 1.0 } else { 0.0 }),
                Some(_) => None,
                None => read_env_num(env, name, *truthy_only),
            },
            FastSlotSource::Env { name, truthy_only } => read_env_num(env, name, *truthy_only),
        };
        slots.push(num?);
    }
    Some(match &fast.expr {
        FastValueExpr::Scalar(expr) => Value::Num(expr.eval(0.0, slots)),
        FastValueExpr::Bool(expr) => Value::Bool(expr.eval(0.0, slots) != 0.0),
        FastValueExpr::Vec2(x_expr, y_expr) => {
            Value::Vec2([x_expr.eval(0.0, slots), y_expr.eval(0.0, slots)])
        },
        FastValueExpr::Vec3(axes) => {
            let [x_expr, y_expr, z_expr] = axes.as_ref();
            Value::Vec3([
                x_expr.eval(0.0, slots),
                y_expr.eval(0.0, slots),
                z_expr.eval(0.0, slots),
            ])
        },
    })
}

#[inline]
fn eval_prepared_fast(
    fast: &PreparedFastExpr,
    env: &mut Environment,
    overrides: &mut FrameOverrides,
    geometry: ModifierGeometry<'_>,
    slots: &mut SmallVec<[f64; 8]>,
) -> Result<Value, EvalError> {
    if let Some(value) = try_eval_prepared_fast(fast, env, slots) {
        return Ok(value);
    }
    evaluate(&fast.fallback_value, env, Some(geometry), overrides)
}

fn execute_fast_assign(
    assign: &PreparedFastAssign,
    env: &mut Environment,
    overrides: &mut FrameOverrides,
    geometry: ModifierGeometry<'_>,
    slots: &mut SmallVec<[f64; 8]>,
) -> Result<(), EvalError> {
    let value = eval_prepared_fast(&assign.fast, env, overrides, geometry, slots).map_err(|e| {
        e.at_modifier_assignment(
            &assign.target.authored_target_key,
            &assign.target.authored_property,
        )
    })?;
    assign.target.write(env, overrides, geometry, value);
    Ok(())
}

fn execute_fast_indexed(
    indexed: &PreparedFastIndexed,
    env: &mut Environment,
    overrides: &mut FrameOverrides,
    geometry: ModifierGeometry<'_>,
    slots: &mut SmallVec<[f64; 8]>,
) -> Result<(), EvalError> {
    let with_target =
        |e: EvalError| e.at_modifier_assignment(&indexed.base.base, &indexed.property);
    let value = eval_prepared_fast(&indexed.fast_value, env, overrides, geometry, slots)
        .map_err(with_target)?;
    let index = match &indexed.index {
        FastIndex::Bound(target) => {
            target.write(env, overrides, geometry, indexed.prop_id, &indexed.property, value);
            return Ok(());
        },
        FastIndex::Fixed(idx) => Some(*idx),
        FastIndex::Dynamic(expr) => modifier_index(
            &indexed.base.base,
            evaluate(expr, env, Some(geometry), overrides).map_err(with_target)?,
        ),
        FastIndex::FastDynamic(fast_idx) => {
            let idx_val = eval_prepared_fast(fast_idx, env, overrides, geometry, slots)
                .map_err(with_target)?;
            match idx_val {
                Value::Num(n) if n.is_finite() && n >= 0.0 && n == n.floor() => Some(n as usize),
                other => modifier_index(&indexed.base.base, other),
            }
        },
    };
    if let Some(idx) = index {
        indexed.base.write(
            env,
            overrides,
            geometry,
            idx,
            indexed.prop_id,
            &indexed.property,
            value,
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum BoundLoopSlot {
    ItemVar,
    IndexVar,
    Local(usize),
    Const(f64),
}

fn bind_loop_slots(
    fast: &PreparedFastExpr,
    var_name: &str,
    index_var: Option<&str>,
    env: &Environment,
) -> Option<SmallVec<[BoundLoopSlot; 4]>> {
    let mut out = SmallVec::with_capacity(fast.slots.len());
    for src in &fast.slots {
        let slot = match src {
            FastSlotSource::Local {
                index,
                name,
                truthy_only,
            } => {
                if name == var_name {
                    BoundLoopSlot::ItemVar
                } else if index_var == Some(name.as_str()) {
                    BoundLoopSlot::IndexVar
                } else if env.modifier_locals.get(*index).and_then(Option::as_ref).is_some_and(
                    |v| matches!(v, Value::Num(_)) || (*truthy_only && matches!(v, Value::Bool(_))),
                ) || env.modifier_locals.get(*index).is_some_and(Option::is_none)
                    && read_env_num(env, name, *truthy_only).is_none()
                {
                    BoundLoopSlot::Local(*index)
                } else {
                    let v = read_env_num(env, name, *truthy_only)?;
                    BoundLoopSlot::Const(v)
                }
            },
            FastSlotSource::Env { name, truthy_only } => {
                if name == var_name {
                    BoundLoopSlot::ItemVar
                } else if index_var == Some(name.as_str()) {
                    BoundLoopSlot::IndexVar
                } else {
                    BoundLoopSlot::Const(read_env_num(env, name, *truthy_only)?)
                }
            },
        };
        out.push(slot);
    }
    Some(out)
}

#[inline]
fn eval_bound_loop_expr(
    fast: &PreparedFastExpr,
    bound: &[BoundLoopSlot],
    item_num: f64,
    idx_num: f64,
    locals: &[Option<Value>],
    slots: &mut SmallVec<[f64; 8]>,
) -> Option<Value> {
    slots.clear();
    for b in bound {
        let n = match *b {
            BoundLoopSlot::ItemVar => item_num,
            BoundLoopSlot::IndexVar => idx_num,
            BoundLoopSlot::Const(v) => v,
            BoundLoopSlot::Local(i) => match locals.get(i).and_then(Option::as_ref)? {
                Value::Num(n) => *n,
                Value::Bool(b) => {
                    if *b {
                        1.0
                    } else {
                        0.0
                    }
                },
                _ => return None,
            },
        };
        slots.push(n);
    }
    Some(match &fast.expr {
        FastValueExpr::Scalar(e) => Value::Num(e.eval(0.0, slots)),
        FastValueExpr::Bool(e) => Value::Bool(e.eval(0.0, slots) != 0.0),
        FastValueExpr::Vec2(x, y) => Value::Vec2([x.eval(0.0, slots), y.eval(0.0, slots)]),
        FastValueExpr::Vec3(axes) => {
            let [x, y, z] = axes.as_ref();
            Value::Vec3([x.eval(0.0, slots), y.eval(0.0, slots), z.eval(0.0, slots)])
        },
    })
}

type BoundLoopSlotList = SmallVec<[BoundLoopSlot; 4]>;
type PreparedLoopBindings = SmallVec<[(BoundLoopSlotList, Option<BoundLoopSlotList>); 4]>;

fn prepare_numeric_loop_bindings(
    var_name: &str,
    index_var: Option<&str>,
    body: &[Statement],
    env: &Environment,
) -> Option<PreparedLoopBindings> {
    let mut table = SmallVec::with_capacity(body.len());
    for stmt in body {
        let pair = match stmt {
            Statement::FastStoreLocal(_, fast) => {
                if fast.verify_builtins_per_stmt {
                    return None;
                }
                (bind_loop_slots(fast, var_name, index_var, env)?, None)
            },
            Statement::FastAssign(a) => {
                if a.fast.verify_builtins_per_stmt
                    || a.target.may_be_object
                    || a.target.mirror_to_env
                {
                    return None;
                }
                (bind_loop_slots(&a.fast, var_name, index_var, env)?, None)
            },
            Statement::FastIndexed(idx) => {
                if idx.fast_value.verify_builtins_per_stmt {
                    return None;
                }
                let val_b = bind_loop_slots(&idx.fast_value, var_name, index_var, env)?;
                let idx_b = match &idx.index {
                    FastIndex::Bound(t) if !t.mirror_to_env => None,
                    FastIndex::Fixed(i) if idx.base.get(*i).is_some_and(|t| !t.mirror_to_env) => {
                        None
                    },
                    FastIndex::FastDynamic(fi)
                        if !fi.verify_builtins_per_stmt
                            && idx.base.all_targets(|t| !t.mirror_to_env) =>
                    {
                        Some(bind_loop_slots(fi, var_name, index_var, env)?)
                    },
                    _ => return None,
                };
                (val_b, idx_b)
            },
            _ => return None,
        };
        table.push(pair);
    }
    Some(table)
}

#[allow(clippy::too_many_arguments)]
fn try_execute_fast_numeric_loop(
    var_name: &str,
    index_var: Option<&str>,
    list: &[Value],
    body: &[Statement],
    env: &mut Environment,
    overrides: &mut FrameOverrides,
    geometry: ModifierGeometry<'_>,
    slots: &mut SmallVec<[f64; 8]>,
) -> bool {
    if list.is_empty() {
        return true;
    }
    if !list.iter().all(|v| matches!(v, Value::Num(_))) {
        return false;
    }
    let Some(bound_table) = prepare_numeric_loop_bindings(var_name, index_var, body, env) else {
        return false;
    };
    for (iter_idx, item) in list.iter().enumerate() {
        let Value::Num(item_num) = *item else {
            unreachable!();
        };
        let idx_num = iter_idx as f64;
        for (stmt, (val_b, idx_b)) in body.iter().zip(&bound_table) {
            match stmt {
                Statement::FastStoreLocal(slot_idx, fast) => {
                    let Some(val) = eval_bound_loop_expr(
                        fast,
                        val_b,
                        item_num,
                        idx_num,
                        &env.modifier_locals,
                        slots,
                    ) else {
                        return false;
                    };
                    env.modifier_locals[*slot_idx] = Some(val);
                },
                Statement::FastAssign(assign) => {
                    let Some(val) = eval_bound_loop_expr(
                        &assign.fast,
                        val_b,
                        item_num,
                        idx_num,
                        &env.modifier_locals,
                        slots,
                    ) else {
                        return false;
                    };
                    assign.target.write(env, overrides, geometry, val);
                },
                Statement::FastIndexed(indexed) => {
                    let Some(val) = eval_bound_loop_expr(
                        &indexed.fast_value,
                        val_b,
                        item_num,
                        idx_num,
                        &env.modifier_locals,
                        slots,
                    ) else {
                        return false;
                    };
                    match &indexed.index {
                        FastIndex::Bound(t) => {
                            t.write(
                                env,
                                overrides,
                                geometry,
                                indexed.prop_id,
                                &indexed.property,
                                val,
                            );
                        },
                        FastIndex::Fixed(fi) => {
                            indexed.base.write(
                                env,
                                overrides,
                                geometry,
                                *fi,
                                indexed.prop_id,
                                &indexed.property,
                                val,
                            );
                        },
                        FastIndex::FastDynamic(fast_idx) => {
                            let Some(ib) = idx_b.as_ref() else {
                                return false;
                            };
                            let Some(idx_val) = eval_bound_loop_expr(
                                fast_idx,
                                ib,
                                item_num,
                                idx_num,
                                &env.modifier_locals,
                                slots,
                            ) else {
                                return false;
                            };
                            let resolved = match idx_val {
                                Value::Num(n) if n.is_finite() && n >= 0.0 && n == n.floor() => {
                                    Some(n as usize)
                                },
                                other => modifier_index(&indexed.base.base, other),
                            };
                            if let Some(ri) = resolved {
                                indexed.base.write(
                                    env,
                                    overrides,
                                    geometry,
                                    ri,
                                    indexed.prop_id,
                                    &indexed.property,
                                    val,
                                );
                            }
                        },
                        FastIndex::Dynamic(_) => unreachable!(),
                    }
                },
                _ => unreachable!(),
            }
        }
    }
    true
}

#[inline]
fn read_env_num(env: &Environment, name: &str, truthy_only: bool) -> Option<f64> {
    if name == crate::timeline::env::FRAME_TIME_IDENT {
        return env.frame_time_seconds;
    }
    match env.get_ref(name) {
        Some(Value::Num(n)) => Some(*n),
        Some(Value::Bool(b)) if truthy_only => Some(if *b { 1.0 } else { 0.0 }),
        Some(_) => None,
        None if name.contains('.') => match env.get_path(name) {
            Some(Value::Num(n)) => Some(n),
            Some(Value::Bool(b)) if truthy_only => Some(if b { 1.0 } else { 0.0 }),
            _ => None,
        },
        None => None,
    }
}

impl StaticTarget {
    #[inline]
    fn write(
        &self,
        env: &mut Environment,
        overrides: &mut FrameOverrides,
        geometry: ModifierGeometry<'_>,
        value: Value,
    ) {
        if self.may_be_object {
            write_static_override(
                env,
                overrides,
                &self.authored_target_key,
                &self.authored_property,
                value,
                Some(geometry),
            );
            return;
        }
        let world = &geometry.timeline.world;
        let entity = self.entity.filter(|&id| world.label(id) == Some(self.label.as_str()));
        if self.mirror_to_env {
            overrides.record_resolved(
                Some(world),
                entity,
                &self.label,
                self.prop_id,
                &self.property,
                &value,
            );
            write_env_override(env, &self.label, &self.property, &self.env_key, value);
        } else {
            overrides.record_resolved_owned(
                Some(world),
                entity,
                &self.label,
                self.prop_id,
                &self.property,
                value,
            );
        }
    }
}

impl IndexPath {
    #[inline]
    fn write(
        &self,
        env: &mut Environment,
        overrides: &mut FrameOverrides,
        geometry: ModifierGeometry<'_>,
        index: usize,
        prop_id: Option<PropertyId>,
        property: &str,
        value: Value,
    ) {
        if let Some(target) = self.get(index) {
            target.write(env, overrides, geometry, prop_id, property, value);
        } else {
            write_indexed_override(
                env,
                overrides,
                &self.base,
                self.position,
                index,
                property,
                value,
                Some(geometry),
            );
        }
    }
}

impl Target {
    #[inline]
    fn write(
        &self,
        env: &mut Environment,
        overrides: &mut FrameOverrides,
        geometry: ModifierGeometry<'_>,
        prop_id: Option<PropertyId>,
        property: &str,
        value: Value,
    ) {
        // An ECS edit may replace an actor. Keep the original authored label
        // when the stored ID no longer resolves to that target.
        let world = &geometry.timeline.world;
        let matched = world.label(self.entity).filter(|label| *label == self.label);
        let label = matched.unwrap_or(&self.label);
        if !self.mirror_to_env {
            overrides.record_resolved_owned(
                Some(world),
                matched.map(|_| self.entity),
                label,
                prop_id,
                property,
                value,
            );
            return;
        }
        overrides.record_resolved(
            Some(world),
            matched.map(|_| self.entity),
            label,
            prop_id,
            property,
            &value,
        );
        if matched.is_some() {
            write_env_override(env, label, property, &self.env_key, value);
        } else {
            match value {
                Value::Vec2(_) | Value::Vec3(_) | Value::Color(_) => {
                    apply_override_incremental(env, label, property, None, value)
                },
                value if property == "view" || property.starts_with("view.") => {
                    apply_override_incremental(env, label, property, None, value)
                },
                value => env.set(&self.env_key, value),
            }
        }
    }
}

#[inline]
fn write_env_override(
    env: &mut Environment,
    label: &str,
    property: &str,
    env_key: &str,
    value: Value,
) {
    match value {
        Value::Vec2(_) | Value::Vec3(_) | Value::Color(_) => {
            apply_override_incremental(env, label, property, Some(env_key), value)
        },
        value if property == "view" || property.starts_with("view.") => {
            apply_override_incremental(env, label, property, Some(env_key), value)
        },
        value => env.set(env_key, value),
    }
}
