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
    FastSlotSource, Index, IndexPath, LoopBody, ModifierGeometry, ModifierIrProgram,
    PreparedFastAssign, PreparedModifiers, Statement, StaticTarget, Target, Value, fold,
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
        }
    }
    Ok(())
}

fn execute_fast_assign(
    assign: &PreparedFastAssign,
    env: &mut Environment,
    overrides: &mut FrameOverrides,
    geometry: ModifierGeometry<'_>,
    slots: &mut SmallVec<[f64; 8]>,
) -> Result<(), EvalError> {
    slots.clear();
    let mut fallback_generic = assign.verify_builtins_per_stmt
        && assign
            .builtin_names
            .iter()
            .any(|name| !crate::timeline::builtins::is_standard_callable(name, env));
    if !fallback_generic {
        for source in &assign.slots {
            let num = match source {
                FastSlotSource::Local(idx, name) => {
                    match env.modifier_locals.get(*idx).and_then(Option::as_ref) {
                        Some(Value::Num(n)) => Some(*n),
                        Some(_) => None,
                        None => read_env_num(env, name),
                    }
                },
                FastSlotSource::Env(name) => read_env_num(env, name),
            };
            if let Some(n) = num {
                slots.push(n);
            } else {
                fallback_generic = true;
                break;
            }
        }
    }
    let value = if fallback_generic {
        evaluate(&assign.fallback_value, env, Some(geometry), overrides).map_err(|e| {
            e.at_modifier_assignment(
                &assign.target.authored_target_key,
                &assign.target.authored_property,
            )
        })?
    } else {
        match &assign.expr {
            FastValueExpr::Scalar(expr) => Value::Num(expr.eval(0.0, slots)),
            FastValueExpr::Bool(expr) => Value::Bool(expr.eval(0.0, slots) != 0.0),
            FastValueExpr::Vec2(x_expr, y_expr) => {
                Value::Vec2([x_expr.eval(0.0, slots), y_expr.eval(0.0, slots)])
            },
        }
    };
    assign.target.write(env, overrides, geometry, value);
    Ok(())
}

#[inline]
fn read_env_num(env: &Environment, name: &str) -> Option<f64> {
    if name == crate::timeline::env::FRAME_TIME_IDENT {
        return env.frame_time_seconds;
    }
    match env.get_ref(name) {
        Some(Value::Num(n)) => Some(*n),
        Some(_) => None,
        None if name.contains('.') => match env.get_path(name) {
            Some(Value::Num(n)) => Some(n),
            _ => None,
        },
        None => None,
    }
}

impl StaticTarget {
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
        overrides.record_resolved(
            Some(world),
            entity,
            &self.label,
            self.prop_id,
            &self.property,
            &value,
        );
        if self.mirror_to_env {
            write_env_override(env, &self.label, &self.property, &self.env_key, value);
        }
    }
}

impl IndexPath {
    #[allow(clippy::too_many_arguments)]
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
        if let Some(target) = self.targets.get(&index) {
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
        overrides.record_resolved(
            Some(world),
            matched.map(|_| self.entity),
            label,
            prop_id,
            property,
            &value,
        );
        if !self.mirror_to_env {
            return;
        }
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
