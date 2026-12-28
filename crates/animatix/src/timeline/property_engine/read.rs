//! Environment injection and override-aware effective property reads.

use crate::extension_context::ExtensionContext;
use crate::timeline::EntityId;
use crate::timeline::env::{Environment, Value};

use super::plan::read_property_plan_slot;
use super::value::PropertyValue;

// Environment injection

/// Inject a property's value into the runtime Environment.
///
/// Iterates over the property registry and injects every INJECTABLE property
/// that has a direct track storage field.  Derived values (width, height,
/// radius, at alias, shift, line_cap, line_join) are handled afterwards.
///
/// This is called from `inject_runtime_lookup_values()` for every actor,
/// every frame.
pub(crate) fn inject_property_into_env(
    env: &mut Environment,
    key: &mut String,
    label: &str,
    id: EntityId,
    world: &crate::timeline::World,
    time_ms: u64,
    allowed_props: Option<&std::collections::HashSet<String>>,
    builtin_schemas: Option<&[&crate::timeline::PropertySchema]>,
    inject_animating_flags: bool,
) {
    use crate::timeline::property_registry::{PROPERTY_REGISTRY, PropertyFlags, ReadSource};

    // Reusable key buffer threaded in from the injection caller: on the pooled
    // environment every key already exists, so reshaping one buffer in place
    // keeps the steady-state write allocation-free.
    key.clear();
    key.push_str(label);
    key.push('.');
    let prefix_len = key.len();

    // ── Inject every registered INJECTABLE property via its read_source ──
    let actor_caps = world.caps(id);
    let actor_type = world.actor_type(id);
    let mut inject = |schema: &crate::timeline::PropertySchema| {
        if let Some(v) = world
            .geometry(id)
            .projection
            .as_ref()
            .and_then(|g| g.read(schema.name, time_ms))
        {
            key.truncate(prefix_len);
            key.push_str(schema.name);
            env.set(key, v.clone());
            if let Value::Vec3(values) = v {
                let end = key.len();
                for (field, value) in [".x", ".y", ".z"].into_iter().zip(values) {
                    key.truncate(end);
                    key.push_str(field);
                    env.set(key, Value::Num(value));
                }
                key.truncate(end);
            }
            if schema.name == "view" {
                let end = key.len();
                for (suffix, prop) in [
                    (".azimuth_deg", "view.azimuth_deg"),
                    (".pitch_deg", "view.pitch_deg"),
                    (".distance", "view.distance"),
                ] {
                    if let Some(sub_val) =
                        world.geometry(id).projection.as_ref().and_then(|g| g.read(prop, time_ms))
                    {
                        key.truncate(end);
                        key.push_str(suffix);
                        env.set(key, sub_val);
                    }
                }
            }
            if inject_animating_flags {
                let animating = world
                    .geometry(id)
                    .projection
                    .as_ref()
                    .is_some_and(|g| g.is_animating(schema.name, time_ms));
                env.set(
                    &crate::timeline::env_keys::animating_flag(label, schema.name),
                    Value::Bool(animating),
                );
            }
            return;
        }
        // Read via the actor-resolved read_source (handles Field, Alias,
        // Component, and `text_max_width`'s per-family storage).
        let read_source = schema.read_source_for_actor(&actor_caps, actor_type);
        let pv = match read_source.read(id, world, time_ms) {
            Some(pv) => pv,
            None => {
                // No value — fall back to schema default.
                // For Component sources, extract the indexed component.
                let write_default = schema.default_value(&actor_caps);
                match read_source {
                    ReadSource::Field(_) | ReadSource::Alias(_) => write_default,
                    ReadSource::ScaledField { scale, .. } => match write_default {
                        PropertyValue::Vec2(v) => {
                            PropertyValue::Vec2([v[0] * scale as f32, v[1] * scale as f32])
                        },
                        PropertyValue::F32(v) => PropertyValue::F32(v * scale as f32),
                        other => other,
                    },
                    ReadSource::Component { index, scale, .. } => {
                        if let PropertyValue::Vec2(v) = write_default {
                            PropertyValue::F32(v[index] * scale as f32)
                        } else {
                            write_default
                        }
                    },
                    ReadSource::None_ => return,
                    // A missing emitter component means this actor does not
                    // provide the custom source; do not inject it by default.
                    ReadSource::EmitterRate => return,
                }
            },
        };

        // Inject the value and typed sub-keys (x, y, r, g, b, a).
        key.truncate(prefix_len);
        key.push_str(schema.name);
        inject_value(env, key, prefix_len, schema.name, &pv);

        // Inject the animation-state flag under the internal animating_flag
        // key (read by `is_animating(&label.prop)`).
        if inject_animating_flags && let Some(storage) = read_source.storage_field() {
            let flag_key = crate::timeline::env_keys::animating_flag(label, schema.name);
            let animating = world.is_field_currently_animating(id, storage, time_ms);
            env.set(&flag_key, Value::Bool(animating));
        }
    };
    if let Some(schemas) = builtin_schemas {
        schemas.iter().copied().for_each(inject);
    } else if let Some(allowed) = allowed_props.filter(|allowed| allowed.len() == 1) {
        // Build-time reads with one known property do not need a registry scan.
        let name = allowed.iter().next().expect("one allowed property");
        if let Some(schema) = crate::timeline::property_registry::lookup_property(name)
            && schema.name == name
            && schema.flags.contains(PropertyFlags::INJECTABLE)
        {
            inject(schema);
        }
    } else {
        PROPERTY_REGISTRY
            .iter()
            .filter(|schema| {
                schema.flags.contains(PropertyFlags::INJECTABLE)
                    && allowed_props.is_none_or(|allowed| allowed.contains(schema.name))
            })
            .for_each(inject);
    }
}

