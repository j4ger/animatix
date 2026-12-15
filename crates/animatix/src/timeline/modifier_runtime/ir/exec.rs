//! Direct interpreter for modifier IR programs.
//!
//! Modifier bodies (`always`, `drive`, reactive bindings) are lowered once to
//! [`ModifierIrProgram`] at build time and interpreted per frame here. All
//! expression evaluation delegates to [`super::evaluate_compiled_expr`], which
//! is also used by the plot sampling path, so there is a single expression
//! executor for frame-time code.

use super::fast_program::execute_fast_with_geometry;
use super::overrides::{OverrideSink, resolve_property_id};
use super::types::{ModifierIrProgram, ModifierIrStmt, ModifierOverrides};
use super::{CompiledExpr, FrameGeometry, evaluate_with_geometry};
use crate::ast::LoopPattern;
use crate::timeline::frame_env::apply_override_incremental;
use crate::timeline::{EntityId, Environment, EvalError, Value};

thread_local! {
    static OVERRIDE_LABEL: std::cell::RefCell<String> =
        std::cell::RefCell::new(String::with_capacity(64));
}

/// Record a property override into `overrides`, avoiding string allocations when
/// keys already exist in the buffer.
#[inline]
pub(crate) fn record_override(
    overrides: &mut ModifierOverrides,
    target: &str,
    property: &str,
    value: &Value,
) {
    if let Some(inner) = overrides.get_mut(target) {
        if let Some(entry) = inner.get_mut(property) {
            *entry = value.clone();
        } else {
            inner.insert(property.to_string(), value.clone());
        }
    } else {
        let mut inner = std::collections::HashMap::with_capacity(4);
        inner.insert(property.to_string(), value.clone());
        overrides.insert(target.to_string(), inner);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ModifierGeometry<'a> {
    pub timeline: &'a crate::timeline::Timeline,
    pub time_ms: u64,
    pub dimensions: crate::timeline::SceneDimensions,
}

pub(super) fn write_static_override<S: OverrideSink + ?Sized>(
    env: &mut Environment,
    overrides: &mut S,
    target_key: &str,
    property: &str,
    value: Value,
    geometry: Option<ModifierGeometry<'_>>,
) {
    // Object fields take precedence over actor properties. Actor lookup then
    // resolves authored child paths to the ECS label used by frame rendering.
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
            // Rewrite `<space3d>.view.<sub_field>` onto the Space3D entity.
            if segments.len() >= 2 && segments.last() == Some(&"view") {
                let prefix = &segments[..segments.len() - 1];
                let space_label = (prefix.len() == 1 && world.get_id(prefix[0]).is_some())
                    .then(|| prefix[0].to_string())
                    .or_else(|| world.resolve_path(prefix));
                if let Some(space_label) = space_label
                    && let Some(id) = world.get_id(&space_label)
                    && world.actor_type(id) == "Space3D"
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
    let world = geometry.map(|g| &g.timeline.world);
    let prop_id = resolve_property_id(&effective_property);
    overrides.record_resolved(world, resolved_entity, target, prop_id, &effective_property, &value);
    if geometry.is_none_or(|g| g.timeline.needs_env_override(target, &effective_property)) {
        apply_override_incremental(env, target, &effective_property, None, value);
    }
}

pub(super) fn evaluate<S: OverrideSink + ?Sized>(
    expr: &CompiledExpr,
    env: &Environment,
    geometry: Option<ModifierGeometry<'_>>,
    overrides: &S,
) -> Result<Value, EvalError> {
    let Some(geometry) = geometry else {
        return evaluate_with_geometry(expr, env, None);
    };
    let frame_geometry = FrameGeometry::new(
        geometry.timeline,
        geometry.time_ms,
        geometry.dimensions,
        overrides.as_frame_overrides_ref(),
    );
    evaluate_with_geometry(expr, env, Some(&frame_geometry))
}

/// Execute a lowered modifier IR program against a frame environment.
pub fn execute_modifier_ir(
    program: &ModifierIrProgram,
    frame_env: &mut Environment,
    overrides: &mut ModifierOverrides,
) -> Result<(), EvalError> {
    execute_with_geometry(program, frame_env, overrides, None)
}

pub(crate) fn execute_with_geometry<S: OverrideSink + ?Sized>(
    program: &ModifierIrProgram,
    frame_env: &mut Environment,
    overrides: &mut S,
    geometry: Option<ModifierGeometry<'_>>,
) -> Result<(), EvalError> {
    if let Some(ref fast) = program.fast {
        return execute_fast_with_geometry(fast, frame_env, overrides, geometry);
    }
    for stmt in &program.statements {
        execute_stmt(stmt, frame_env, overrides, geometry)?;
    }
    Ok(())
}

pub(crate) fn execute_stmt<S: OverrideSink + ?Sized>(
    stmt: &ModifierIrStmt,
    frame_env: &mut Environment,
    overrides: &mut S,
    geometry: Option<ModifierGeometry<'_>>,
) -> Result<(), EvalError> {
    match stmt {
        ModifierIrStmt::Assign {
            target_key,
            property,
            value,
            ..
        } => {
            let value = evaluate(value, frame_env, geometry, overrides)
                .map_err(|e| e.at_modifier_assignment(target_key, property))?;
            write_static_override(frame_env, overrides, target_key, property, value, geometry);
        },
        ModifierIrStmt::AssignIndexed {
            base,
            index_position,
            index,
            property,
            value,
        } => {
            let with_target = |e: EvalError| e.at_modifier_assignment(base, property);
            let value = evaluate(value, frame_env, geometry, overrides).map_err(with_target)?;
            let index_value =
                evaluate(index, frame_env, geometry, overrides).map_err(with_target)?;
            if let Some(index) = modifier_index(base, index_value) {
                write_indexed_override(
                    frame_env,
                    overrides,
                    base,
                    *index_position,
                    index,
                    property,
                    value,
                    geometry,
                );
            }
        },
        ModifierIrStmt::Let { name, value } => {
            let value = evaluate(value, frame_env, geometry, overrides)?;
            frame_env.set(name, value);
        },
        ModifierIrStmt::If {
            condition,
            then_branch,
            else_branch,
        } => {
            let condition = evaluate(condition, frame_env, geometry, overrides)?;
            let branch = if condition.is_truthy() {
                then_branch
            } else {
                else_branch
            };
            for stmt in branch {
                execute_stmt(stmt, frame_env, overrides, geometry)?;
            }
        },
        ModifierIrStmt::For {
            var,
            index_var,
            iterable,
            body,
        } => {
            let iterable = evaluate(iterable, frame_env, geometry, overrides)?;
            execute_loop(frame_env, var, index_var.as_deref(), iterable, |env, _| {
                for stmt in body {
                    execute_stmt(stmt, env, overrides, geometry)?;
                }
                Ok(())
            })?;
        },
        ModifierIrStmt::Noop => {},
    }
    Ok(())
}

pub(super) fn modifier_index(base: &str, index: Value) -> Option<usize> {
    match index {
        Value::Num(n) if n >= 0.0 && n == n.floor() => Some(n as usize),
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
pub(super) fn write_indexed_override<S: OverrideSink + ?Sized>(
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
        let world = geometry.map(|g| &g.timeline.world);
        if let Some(world) = world {
            if let Some(entity_id) = world.get_id(label_buf) {
                let prop_id = resolve_property_id(property);
                overrides.record_resolved(
                    Some(world),
                    Some(entity_id),
                    label_buf,
                    prop_id,
                    property,
                    &value,
                );
                if geometry.is_none_or(|g| g.timeline.needs_env_override(label_buf, property)) {
                    apply_override_incremental(env, label_buf, property, None, value);
                }
                return;
            }
            if let Some(space_label) = label_buf.strip_suffix(".view")
                && let Some(entity_id) = world.get_id(space_label)
                && world.actor_type(entity_id) == "Space3D"
            {
                let sub_prop = format!("view.{property}");
                let prop_id = resolve_property_id(&sub_prop);
                overrides.record_resolved(
                    Some(world),
                    Some(entity_id),
                    space_label,
                    prop_id,
                    &sub_prop,
                    &value,
                );
                if geometry.is_none_or(|g| g.timeline.needs_env_override(space_label, &sub_prop)) {
                    apply_override_incremental(env, space_label, &sub_prop, None, value);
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

pub(super) fn execute_loop(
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

/// Bind a loop pattern to a value in the frame environment.
fn bind_loop_var(frame_env: &mut Environment, pattern: &LoopPattern, value: Value) {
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
