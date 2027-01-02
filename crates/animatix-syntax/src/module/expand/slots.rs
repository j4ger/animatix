use super::*;
use crate::ast::Modifier;

pub(super) fn collect_labels(body: &[Stmt]) -> HashSet<String> {
    let mut labels = HashSet::new();
    crate::walk::walk_stmts(body, &mut |stmt| match stmt {
        Stmt::ActorDecl {
            label, children, ..
        } => {
            labels.insert(label.clone());
            collect_inline_labels(children, &mut labels);
        },
        Stmt::ReactiveBinding { target, .. } => {
            if let Some(TargetSegment::Static(label)) = target.first() {
                labels.insert(label.clone());
            }
        },
        // Intentional: only actor declarations and reactive-binding targets
        // introduce component-body labels. `let` bindings resolve through the
        // bindings map, not known_labels; other statements introduce none.
        _ => {},
    });
    labels
}

pub(super) fn collect_pub_state_names(body: &[Stmt]) -> Vec<String> {
    let mut names = Vec::new();
    crate::walk::walk_stmts(body, &mut |stmt| match stmt {
        Stmt::StateDecl {
            is_pub: true, name, ..
        }
        | Stmt::PoseDecl { name, .. } => {
            names.push(name.clone());
        },
        _ => {},
    });
    names
}

pub(super) fn collect_inline_labels(items: &[InlineItem], labels: &mut HashSet<String>) {
    crate::walk::walk_inline_items(items, &mut |item| {
        if let InlineItem::Labeled { label, .. } = item {
            labels.insert(label.clone());
        }
    });
}

pub(super) fn has_slot_marker(children: &[InlineItem]) -> bool {
    children.iter().any(|item| matches!(item, InlineItem::SlotMarker { .. }))
}

