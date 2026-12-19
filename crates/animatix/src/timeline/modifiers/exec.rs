//! Build-time `always` modifier compilation and per-frame Dual-Rail VM execution.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

use super::geometry::ModifierGeometry;
use crate::timeline::compiler::{CompileContext, HirConst, HirTy, compile_modifier_block};
use crate::timeline::evolve::BakedTrackState;
use crate::timeline::vm::{CompiledProgram, ObjVal};
use crate::timeline::{Environment, SceneDimensions, Timeline, Value};

use super::host::{ModifierVmHost, list_to_typed_list, value_to_obj_val, write_value_to_f_regs};
use super::overrides::FrameOverrides;

thread_local! {
    static VM_SCRATCH: RefCell<(Vec<f64>, Vec<ObjVal>)> =
        RefCell::new((Vec::with_capacity(64), Vec::with_capacity(16)));
}

const SCENE_ANCHOR_NAMES: &[&str] = &[
    "top_left",
    "top",
    "top_right",
    "left",
    "center",
    "right",
    "bottom_left",
    "bottom",
    "bottom_right",
];

/// Compile the scene's `always` modifier statements into 8-byte Dual-Rail VM programs.
///
/// Returns an empty vector when there are no modifiers, when a procedural plot reads
/// frame-written `let` variables directly from `frame_env`, or when a modifier body
/// uses a dynamic construct not yet lowered by [`compile_modifier_block`] (in which
/// case `modifier_exec` transparently falls back to `execute_with_geometry`).
pub(crate) fn compile_timeline_modifiers(timeline: &Timeline) -> Vec<Arc<CompiledProgram>> {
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
    for (name, track) in &timeline.variable_tracks {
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
        }
    }

    // Scene anchor properties (`scene.center`, `scene.top_left`, ...) are `Vec2`.
    for &anchor in SCENE_ANCHOR_NAMES {
        ctx.host_prop_types
            .insert(("scene".to_string(), anchor.to_string()), HirTy::Vec2);
    }
    ctx.host_prop_types
        .insert(("scene".to_string(), "width".to_string()), HirTy::Scalar);
    ctx.host_prop_types
        .insert(("scene".to_string(), "height".to_string()), HirTy::Scalar);

    // Actor anchor points (`actor.top`, `actor.center`, etc.) are `Vec2`.
    for (label, _) in timeline.world.tracks.iter() {
        for &anchor in SCENE_ANCHOR_NAMES {
            ctx.host_prop_types.insert((label.to_string(), anchor.to_string()), HirTy::Vec2);
        }
    }

    match compile_modifier_block(&timeline.modifiers, &ctx) {
        Ok(mut program) if !writes_to_object_binding(timeline, &program) => {
            pre_resolve_host_descs(timeline, &mut program);
            vec![Arc::new(program)]
        },
        _ => Vec::new(),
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

fn value_to_hir_ty(val: &Value) -> Option<HirTy> {
    match val {
        Value::Num(_) | Value::Duration(_) => Some(HirTy::Scalar),
        Value::Bool(_) => Some(HirTy::Bool),
        Value::Vec2(_) => Some(HirTy::Vec2),
        Value::Vec3(_) => Some(HirTy::Vec3),
        Value::Color(_) | Value::Vec4(_) => Some(HirTy::Vec4),
        Value::Str(_) => Some(HirTy::Str),
        Value::List(items) => list_to_typed_list(items).map(|l| l.ty()),
        _ => None,
    }
}

fn value_to_hir_const(val: &Value) -> Option<HirConst> {
    match val {
        Value::Num(n) | Value::Duration(n) => Some(HirConst::Scalar(*n)),
        Value::Bool(b) => Some(HirConst::Bool(*b)),
        Value::Vec2(v) => Some(HirConst::Vec2(*v)),
        Value::Vec3(v) => Some(HirConst::Vec3(*v)),
        Value::Color(c) | Value::Vec4(c) => Some(HirConst::Vec4(*c)),
        Value::Str(s) => Some(HirConst::Str(Arc::from(s.as_str()))),
        Value::List(items) => list_to_typed_list(items).map(HirConst::List),
        _ => None,
    }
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
}
