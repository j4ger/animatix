use super::*;
use crate::ast::Expr;
use crate::timeline::animation_track::MaskClip;

impl Timeline {
    pub(super) fn set_mask_clip(
        &mut self,
        id: crate::timeline::EntityId,
        props: &[Property],
        env: &crate::timeline::Environment,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(prop) = props.iter().rev().find(|prop| prop.name == "clip") else {
            return;
        };
        let label = match crate::timeline::evaluate_expr(&prop.value, env) {
            Ok(Value::ActorRef(actor)) => Some(actor.label().to_owned()),
            // The Mask is built before its child declarations. Component
            // expansion and plan mounting have already remapped this expression.
            Err(_) if !matches!(prop.value, Expr::Str(_)) => {
                crate::timeline::lookup::parse_actor_ref_literal(&prop.value)
                    .filter(|label| env.get_path(label).is_none())
            },
            _ => None,
        };
        if let Some(label) = label {
            std::sync::Arc::make_mut(&mut self.world)
                .geometry_mut(id)
                .extras_mut()
                .mask_clip = Some(Box::new(MaskClip { label, id: None }));
        } else {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    "Mask clip must be a reference to one of its direct children",
                )
                .with_subject(format!("{}.clip", self.world.label(id).unwrap_or_default()))
                .with_byte_span(prop.value_span),
            );
        }
    }
}

pub(in crate::timeline::build) fn bind_mask_clips(
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let world = std::sync::Arc::make_mut(&mut timeline.world);
    let masks: Vec<_> = world
        .tracks
        .iter()
        .filter_map(|(_, id)| {
            world.geometry(id).extras().and_then(|e| e.mask_clip.as_ref()).map(|_| id)
        })
        .collect();
    for mask in masks {
        let clip = world
            .geometry(mask)
            .extras()
            .and_then(|e| e.mask_clip.as_ref())
            .expect("collected explicit clips");
        let clip_id = world
            .get_id(&clip.label)
            .filter(|&id| world.hierarchy(id).parent == Some(mask))
            .or_else(|| {
                world
                    .resolve_path(&clip.label.split('.').collect::<Vec<_>>())
                    .and_then(|label| world.get_id(&label))
                    .filter(|&id| world.hierarchy(id).parent == Some(mask))
            });
        if clip_id.is_none() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Mask clip '{}' must be one of its direct children", clip.label),
                )
                .with_subject(format!("{}.clip", world.label(mask).unwrap_or_default())),
            );
        }
        if let Some(clip) = world
            .geometry_mut(mask)
            .extras
            .as_deref_mut()
            .and_then(|e| e.mask_clip.as_mut())
        {
            clip.id = clip_id;
        }
    }
}

pub(super) fn extract_mask_clip_slot<'a>(
    ty: &str,
    label: &str,
    props: &[Property],
    items: &'a [crate::ast::InlineItem],
    diagnostics: &mut Vec<Diagnostic>,
) -> (std::borrow::Cow<'a, [crate::ast::InlineItem]>, Option<String>) {
    use crate::ast::InlineItem;
    let is_mask = animatix_core::builtins::caps_for_type(ty).is_some_and(|caps| {
        caps.child_processing == animatix_core::caps::ChildProcessingKind::Mask
    });
    if !is_mask || !items.iter().any(|item| matches!(item, InlineItem::SlotFill { .. })) {
        return (std::borrow::Cow::Borrowed(items), None);
    }

    let has_clip_prop = props.iter().any(|p| p.name == "clip");
    let mut seen_clip_slot = false;
    let mut resolved_clip_label: Option<String> = None;
    let mut lowered = Vec::with_capacity(items.len());

    for item in items {
        let InlineItem::SlotFill {
            slot,
            items: slot_items,
            ..
        } = item
        else {
            lowered.push(item.clone());
            continue;
        };
        if slot != "clip" {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidComponentSlot,
                    DiagnosticPhase::Build,
                    format!("Mask '{label}' only supports the @clip slot, got '@{slot}'"),
                )
                .with_subject(label),
            );
            continue;
        }
        if seen_clip_slot {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidComponentSlot,
                    DiagnosticPhase::Build,
                    format!("Mask '{label}' expects at most one @clip slot"),
                )
                .with_subject(label),
            );
            continue;
        }
        seen_clip_slot = true;
        if has_clip_prop {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Mask '{label}' cannot combine `clip:` property with an `@clip` slot"),
                )
                .with_subject(format!("{label}.clip")),
            );
            continue;
        }
        if slot_items.is_empty() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidComponentSlot,
                    DiagnosticPhase::Build,
                    format!("Mask '{label}' @clip slot must contain at least one shape"),
                )
                .with_subject(label),
            );
            continue;
        }
        let synthetic_label = format!("{label}.@clip");
        match slot_items.as_slice() {
            [
                InlineItem::Labeled {
                    label: child_label, ..
                },
            ] => {
                resolved_clip_label = Some(child_label.clone());
                lowered.push(slot_items[0].clone());
            },
            [
                InlineItem::Anonymous {
                    ty: child_ty,
                    positional_args,
                    props: child_props,
                    modifiers,
                    children,
                },
            ] => {
                resolved_clip_label = Some(synthetic_label.clone());
                lowered.push(InlineItem::Labeled {
                    span: None,
                    label: synthetic_label,
                    array_index: None,
                    ty: child_ty.clone(),
                    positional_args: positional_args.clone(),
                    props: child_props.clone(),
                    modifiers: modifiers.clone(),
                    children: children.clone(),
                });
            },
            _ => {
                resolved_clip_label = Some(synthetic_label.clone());
                lowered.push(InlineItem::Labeled {
                    span: None,
                    label: synthetic_label,
                    array_index: None,
                    ty: "Group".into(),
                    positional_args: vec![],
                    props: vec![],
                    modifiers: vec![],
                    children: slot_items.clone(),
                });
            },
        }
    }

    (std::borrow::Cow::Owned(lowered), resolved_clip_label)
}