fn slot_marker_modifiers(children: &[InlineItem]) -> Vec<Modifier> {
    children
        .iter()
        .find_map(|item| match item {
            InlineItem::SlotMarker { modifiers } => Some(modifiers.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModSlotKind {
    EnterVerb,
    ExitVerb,
    Duration,
    Easing,
    Delay,
    Stagger,
    Other,
}

fn is_bare_none(m: &Modifier) -> bool {
    m.name.is_none() && matches!(&m.value, Expr::Ident(s) if s == "none")
}

fn is_bare_enter_verb(m: &Modifier) -> bool {
    m.name.is_none()
        && matches!(
            &m.value,
            Expr::Ident(s)
                if matches!(
                    s.as_str(),
                    "settle_in"
                        | "pop_in"
                        | "grow_in"
                        | "draw_in"
                        | "reveal_in"
                        | "wipe_in"
                        | "fade_in"
                        | "semantic"
                        | "none"
                )
        )
}

fn classify_modifier(m: &Modifier) -> ModSlotKind {
    match m.name.as_deref() {
        Some("in") => ModSlotKind::EnterVerb,
        Some("exit") => ModSlotKind::ExitVerb,
        Some("duration") => ModSlotKind::Duration,
        Some("ease") => ModSlotKind::Easing,
        Some("delay") => ModSlotKind::Delay,
        Some("stagger" | "each") => ModSlotKind::Stagger,
        Some(_) => ModSlotKind::Other,
        None => {
            if is_bare_enter_verb(m) {
                ModSlotKind::EnterVerb
            } else if matches!(&m.value, Expr::Duration(_)) {
                ModSlotKind::Duration
            } else if crate::easing::parse_easing_expr(&m.value).is_some() {
                ModSlotKind::Easing
            } else {
                ModSlotKind::Other
            }
        },
    }
}

/// Merge `override_mods` (higher precedence) over `base_mods` (lower precedence).
fn merge_motion_modifiers(override_mods: &[Modifier], base_mods: &[Modifier]) -> Vec<Modifier> {
    if override_mods.is_empty() {
        return base_mods.to_vec();
    }
    if override_mods.iter().any(is_bare_none) {
        return vec![Modifier {
            name: None,
            value: Expr::Ident("none".into()),
        }];
    }
    let mut merged = override_mods.to_vec();
    for base in base_mods {
        if is_bare_none(base) {
            continue;
        }
        let kind = classify_modifier(base);
        let overridden = kind != ModSlotKind::Other
            && override_mods.iter().any(|o| classify_modifier(o) == kind);
        if !overridden {
            merged.push(base.clone());
        }
    }
    merged
}

fn extract_stagger_s(mods: &[Modifier]) -> Option<f64> {
    mods.iter().find_map(|m| {
        if matches!(m.name.as_deref(), Some("stagger" | "each")) {
            match &m.value {
                Expr::Duration(s) => Some(*s),
                Expr::Num(n) => Some(*n),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn add_delay_offset(mods: &mut Vec<Modifier>, offset_s: f64) {
    if offset_s <= 0.0 {
        return;
    }
    for m in mods.iter_mut() {
        if m.name.as_deref() == Some("delay")
            && let Expr::Duration(existing) = m.value
        {
            m.value = Expr::Duration(existing + offset_s);
            return;
        }
    }
    mods.push(Modifier {
        name: Some("delay".into()),
        value: Expr::Duration(offset_s),
    });
}

fn apply_slot_scope_to_items(
    items: Vec<InlineItem>,
    component_mods: &[Modifier],
    caller_mods: &[Modifier],
) -> Vec<InlineItem> {
    let scope_mods = merge_motion_modifiers(caller_mods, component_mods);
    if scope_mods.is_empty() {
        return items;
    }
    let stagger_s = extract_stagger_s(&scope_mods);
    let item_base: Vec<Modifier> = scope_mods
        .into_iter()
        .filter(|m| !matches!(m.name.as_deref(), Some("stagger" | "each")))
        .collect();
    let mut idx = 0usize;
    items
        .into_iter()
        .map(|item| apply_slot_scope_to_item(item, &item_base, stagger_s, &mut idx))
        .collect()
}

fn apply_slot_scope_to_item(
    item: InlineItem,
    item_base: &[Modifier],
    stagger_s: Option<f64>,
    idx: &mut usize,
) -> InlineItem {
    match item {
        InlineItem::Labeled {
            span,
            label,
            array_index,
            ty,
            positional_args,
            props,
            modifiers,
            children,
        } => {
            let mut merged = merge_motion_modifiers(&modifiers, item_base);
            if !merged.iter().any(is_bare_none)
                && let Some(step) = stagger_s
            {
                add_delay_offset(&mut merged, step * (*idx as f64));
                *idx += 1;
            }
            InlineItem::Labeled {
                span,
                label,
                array_index,
                ty,
                positional_args,
                props,
                modifiers: merged,
                children,
            }
        },
        InlineItem::Anonymous {
            ty,
            positional_args,
            props,
            modifiers,
            children,
        } => {
            let mut merged = merge_motion_modifiers(&modifiers, item_base);
            if !merged.iter().any(is_bare_none)
                && let Some(step) = stagger_s
            {
                add_delay_offset(&mut merged, step * (*idx as f64));
                *idx += 1;
            }
            InlineItem::Anonymous {
                ty,
                positional_args,
                props,
                modifiers: merged,
                children,
            }
        },
        InlineItem::ForLoop {
            var,
            index_var,
            iterable,
            body,
            span,
        } => InlineItem::ForLoop {
            var,
            index_var,
            iterable,
            body: body
                .into_iter()
                .map(|child| apply_slot_scope_to_item(child, item_base, stagger_s, idx))
                .collect(),
            span,
        },
        other => other,
    }
}

pub(super) fn has_any_slot_marker(stmts: &[Stmt]) -> bool {
    let mut found = false;
    crate::walk::walk_stmts(stmts, &mut |stmt| {
        if found {
            return;
        }
        if let Stmt::ActorDecl { children, .. } = stmt {
            crate::walk::walk_inline_items(children, &mut |item| {
                if matches!(item, InlineItem::SlotMarker { .. }) {
                    found = true;
                }
            });
        }
    });
    found
}

pub(super) fn collect_slot_names(body: &[Stmt]) -> Vec<String> {
    let mut names = Vec::new();
    crate::walk::walk_stmts(body, &mut |stmt| {
        if let Stmt::ActorDecl {
            label, children, ..
        } = stmt
        {
            if has_slot_marker(children) {
                names.push(label.clone());
            }
            crate::walk::walk_inline_items(children, &mut |item| {
                if let InlineItem::Labeled {
                    label, children, ..
                } = item
                    && has_slot_marker(children)
                {
                    names.push(label.clone());
                }
            });
        }
    });
    names
}

pub(super) fn resolve_slots(
    stmts: &[Stmt],
    slot_fills: &HashMap<String, (Vec<Modifier>, Vec<InlineItem>)>,
) -> Vec<Stmt> {
    let mut out = stmts.to_vec();
    crate::walk::walk_stmts_mut(&mut out, &mut |stmt| {
        let Stmt::ActorDecl {
            is_anonymous,
            label,
            children,
            ..
        } = stmt
        else {
            return;
        };
        if has_slot_marker(children) {
            let component_mods = slot_marker_modifiers(children);
            let defaults: Vec<InlineItem> = children
                .iter()
                .filter(|item| !matches!(item, InlineItem::SlotMarker { .. }))
                .cloned()
                .collect();
            *children = if let Some((caller_mods, items)) = slot_fills.get(label) {
                apply_slot_scope_to_items(items.clone(), &component_mods, caller_mods)
            } else if !defaults.is_empty() {
                apply_slot_scope_to_items(defaults, &component_mods, &[])
            } else {
                Vec::new()
            };
            *is_anonymous = false;
        } else {
            // Slots may sit deeper inside nested containers (e.g. a
            // Col inside a Col inside the component body) — recurse.
            *children = resolve_slots_in_items(children, slot_fills);
        }
    });
    out
}

/// Resolve `@slot` fills in container children at any nesting depth. A
/// container whose direct children contain a slot marker is replaced by its
/// fill (or its non-marker defaults when unfilled); other containers are
/// recursed into.
pub(super) fn resolve_slots_in_items(
    items: &[InlineItem],
    slot_fills: &HashMap<String, (Vec<Modifier>, Vec<InlineItem>)>,
) -> Vec<InlineItem> {
    items
        .iter()
        .flat_map(|item| match item {
            InlineItem::Labeled {
                span,
                label,
                array_index,
                ty,
                positional_args,
                props,
                modifiers,
                children,
            } => {
                if has_slot_marker(children) {
                    let component_mods = slot_marker_modifiers(children);
                    let replacement = if let Some((caller_mods, fill_items)) = slot_fills.get(label)
                    {
                        apply_slot_scope_to_items(fill_items.clone(), &component_mods, caller_mods)
                    } else {
                        let defaults: Vec<InlineItem> = children
                            .iter()
                            .filter(|i| !matches!(i, InlineItem::SlotMarker { .. }))
                            .cloned()
                            .collect();
                        apply_slot_scope_to_items(defaults, &component_mods, &[])
                    };
                    vec![InlineItem::Labeled {
                        span: *span,
                        label: label.clone(),
                        array_index: array_index.clone(),
                        ty: ty.clone(),
                        positional_args: positional_args.clone(),
                        props: props.clone(),
                        modifiers: modifiers.clone(),
                        children: replacement,
                    }]
                } else {
                    let children = resolve_slots_in_items(children, slot_fills);
                    vec![InlineItem::Labeled {
                        span: *span,
                        label: label.clone(),
                        array_index: array_index.clone(),
                        ty: ty.clone(),
                        positional_args: positional_args.clone(),
                        props: props.clone(),
                        modifiers: modifiers.clone(),
                        children,
                    }]
                }
            },
            InlineItem::SlotFill {
                slot,
                modifiers,
                items,
            } => vec![InlineItem::SlotFill {
                slot: slot.clone(),
                modifiers: modifiers.clone(),
                items: resolve_slots_in_items(items, slot_fills),
            }],
            InlineItem::Anonymous {
                ty,
                positional_args,
                props,
                modifiers,
                children,
            } => vec![InlineItem::Anonymous {
                ty: ty.clone(),
                positional_args: positional_args.clone(),
                props: props.clone(),
                modifiers: modifiers.clone(),
                children: resolve_slots_in_items(children, slot_fills),
            }],
            InlineItem::ForLoop {
                var,
                index_var,
                iterable,
                body,
                span,
            } => vec![InlineItem::ForLoop {
                var: var.clone(),
                index_var: index_var.clone(),
                iterable: iterable.clone(),
                body: resolve_slots_in_items(body, slot_fills),
                span: *span,
            }],
            other => vec![other.clone()],
        })
        .collect()
}
