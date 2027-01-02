//! Build-time extraction and validation of `@label` content slots (e.g. Callout, Brace).

use super::*;
use crate::ast::InlineItem;
use std::borrow::Cow;

pub(super) fn extract_label_slot<'a>(
    ty: &str,
    label: &str,
    props: &[Property],
    items: &'a [InlineItem],
    diagnostics: &mut Vec<Diagnostic>,
) -> (Cow<'a, [InlineItem]>, bool) {
    let supports_label =
        animatix_core::builtins::named_content_slots_for_type(ty).contains(&"label");
    if !supports_label || !items.iter().any(|item| matches!(item, InlineItem::SlotFill { .. })) {
        return (Cow::Borrowed(items), false);
    }

    let has_label_prop = props.iter().any(|p| p.name == "label");
    let mut seen_label_slot = false;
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
        if slot != "label" {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidComponentSlot,
                    DiagnosticPhase::Build,
                    format!("{ty} '{label}' only supports the @label slot, got '@{slot}'"),
                )
                .with_subject(label),
            );
            continue;
        }
        if seen_label_slot {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidComponentSlot,
                    DiagnosticPhase::Build,
                    format!("{ty} '{label}' expects at most one @label slot"),
                )
                .with_subject(label),
            );
            continue;
        }
        if has_label_prop {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "{ty} '{label}' cannot combine `label:` property with an `@label` slot"
                    ),
                )
                .with_subject(format!("{label}.label")),
            );
            continue;
        }
        if slot_items.is_empty() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidComponentSlot,
                    DiagnosticPhase::Build,
                    format!("{ty} '{label}' @label slot must contain at least one child"),
                )
                .with_subject(label),
            );
            continue;
        }
        seen_label_slot = true;
        let synthetic_label = format!("{label}.@label");
        match slot_items.as_slice() {
            [InlineItem::Labeled { .. }] => {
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

    (Cow::Owned(lowered), seen_label_slot)
}