/// Inject external property values into a frame environment.
///
/// The plan already scopes the injected specs to this entity; primitive
/// identity lives in `World`.
pub(crate) fn inject_extension_properties_into_env(
    env: &mut Environment,
    key: &mut String,
    label: &str,
    plan: &crate::timeline::plan::PropertyPlan,
    time_ms: u64,
    ctx: Option<&ExtensionContext>,
    allowed_props: Option<&std::collections::HashSet<String>>,
    inject_animating_flags: bool,
) {
    let Some(ctx) = ctx else {
        return;
    };

    // Same shared-buffer discipline as `inject_property_into_env`.
    key.clear();
    key.push_str(label);
    key.push('.');
    let prefix_len = key.len();

    for spec in ctx.property_specs() {
        // Identity lives in `World.actor_types`, which this injector does not
        // receive. The plan is the per-entity projection of the owning actor
        // type, so a spec with no slot in it belongs to another primitive (or
        // was never registered for this actor).
        if !spec.injectable || plan.get(spec.id).is_none() {
            continue;
        }
        if let Some(allowed) = allowed_props
            && !allowed.contains(&spec.name)
        {
            continue;
        }
        let Some(pv) = read_property_plan_slot(plan, spec.id, time_ms) else {
            continue;
        };
        key.truncate(prefix_len);
        key.push_str(&spec.name);
        inject_value(env, key, prefix_len, &spec.name, &pv);

        if inject_animating_flags {
            let animating = plan.get(spec.id).is_some_and(|slot| slot.track.has_any_keyframes());
            let flag_key = crate::timeline::env_keys::animating_flag(label, &spec.name);
            env.set(&flag_key, Value::Bool(animating));
        }
    }
}

/// Inject a `PropertyValue` into the environment, with typed sub-keys
/// (`.x`, `.y` for Vec2; `.r`, `.g`, `.b`, `.a` for Color/Vec4).
///
/// `key` must be positioned at the end of the property name (the full
/// `{label}.{property}` prefix).  It is restored to `prefix_len + name.len()`
/// after injection so that callers can continue using the buffer.
fn inject_value(
    env: &mut Environment,
    key: &mut String,
    prefix_len: usize,
    name: &str,
    value: &PropertyValue,
) {
    let restore = prefix_len + name.len();
    match value {
        PropertyValue::F32(v) => {
            env.set(&*key, Value::Num(*v as f64));
        },
        PropertyValue::U32(v) => match name {
            "line_cap" => {
                env.set(&*key, Value::Str(animatix_core::property::line_cap_name(*v).to_string()));
            },
            "line_join" => {
                env.set(&*key, Value::Str(animatix_core::property::line_join_name(*v).to_string()));
            },
            _ => {
                env.set(&*key, Value::Num(*v as f64));
            },
        },
        PropertyValue::Vec2(v) => {
            env.set(&*key, Value::Vec2([v[0] as f64, v[1] as f64]));
            key.push_str(".x");
            env.set(&*key, Value::Num(v[0] as f64));
            key.truncate(restore);
            key.push_str(".y");
            env.set(&*key, Value::Num(v[1] as f64));
        },
        PropertyValue::Vec4(v) | PropertyValue::Color(v) => {
            env.set(&*key, Value::Color([v[0] as f64, v[1] as f64, v[2] as f64, v[3] as f64]));
            key.push_str(".r");
            env.set(&*key, Value::Num(v[0] as f64));
            key.truncate(restore);
            key.push_str(".g");
            env.set(&*key, Value::Num(v[1] as f64));
            key.truncate(restore);
            key.push_str(".b");
            env.set(&*key, Value::Num(v[2] as f64));
            key.truncate(restore);
            key.push_str(".a");
            env.set(&*key, Value::Num(v[3] as f64));
        },
        PropertyValue::Transform(v) => {
            env.set(
                &*key,
                Value::List(std::sync::Arc::from(vec![
                    Value::Num(v[0] as f64),
                    Value::Num(v[1] as f64),
                    Value::Num(v[2] as f64),
                    Value::Num(v[3] as f64),
                    Value::Num(v[4] as f64),
                    Value::Num(v[5] as f64),
                ])),
            );
        },
        PropertyValue::String(v) => {
            env.set(&*key, Value::Str(v.clone()));
        },
        PropertyValue::Enum(v) => {
            env.set(&*key, Value::Str(v.clone()));
        },
        PropertyValue::Bool(v) => {
            env.set(&*key, Value::Bool(*v));
        },
        PropertyValue::Variant { value, .. } => {
            inject_value(env, key, prefix_len, name, value);
            return;
        },
        _ => {},
    }
    key.truncate(restore);
}

