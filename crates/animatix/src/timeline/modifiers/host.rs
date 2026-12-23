//! `VmHost` implementation for `always` modifiers backed by `Environment` and `FrameOverrides`.

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::Arc;

use animatix_core::property::PropertyId;
use smallvec::SmallVec;

use super::geometry::{FrameGeometry, ModifierGeometry};
use crate::timeline::compiler::{HirTy, HostReadDesc, HostWriteDesc, TypedList};
use crate::timeline::frame_env::apply_override_incremental;
use crate::timeline::vm::isa::ArgReg;
use crate::timeline::vm::{ObjVal, VmHost};
use crate::timeline::{ActorPoint, EntityId, Environment, Timeline, Value, World};

use super::overrides::{FrameOverrides, FrameOverridesRef, OverrideSink, resolve_property_id};

thread_local! {
    static HOST_LOOKUP_KEY: RefCell<String> = RefCell::new(String::with_capacity(64));
}

/// Host bridge for executing compiled `always` modifier programs on the Dual-Rail VM.
pub(crate) struct ModifierVmHost<'a> {
    pub(crate) env: &'a mut Environment,
    pub(crate) overrides: &'a mut FrameOverrides,
    pub(crate) geometry: Option<ModifierGeometry<'a>>,
}

impl<'a> ModifierVmHost<'a> {
    pub(crate) fn new(
        env: &'a mut Environment,
        overrides: &'a mut FrameOverrides,
        geometry: Option<ModifierGeometry<'a>>,
    ) -> Self {
        Self {
            env,
            overrides,
            geometry,
        }
    }

    fn resolve_entity(world: &World, target: &str) -> Option<EntityId> {
        if let Some(id) = world.get_id(target) {
            return Some(id);
        }
        if target.contains('.') {
            let segments: SmallVec<[&str; 4]> = target.split('.').collect();
            if let Some(resolved) = world.resolve_path(&segments) {
                return world.get_id(&resolved);
            }
        }
        None
    }

    fn read_override_value(
        &self,
        entity_id: Option<EntityId>,
        target: &str,
        prop_id: Option<PropertyId>,
        prop: &str,
    ) -> Option<Value> {
        if let Some(id) = entity_id
            .or_else(|| self.geometry.and_then(|g| Self::resolve_entity(&g.timeline.world, target)))
            && let Some(entity_ov) = self.overrides.get_by_id(id)
        {
            if let Some(pid) = prop_id {
                if let Some(val) = entity_ov.get_by_id(pid) {
                    return Some(val.clone());
                }
            } else if let Some(val) = entity_ov.get(prop) {
                return Some(val.clone());
            }
        }
        if let Some(extra) = self.overrides.get_extra(target)
            && let Some(val) = extra.get(prop)
        {
            return Some(val.clone());
        }
        None
    }

    fn read_value(&self, desc: &HostReadDesc) -> Option<Value> {
        if desc.target.is_empty() {
            return self.env.get(&desc.property);
        }

        // 1. Direct override hit (handles read-after-write within the same `always` block).
        if let Some(val) =
            self.read_override_value(desc.entity_id, &desc.target, desc.property_id, &desc.property)
        {
            return Some(val);
        }

        // 2. Sub-channel read-after-write (e.g. `pulse.size.x` where `pulse.size` was written).
        if is_subchannel_field(&desc.property)
            && let Some((actor_target, parent_prop)) = desc.target.rsplit_once('.')
            && let Some(parent_val) = self.read_override_value(
                desc.parent_entity_id,
                actor_target,
                desc.parent_property_id.or_else(|| resolve_property_id(parent_prop)),
                parent_prop,
            )
            && let Some(channel_val) = parent_val.read_field(&desc.property)
        {
            return Some(channel_val);
        }

        // 3. Actor geometric anchor points (`dot.top`, `dot.bottom_right`, etc.).
        if let Some(g) = self.geometry
            && let Some(point) = ActorPoint::named(&desc.property)
            && let Some(id) =
                desc.entity_id.or_else(|| Self::resolve_entity(&g.timeline.world, &desc.target))
        {
            let frame = Timeline::point_query_frame(
                g.time_ms,
                g.dimensions,
                FrameOverridesRef::from(&*self.overrides),
            );
            if let Some(pos) = g.timeline.actor_point(id, point, &frame, false) {
                return Some(Value::Vec2([pos.x, pos.y]));
            }
        }

        // 4. Frame environment dotted lookup (`actor.prop`, `actor.at.x`, `scene.center`, etc.).
        HOST_LOOKUP_KEY.with(|buf| {
            let mut key = buf.borrow_mut();
            key.clear();
            key.push_str(&desc.target);
            key.push('.');
            key.push_str(&desc.property);
            self.env.get(&key)
        })
    }

