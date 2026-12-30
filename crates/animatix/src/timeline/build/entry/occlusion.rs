//! Canvas occlusion validation pass.
//!
//! Warns when a permanently opaque full-canvas backdrop (`std/fx` `Backdrop`,
//! `Atmosphere`, or a full-viewport opaque `Rect` present from `t = 0`) is
//! ordered after earlier foreground visual actors, permanently burying them.

use std::collections::BTreeSet;

use super::*;
use crate::timeline::animation_track::BlendMode;
use crate::timeline::property_track::TrackAccessor;

/// Warn when a permanently opaque full-canvas backdrop (`std/fx` `Backdrop`,
/// `Atmosphere`, or a full-viewport opaque `Rect` present from `t = 0`) is
/// ordered after earlier foreground visual actors, permanently burying them.
pub(super) fn validate_canvas_occlusion(timeline: &Timeline, diagnostics: &mut Vec<Diagnostic>) {
    let dims = timeline.canvas_dimensions();
    if dims.width == 0 || dims.height == 0 {
        return;
    }

    let world = &timeline.world;
    let end_ms = (timeline.duration_seconds() * 1000.0).round().max(0.0) as u64;
    let modifier_opacity =
        crate::timeline::scene_stats::ModifierOpacityWrites::collect(&timeline.modifier_programs);
    let any_modifier_writes_z = timeline.modifier_programs.iter().any(|p| p.writes_z_index());

    let ordered_roots = timeline.ordered_siblings(
        world.root_entities(),
        0,
        crate::timeline::modifiers::FrameOverridesRef::Empty,
    );
    if ordered_roots.len() < 2 {
        return;
    }

    // Track earlier foreground visual roots (excluding earlier full-canvas backdrop roots
    // so stacking `Backdrop` + `Atmosphere` at the top of a scene does not warn).
    let mut earlier_foreground_roots: Vec<(crate::timeline::EntityId, &str, i32)> = Vec::new();
    for &root_id in ordered_roots.iter() {
        let Some(root_label) = world.label(root_id) else {
            continue;
        };
        let root_z0 = timeline.effective_z_index(
            root_id,
            0,
            crate::timeline::modifiers::FrameOverridesRef::Empty,
        );
        let root_z_end = timeline.effective_z_index(
            root_id,
            end_ms,
            crate::timeline::modifiers::FrameOverridesRef::Empty,
        );

        if let Some(occluder_rect_id) = find_opaque_rect_in_subtree(world, root_id, &|rect_id| {
            is_permanently_opaque_canvas_rect(timeline, rect_id, dims, end_ms, &modifier_opacity)
        }) {
            emit_occlusion_warning(
                timeline,
                diagnostics,
                &earlier_foreground_roots,
                root_id,
                root_label,
                occluder_rect_id,
                root_z0,
                root_z_end,
                end_ms,
                any_modifier_writes_z,
            );
            continue;
        }

        if has_visual_foreground_in_subtree(timeline, root_id) {
            earlier_foreground_roots.push((root_id, root_label, root_z0));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_occlusion_warning(
    timeline: &Timeline,
    diagnostics: &mut Vec<Diagnostic>,
    earlier_foreground_roots: &[(crate::timeline::EntityId, &str, i32)],
    root_id: crate::timeline::EntityId,
    root_label: &str,
    occluder_rect_id: crate::timeline::EntityId,
    root_z0: i32,
    root_z_end: i32,
    end_ms: u64,
    any_modifier_writes_z: bool,
) {
    let world = &timeline.world;
    let occluded: Vec<&str> = earlier_foreground_roots
        .iter()
        .filter(|&&(prev_id, _, prev_z0)| {
            let prev_z_end = timeline.effective_z_index(
                prev_id,
                end_ms,
                crate::timeline::modifiers::FrameOverridesRef::Empty,
            );
            prev_z0 <= root_z0 && prev_z_end <= root_z_end && !any_modifier_writes_z
        })
        .map(|&(_, lbl, _)| lbl)
        .collect();

    if let Some(&first_occluded) = occluded.first() {
        let extra = if occluded.len() > 1 {
            format!(" and {} other earlier layer(s)", occluded.len() - 1)
        } else {
            String::new()
        };
        let span = world.decl_span(root_id).or_else(|| world.decl_span(occluder_rect_id)).copied();
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::OccludedByBackdrop,
                DiagnosticPhase::Build,
                format!(
                    concat!(
                        "Full-canvas opaque backdrop `{root_label}` is ordered after `{first_occluded}`{extra}, ",
                        "so its opaque floor permanently covers earlier layers in paint order. ",
                        "Declare `{root_label}` at the very top of the scene (before any pre-`#0s` or foreground actors), ",
                        "or assign `z_index: -1` (required when earlier actors are carried forward via `persist`)."
                    ),
                    root_label = root_label,
                    first_occluded = first_occluded,
                    extra = extra,
                ),
            )
            .with_subject(root_label)
            .with_ast_span(span),
        );
    }
}

fn rect_covers_canvas_at(
    timeline: &Timeline,
    rect_id: crate::timeline::EntityId,
    rect_label: &str,
    dims: crate::timeline::SceneDimensions,
    t_ms: u64,
) -> bool {
    let cw = dims.width as f64;
    let ch = dims.height as f64;
    let geometry = timeline.world.geometry(rect_id);
    let half = geometry.size.get(t_ms, [0.0, 0.0]);
    if half[0] <= 0.0 || half[1] <= 0.0 {
        return false;
    }
    let Some(affine) = timeline.actor_world_affine(rect_label, t_ms, dims) else {
        return false;
    };
    let corners = [
        kurbo::Point::new(-half[0] as f64, -half[1] as f64),
        kurbo::Point::new(half[0] as f64, -half[1] as f64),
        kurbo::Point::new(half[0] as f64, half[1] as f64),
        kurbo::Point::new(-half[0] as f64, half[1] as f64),
    ];
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for pt in corners {
        let p = affine * pt;
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    min_x <= cw * 0.01 && max_x >= cw * 0.99 && min_y <= ch * 0.01 && max_y >= ch * 0.99
}

fn is_permanently_opaque_canvas_rect(
    timeline: &Timeline,
    rect_id: crate::timeline::EntityId,
    dims: crate::timeline::SceneDimensions,
    end_ms: u64,
    modifier_opacity: &crate::timeline::scene_stats::ModifierOpacityWrites,
) -> bool {
    let world = &timeline.world;
    if world.caps(rect_id).shape != Some(animatix_core::caps::ShapeKind::Rect) {
        return false;
    }
    let Some(rect_label) = world.label(rect_id) else {
        return false;
    };
    let style = world.style(rect_id);
    if style.extras().is_some_and(|extras| extras.fill_gradient.is_some()) {
        return false;
    }
    // Check blend mode: non-normal blend modes (multiply/screen/overlay) let lower layers show through.
    if world
        .read_property_value(rect_id, crate::timeline::ActorField::Tagged("blend"), 0)
        .and_then(|v| match v {
            crate::timeline::PropertyValue::String(s) | crate::timeline::PropertyValue::Enum(s) => {
                Some(s)
            },
            _ => None,
        })
        .is_some_and(|mode| BlendMode::from_str_name(&mode).is_some_and(|b| b != BlendMode::Normal))
    {
        return false;
    }

    // Collect ancestor chain up to root; reject masked or 3D-projected descendants
    // or nodes that appear after t = 0 (`first_seen_ms > 0`).
    let mut chain = Vec::new();
    let mut cur = Some(rect_id);
    while let Some(id) = cur {
        let caps = world.caps(id);
        if caps.child_processing == animatix_core::caps::ChildProcessingKind::Mask
            || caps.child_processing == animatix_core::caps::ChildProcessingKind::Backdrop
            || world.geometry(id).projection.is_some()
        {
            return false;
        }
        if world.meta(id).first_seen_ms > 0 {
            return false;
        }
        if let Some(lbl) = world.label(id)
            && modifier_opacity.covers(lbl)
        {
            return false;
        }
        chain.push(id);
        cur = world.hierarchy(id).parent;
    }

    // Sample t = 0, midpoint, end_ms, and every authored opacity/fill_opacity/color keyframe time.
    let mut sample_times = BTreeSet::from([0u64, end_ms / 2, end_ms]);
    for &anc_id in &chain {
        let anc_style = world.style(anc_id);
        if let Some(pt) = anc_style.opacity.as_ref() {
            sample_times.extend(pt.keyframes.keys().copied());
        }
    }
    if let Some(pt) = style.fill_opacity.as_ref() {
        sample_times.extend(pt.keyframes.keys().copied());
    }
    if let Some(pt) = style.color.as_ref() {
        sample_times.extend(pt.keyframes.keys().copied());
    }

    for t in sample_times {
        let mut alpha =
            style.fill_opacity.get(t, 1.0) * style.color.get(t, [1.0, 1.0, 1.0, 1.0])[3];
        for &anc_id in &chain {
            alpha *= world.style(anc_id).opacity.get(t, 1.0);
        }
        if alpha < 0.99 {
            return false;
        }
    }

    rect_covers_canvas_at(timeline, rect_id, rect_label, dims, 0)
        && (end_ms == 0 || rect_covers_canvas_at(timeline, rect_id, rect_label, dims, end_ms))
}

fn find_opaque_rect_in_subtree(
    world: &crate::timeline::World,
    node_id: crate::timeline::EntityId,
    pred: &impl Fn(crate::timeline::EntityId) -> bool,
) -> Option<crate::timeline::EntityId> {
    if pred(node_id) {
        return Some(node_id);
    }
    for &child in &world.hierarchy(node_id).children {
        if let Some(hit) = find_opaque_rect_in_subtree(world, child, pred) {
            return Some(hit);
        }
    }
    None
}

fn has_visual_foreground_in_subtree(
    timeline: &Timeline,
    node_id: crate::timeline::EntityId,
) -> bool {
    let caps = timeline.world.caps(node_id);
    if caps.renders_visual_content()
        || timeline.world.geometry(node_id).projection.is_some()
        || (caps.is_layout_container()
            && crate::timeline::actions::container_has_own_backdrop(timeline, node_id))
    {
        return true;
    }
    for &child in &timeline.world.hierarchy(node_id).children {
        if has_visual_foreground_in_subtree(timeline, child) {
            return true;
        }
    }
    false
}