// Override-aware property reads

/// Read a property value using a pre-resolved schema / plan-slot pair.
///
/// Same semantics as [`crate::timeline::World::read_property_value`], including
/// the fallback to the track's own field, but skips the name → id lookup that
/// `property_registry::resolve_property` has already done for this call.
pub(crate) fn read_property_value_resolved(
    fields: Option<&crate::timeline::world::TrackFields<'_>>,
    actor_type: &str,
    schema: &crate::timeline::property_registry::PropertySchema,
    slot: Option<animatix_syntax::schema::PropertyId>,
    time_ms: u64,
) -> Option<PropertyValue> {
    let fields = fields?;
    if let Some(slot_id) = slot
        && let Some(plan) = fields.property_plan
        && let Some(value) = read_property_plan_slot(plan, slot_id, time_ms)
    {
        return Some(value);
    }
    let field = schema.field_for_actor(&fields.caps, actor_type);
    let pv = fields.read_property_value(field, time_ms)?;
    if let crate::timeline::property_registry::ReadSource::Component { index, scale, .. } =
        schema.read_source
        && let PropertyValue::Vec2(v) = pv
    {
        return Some(PropertyValue::F32(v[index] * scale as f32));
    }
    if schema.name == "radius"
        && animatix_core::builtins::caps_for_type(actor_type)
            .is_some_and(|c| c.shape == Some(animatix_core::caps::ShapeKind::Ellipse))
        && let PropertyValue::Vec2([rx, ry]) = pv
    {
        return Some(PropertyValue::F32(rx.min(ry)));
    }
    Some(pv)
}

/// Read an effective f32 property value, preferring modifier overrides over
/// track keyframes, with the registry entry pre-resolved by the caller.
///
/// The registry lookup is a process-constant string hash; the transform path
/// reads the same five properties on every node every frame and resolves them
/// once instead. Precedence is identical to a plain read: the modifier override
/// wins first — so an override still applies even if the property were somehow
/// unregistered — then the schema/slot read, then `default`.
pub(crate) fn effective_f32_resolved(
    fields: Option<&crate::timeline::world::TrackFields<'_>>,
    actor_type: &str,
    overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    time_ms: u64,
    prop_id: Option<animatix_core::property::PropertyId>,
    name: &str,
    resolved: crate::timeline::property_registry::ResolvedPropertyRead,
    default: f32,
) -> f32 {
    if let Some(Value::Num(v)) = overrides.and_then(|ov| ov.get_by_id(prop_id, name)) {
        return *v as f32;
    }
    if let Some((schema, slot)) = resolved
        && let Some(pv) = read_property_value_resolved(fields, actor_type, schema, slot, time_ms)
        && let PropertyValue::F32(v) = pv
    {
        return v;
    }
    default
}

/// Read a node's half-size (its radius) for this frame, delegating the unit
/// reconciliation to [`crate::primitives::resolve_half_size`] so the node
/// transform and the primitives cannot disagree about what an override means.
/// See that helper for why the three sources need different handling.
pub(crate) fn effective_half_size_resolved(
    fields: Option<&crate::timeline::world::TrackFields<'_>>,
    actor_type: &str,
    overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    time_ms: u64,
    resolved: crate::timeline::property_registry::ResolvedPropertyRead,
    default: [f32; 2],
) -> [f32; 2] {
    let track_half = if let Some((schema, slot)) = resolved
        && let Some(pv) = read_property_value_resolved(fields, actor_type, schema, slot, time_ms)
        && let PropertyValue::Vec2(v) = pv
    {
        v
    } else {
        default
    };
    crate::primitives::resolve_half_size(track_half, overrides)
}

/// Read an effective Transform property value ([f32; 6]), preferring modifier
/// overrides over track keyframes.
pub(crate) fn effective_transform(
    fields: Option<&crate::timeline::world::TrackFields<'_>>,
    actor_type: &str,
    overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    time_ms: u64,
    prop_id: Option<animatix_core::property::PropertyId>,
    name: &str,
    resolved: crate::timeline::property_registry::ResolvedPropertyRead,
    default: [f32; 6],
) -> [f32; 6] {
    if let Some(Value::List(items)) = overrides.and_then(|ov| ov.get_by_id(prop_id, name))
        && items.len() == 6
    {
        let mut t = default;
        for (i, item) in items.iter().enumerate() {
            t[i] = item.as_num() as f32;
        }
        return t;
    }
    if let Some((schema, slot)) = resolved
        && let Some(pv) = read_property_value_resolved(fields, actor_type, schema, slot, time_ms)
        && let PropertyValue::Transform(v) = pv
    {
        return v;
    }
    default
}