    fn write_value(&mut self, desc: &HostWriteDesc, value: Value) {
        if !desc.is_object_binding
            && let (Some(id), Some(pid), Some(needs_env)) =
                (desc.entity_id, desc.property_id, desc.needs_env_override)
        {
            if needs_env {
                self.overrides.set_by_id(id, Some(pid), &desc.property, value.clone());
                let label = self
                    .geometry
                    .and_then(|g| g.timeline.world.label(id))
                    .unwrap_or(desc.target.as_str());
                apply_override_incremental(self.env, label, &desc.property, None, value);
            } else {
                self.overrides.set_by_id(id, Some(pid), &desc.property, value);
            }
            return;
        }
        let target_key = desc.target.as_str();
        let property = desc.property.as_str();
        let mut effective_property: Cow<'_, str> = Cow::Borrowed(property);
        let mut resolved_entity: Option<EntityId> = None;

        let label = if let Some((root, rest)) = target_key.split_once('.') {
            if self.env.is_object_binding(root) {
                let path: Vec<_> = rest.split('.').map(str::to_string).collect();
                if self.env.set_object_path(&path, root, property, value.clone()) {
                    return;
                }
            }
            self.geometry.and_then(|geometry| {
                let world = &geometry.timeline.world;
                if let Some(id) = world.get_id(target_key) {
                    resolved_entity = Some(id);
                    return None;
                }
                let segments: SmallVec<[&str; 4]> =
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
                        && world.actor_type(id) == "Space3D"
                    {
                        resolved_entity = Some(id);
                        effective_property = Cow::Owned(format!("view.{property}"));
                        return Some(space_label);
                    }
                }
                None
            })
        } else {
            if self.env.is_object_binding(target_key)
                && self.env.set_object_field(target_key, property, value.clone())
            {
                return;
            }
            resolved_entity = self.geometry.and_then(|g| g.timeline.world.get_id(target_key));
            None
        };

        let target = label.as_deref().unwrap_or(target_key);
        let world = self.geometry.map(|g| g.timeline.world.as_ref());
        let prop_id = if matches!(effective_property, Cow::Borrowed(_)) {
            desc.property_id.or_else(|| resolve_property_id(&effective_property))
        } else {
            resolve_property_id(&effective_property)
        };

        self.overrides.record_resolved(
            world,
            resolved_entity,
            target,
            prop_id,
            &effective_property,
            &value,
        );
        if self
            .geometry
            .is_none_or(|g| g.timeline.needs_env_override(target, &effective_property))
        {
            apply_override_incremental(self.env, target, &effective_property, None, value);
        }
    }
}

impl VmHost for ModifierVmHost<'_> {
    fn read_f(&self, desc: &HostReadDesc, dst: &mut [f64]) {
        // Fast zero-clone direct override hit using pre-resolved EntityId + PropertyId.
        if let Some(id) = desc.entity_id
            && let Some(entity_ov) = self.overrides.get_by_id(id)
        {
            let val_ref = if let Some(pid) = desc.property_id {
                entity_ov.get_by_id(pid)
            } else {
                entity_ov.get(&desc.property)
            };
            if let Some(val) = val_ref
                && write_value_to_f_regs(val, desc.ty, dst)
            {
                return;
            }
        }
        // Fast zero-clone sub-channel hit (e.g. `pulse.size.x` reading override `pulse.size`).
        if let (Some(parent_id), Some(parent_pid), Some(ch)) =
            (desc.parent_entity_id, desc.parent_property_id, desc.subchannel_idx)
            && let Some(parent_ov) = self.overrides.get_by_id(parent_id)
            && let Some(parent_val) = parent_ov.get_by_id(parent_pid)
        {
            let scalar = match (parent_val, ch) {
                (Value::Vec2(v), 0) => Some(v[0]),
                (Value::Vec2(v), 1) => Some(v[1]),
                (Value::Vec3(v), 0) => Some(v[0]),
                (Value::Vec3(v), 1) => Some(v[1]),
                (Value::Vec3(v), 2) => Some(v[2]),
                (Value::Color(v) | Value::Vec4(v), 0) => Some(v[0]),
                (Value::Color(v) | Value::Vec4(v), 1) => Some(v[1]),
                (Value::Color(v) | Value::Vec4(v), 2) => Some(v[2]),
                (Value::Color(v) | Value::Vec4(v), 3) => Some(v[3]),
                _ => None,
            };
            if let Some(s) = scalar {
                dst[0] = s;
                return;
            }
        }
        dst.fill(0.0);
        let Some(val) = self.read_value(desc) else {
            return;
        };
        write_value_to_f_regs(&val, desc.ty, dst);
    }

    fn read_o(&self, desc: &HostReadDesc) -> ObjVal {
        let Some(val) = self.read_value(desc) else {
            return ObjVal::Empty;
        };
        value_to_obj_val(&val)
    }

    fn write_f(&mut self, desc: &HostWriteDesc, src: &[f64]) {
        let Some(value) = f_regs_to_value(desc.ty, src) else {
            return;
        };
        self.write_value(desc, value);
    }

    fn write_o(&mut self, desc: &HostWriteDesc, val: ObjVal) {
        let Some(value) = obj_val_to_value(val) else {
            return;
        };
        self.write_value(desc, value);
    }

    fn call_host(
        &mut self,
        name: &str,
        args: &[ArgReg],
        f_regs: &[f64],
        o_regs: &[ObjVal],
        ret_ty: HirTy,
        dst_f: &mut [f64],
        dst_o: &mut ObjVal,
    ) {
        dst_f.fill(0.0);
        *dst_o = ObjVal::Empty;
        let mut arg_values = Vec::with_capacity(args.len());
        for arg in args {
            let r = arg.reg as usize;
            let val = if arg.ty.is_obj() {
                obj_val_to_value(o_regs[r].clone()).unwrap_or(Value::Num(0.0))
            } else {
                let w = arg.ty.f_width() as usize;
                f_regs_to_value(arg.ty, &f_regs[r..r + w]).unwrap_or(Value::Num(0.0))
            };
            arg_values.push((None, val));
        }
        let frame_geometry = self.geometry.map(|g| {
            FrameGeometry::new(
                g.timeline,
                g.time_ms,
                g.dimensions,
                FrameOverridesRef::from(&*self.overrides),
            )
        });
        if let Ok(result) = crate::timeline::utils::evaluate_call_arguments(
            name,
            arg_values,
            self.env,
            frame_geometry.as_ref(),
        ) {
            if ret_ty.is_obj() {
                *dst_o = value_to_obj_val(&result);
            } else {
                write_value_to_f_regs(&result, ret_ty, dst_f);
            }
        }
    }
}

#[inline]
fn is_subchannel_field(field: &str) -> bool {
    matches!(field, "x" | "y" | "z" | "w" | "r" | "g" | "b" | "a")
}

pub(crate) fn write_value_to_f_regs(val: &Value, ty: HirTy, dst: &mut [f64]) -> bool {
    match (ty, val) {
        (HirTy::Scalar, Value::Num(n) | Value::Duration(n)) if !dst.is_empty() => {
            dst[0] = *n;
            true
        },
        (HirTy::Scalar, Value::Bool(b)) if !dst.is_empty() => {
            dst[0] = if *b { 1.0 } else { 0.0 };
            true
        },
        (HirTy::Bool, v) if !dst.is_empty() => {
            dst[0] = if v.is_truthy() { 1.0 } else { 0.0 };
            true
        },
        (HirTy::Vec2, Value::Vec2([x, y])) if dst.len() >= 2 => {
            dst[0] = *x;
            dst[1] = *y;
            true
        },
        (HirTy::Vec3, Value::Vec3([x, y, z])) if dst.len() >= 3 => {
            dst[0] = *x;
            dst[1] = *y;
            dst[2] = *z;
            true
        },
        (HirTy::Vec4, Value::Color([r, g, b, a]) | Value::Vec4([r, g, b, a])) if dst.len() >= 4 => {
            dst[0] = *r;
            dst[1] = *g;
            dst[2] = *b;
            dst[3] = *a;
            true
        },
        _ => false,
    }
}

pub(crate) fn f_regs_to_value(ty: HirTy, src: &[f64]) -> Option<Value> {
    match ty {
        HirTy::Scalar => Some(Value::Num(src[0])),
        HirTy::Bool => Some(Value::Bool(src[0] != 0.0)),
        HirTy::Vec2 => Some(Value::Vec2([src[0], src[1]])),
        HirTy::Vec3 => Some(Value::Vec3([src[0], src[1], src[2]])),
        HirTy::Vec4 => Some(Value::Color([src[0], src[1], src[2], src[3]])),
        _ => None,
    }
}

pub(crate) fn value_to_obj_val(val: &Value) -> ObjVal {
    match val {
        Value::Str(s) => ObjVal::Str(Arc::from(s.as_str())),
        Value::List(items) => list_to_typed_list(items).map_or(ObjVal::Empty, ObjVal::List),
        Value::ActorRef(actor) => ObjVal::Handle(actor.entity_id().map_or(0, |id| id.0 as u64)),
        _ => ObjVal::Empty,
    }
}

pub(crate) fn obj_val_to_value(val: ObjVal) -> Option<Value> {
    match val {
        ObjVal::Str(s) => Some(Value::Str(s.to_string())),
        ObjVal::List(list) => Some(typed_list_to_value(list)),
        ObjVal::Handle(_) | ObjVal::Empty => None,
    }
}

pub(crate) fn list_to_typed_list(items: &[Value]) -> Option<TypedList> {
    let Some(first) = items.first() else {
        return Some(TypedList::Scalar(Arc::from([])));
    };
    match first {
        Value::Num(_) | Value::Duration(_) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::Num(n) | Value::Duration(n) => out.push(*n),
                    _ => return None,
                }
            }
            Some(TypedList::Scalar(Arc::from(out)))
        },
        Value::Vec2(_) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Value::Vec2(v) = item else {
                    return None;
                };
                out.push(*v);
            }
            Some(TypedList::Vec2(Arc::from(out)))
        },
        Value::Vec3(_) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Value::Vec3(v) = item else {
                    return None;
                };
                out.push(*v);
            }
            Some(TypedList::Vec3(Arc::from(out)))
        },
        Value::Color(_) | Value::Vec4(_) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let (Value::Color(c) | Value::Vec4(c)) = item else {
                    return None;
                };
                out.push(*c);
            }
            Some(TypedList::Vec4(Arc::from(out)))
        },
        Value::Str(_) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Value::Str(s) = item else {
                    return None;
                };
                out.push(Arc::from(s.as_str()));
            }
            Some(TypedList::Str(Arc::from(out)))
        },
        _ => None,
    }
}

fn typed_list_to_value(list: TypedList) -> Value {
    match list {
        TypedList::Scalar(xs) => Value::List(xs.iter().map(|&n| Value::Num(n)).collect()),
        TypedList::Vec2(xs) => Value::List(xs.iter().map(|&v| Value::Vec2(v)).collect()),
        TypedList::Vec3(xs) => Value::List(xs.iter().map(|&v| Value::Vec3(v)).collect()),
        TypedList::Vec4(xs) => Value::List(xs.iter().map(|&c| Value::Color(c)).collect()),
        TypedList::Str(xs) => Value::List(xs.iter().map(|s| Value::Str(s.to_string())).collect()),
        TypedList::Handle(_) => Value::List(Arc::from([])),
    }
}
