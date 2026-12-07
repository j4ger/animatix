use super::*;
use crate::visit::{AstFolder, walk_fold_stmt};

/// Resolve a particle component in the same lexical scope as an ordinary instance.
/// Its constructor stays private to the emitter and never enters the scene graph.
pub(super) fn expand_particle_shape(
    ty: &str,
    props: &[Property],
    components: &HashMap<String, ComponentEntry>,
    ctx: &mut ExpansionCtx,
) -> Vec<Property> {
    let mut props = props.to_vec();
    if ty == "Emitter" {
        for prop in props.iter_mut().filter(|p| p.name == "particle_shape") {
            let name = match &prop.value {
                Expr::Ident(name) => name.clone(),
                Expr::QualifiedPath(parts) => parts.join("::"),
                _ => continue,
            };
            if let Some(component) = components.get(&name) {
                if let Some(param) =
                    component.definition.params.iter().find(|p| p.default.is_none())
                {
                    use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
                    ctx.diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidPropertyValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Particle shape {name} needs a default for its parameter '{}'",
                                param.name
                            ),
                        )
                        .with_subject("particle_shape"),
                    );
                    continue;
                }
                let (statements, instance_methods) = expand_component_instance(
                    crate::module::PARTICLE_TEMPLATE_ROOT,
                    &None,
                    &[],
                    &[],
                    component,
                    components,
                    ctx,
                );
                prop.value = Expr::Timeline(crate::ast::PlanBody {
                    statements,
                    instance_methods,
                });
            }
        }
    }
    props
}

pub(super) fn expand_statements_inner(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
    ctx: &mut ExpansionCtx,
) -> (Vec<Stmt>, InstanceFnRegistry) {
    let mut expanded = Vec::new();
    let mut registry = InstanceFnRegistry::new();
    for stmt in statements {
        expand_stmt_into(stmt, components, &mut expanded, &mut registry, ctx);
    }
    (expanded, registry)
}

pub(super) fn expand_actor_children(
    ty: &str,
    items: &[InlineItem],
    components: &HashMap<String, ComponentEntry>,
    registry: &mut InstanceFnRegistry,
    ctx: &mut ExpansionCtx,
) -> (Vec<InlineItem>, Vec<Stmt>) {
    ctx.in_domain(ctx.domain.children(ty), |ctx| {
        expand_inline_items(items, components, registry, ctx)
    })
}

/// Expand inline components. Append hoisted behavior (`always`, assignments,
/// reactive bindings) to the outer statement list: it has no inline form and
/// already targets the instance's dotted labels.
fn expand_inline_items(
    items: &[InlineItem],
    components: &HashMap<String, ComponentEntry>,
    registry: &mut InstanceFnRegistry,
    ctx: &mut ExpansionCtx,
) -> (Vec<InlineItem>, Vec<Stmt>) {
    let mut result = Vec::new();
    let mut hoisted = Vec::new();
    for item in items {
        match item {
            InlineItem::Labeled {
                span,
                label,
                array_index,
                ty,
                props,
                modifiers,
                children,
            } => {
                if let Some(component) = components.get(ty) {
                    let (instance_stmts, instance_registry) = expand_component_instance(
                        label,
                        array_index,
                        props,
                        children,
                        component,
                        components,
                        ctx,
                    );
                    let instance_stmts =
                        carry_instance_declaration(instance_stmts, array_index, *span);
                    merge_registry(registry, instance_registry);
                    for stmt in instance_stmts {
                        if matches!(stmt, Stmt::PublicProp { .. }) {
                            result.push(InlineItem::ComponentBody(vec![stmt]));
                        } else {
                            match stmt_to_inline_item(&stmt) {
                                Some(inline) => result.push(inline),
                                None => hoisted.push(stmt),
                            }
                        }
                    }
                } else {
                    let (expanded_children, nested_hoisted) =
                        expand_actor_children(ty, children, components, registry, ctx);
                    hoisted.extend(nested_hoisted);
                    result.push(InlineItem::Labeled {
                        span: *span,
                        label: label.clone(),
                        array_index: array_index.clone(),
                        ty: ty.clone(),
                        props: expand_particle_shape(ty, props, components, ctx),
                        modifiers: modifiers.clone(),
                        children: expanded_children,
                    });
                }
            },
            InlineItem::Anonymous {
                ty,
                props,
                modifiers,
                children,
            } => {
                if let Some(component) = components.get(ty) {
                    let anon_label = ctx.next_anon_label();
                    let (instance_stmts, instance_registry) = expand_component_instance(
                        &anon_label,
                        &None,
                        props,
                        children,
                        component,
                        components,
                        ctx,
                    );
                    merge_registry(registry, instance_registry);
                    for stmt in instance_stmts {
                        if matches!(stmt, Stmt::PublicProp { .. }) {
                            result.push(InlineItem::ComponentBody(vec![stmt]));
                        } else {
                            match stmt_to_inline_item(&stmt) {
                                Some(inline) => result.push(inline),
                                None => hoisted.push(stmt),
                            }
                        }
                    }
                } else {
                    let (expanded_children, nested_hoisted) =
                        expand_actor_children(ty, children, components, registry, ctx);
                    hoisted.extend(nested_hoisted);
                    result.push(InlineItem::Anonymous {
                        ty: ty.clone(),
                        props: expand_particle_shape(ty, props, components, ctx),
                        modifiers: modifiers.clone(),
                        children: expanded_children,
                    });
                }
            },
            InlineItem::ForLoop {
                var,
                index_var,
                iterable,
                body,
            } => {
                let (expanded_body, nested_hoisted) =
                    expand_inline_items(body, components, registry, ctx);
                // Inline loops cannot contain these statements. Hoist them
                // to the enclosing list, where they run once at build time.
                hoisted.extend(nested_hoisted);
                result.push(InlineItem::ForLoop {
                    var: var.clone(),
                    index_var: index_var.clone(),
                    iterable: iterable.clone(),
                    body: expanded_body,
                });
            },
            InlineItem::ComponentBody(_) | InlineItem::SlotMarker => result.push(item.clone()),
            InlineItem::SlotFill { slot, items } => {
                let (expanded, nested_hoisted) = ctx.in_domain(
                    if ctx.domain == Domain::Model {
                        Domain::Surface
                    } else {
                        ctx.domain
                    },
                    |ctx| expand_inline_items(items, components, registry, ctx),
                );
                hoisted.extend(nested_hoisted);
                result.push(InlineItem::SlotFill {
                    slot: slot.clone(),
                    items: expanded,
                });
            },
            InlineItem::Expr(expr, span) => {
                result.push(InlineItem::Expr(expr.clone(), *span));
            },
        }
    }
    (result, hoisted)
}

/// The wrapper represents the caller's declaration, including its source and deferred index.
pub(super) fn carry_instance_declaration(
    mut statements: Vec<Stmt>,
    index: &Option<Expr>,
    source: Option<crate::ast::Span>,
) -> Vec<Stmt> {
    if let Some(Stmt::ActorDecl {
        array_index, span, ..
    }) = statements.first_mut()
    {
        *array_index = index.clone();
        *span = source;
    }
    statements
}

/// Attach the root index to assignments and actions so they address the
/// concrete instance. Keep declaration labels for hierarchy construction.
fn specialize_component_references(
    statements: Vec<Stmt>,
    instance_label: &str,
    index: Option<&Expr>,
) -> Vec<Stmt> {
    let Some(index) = index else {
        return statements;
    };
    let mut folder = ComponentIndexFolder {
        root: instance_label,
        index,
    };
    folder.fold_stmts(statements)
}

struct ComponentIndexFolder<'a> {
    root: &'a str,
    index: &'a Expr,
}

impl AstFolder for ComponentIndexFolder<'_> {
    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        match stmt {
            Stmt::Assignment {
                target,
                property,
                value,
                modifiers,
                easing,
                value_span,
                span,
            } => {
                let target = self.specialize_target_path(target);
                Stmt::Assignment {
                    target,
                    property,
                    value: self.fold_expr(value),
                    modifiers: modifiers.into_iter().map(|m| self.fold_modifier(m)).collect(),
                    easing,
                    value_span,
                    span,
                }
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                value_span,
                span,
            } => Stmt::ReactiveBinding {
                target: self.specialize_target_path(target),
                property,
                value: self.fold_expr(value),
                value_span,
                span,
            },
            Stmt::PublicProp {
                target,
                property,
                alias,
                owner,
                span,
            } => Stmt::PublicProp {
                target: self.specialize_target_path(target),
                property,
                alias,
                owner: self.specialize_target_path(owner),
                span,
            },
            other => walk_fold_stmt(self, other),
        }
    }
}

impl ComponentIndexFolder<'_> {
    fn specialize_target_path(
        &self,
        mut target: Vec<crate::ast::TargetSegment>,
    ) -> Vec<crate::ast::TargetSegment> {
        let root_segments: Vec<&str> = self.root.split('.').collect();
        let root_len = root_segments.len();
        if target.len() < root_len {
            return target;
        }
        let matches_root = target.iter().take(root_len).zip(&root_segments).all(
            |(segment, root_segment)| {
                matches!(segment, crate::ast::TargetSegment::Static(label) if label == root_segment)
            },
        );
        if matches_root {
            target[root_len - 1] = crate::ast::TargetSegment::Indexed {
                base: root_segments[root_len - 1].to_string(),
                index: Box::new(self.index.clone()),
            };
        }
        target
    }
}

fn is_inline_structure(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::ActorDecl { .. } => true,
        Stmt::ForLoop {
            body, modifiers, ..
        } => {
            modifiers.is_empty()
                && body.iter().any(|item| !matches!(item, Stmt::Comment(..)))
                && body
                    .iter()
                    .all(|item| matches!(item, Stmt::Comment(..)) || is_inline_structure(item))
        },
        _ => false,
    }
}

/// Preserve structural loops in the instance's coordinate domain.
fn stmt_to_inline_item(stmt: &Stmt) -> Option<InlineItem> {
    match stmt {
        Stmt::ActorDecl {
            span,
            label,
            array_index,
            ty,
            props,
            modifiers,
            children,
            ..
        } => Some(InlineItem::Labeled {
            span: *span,
            label: label.clone(),
            array_index: array_index.clone(),
            ty: ty.clone(),
            props: props.clone(),
            modifiers: modifiers.clone(),
            children: children.clone(),
        }),
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            ..
        } if is_inline_structure(stmt) => Some(InlineItem::ForLoop {
            var: var.clone(),
            index_var: index_var.clone(),
            iterable: iterable.clone(),
            body: body.iter().filter_map(stmt_to_inline_item).collect(),
        }),
        _ => None,
    }
}

/// Universal actor properties that may be written directly on a component
/// instance. They apply to its Group, independently of the named parts.
/// Props sharing a name with a component parameter remain template bindings.
pub(crate) const INSTANCE_FORWARDED_PROPS: &[&str] = &[
    "opacity",
    "at",
    "anchor",
    "offset",
    "elevation",
    "contact_shadow",
    "xyz",
    "rotate_deg",
];

fn collect_instance_slots(
    children: &[InlineItem],
    component: &ComponentEntry,
    instance_label: &str,
    ctx: &mut ExpansionCtx,
) -> HashMap<String, Vec<InlineItem>> {
    use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
    let mut fills = HashMap::new();
    let mut items = children
        .iter()
        .filter_map(|item| match item {
            InlineItem::SlotFill { slot, items } => Some((slot, items)),
            _ => None,
        })
        .peekable();
    if items.peek().is_none() {
        return fills;
    }
    let names = collect_slot_names(&component.definition.body);
    for (slot, items) in items {
        let message = if !names.contains(slot) {
            Some(format!(
                "Component '{}' has no slot '@{slot}'. Available slots: {}.",
                component.definition.name,
                if names.is_empty() {
                    "none".to_owned()
                } else {
                    names.join(", ")
                },
            ))
        } else if fills.contains_key(slot) {
            Some(format!("Slot '@{slot}' is filled more than once on '{instance_label}'."))
        } else {
            None
        };
        if let Some(message) = message {
            ctx.diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidComponentSlot,
                    DiagnosticPhase::Build,
                    message,
                )
                .with_subject(instance_label),
            );
        }
        if names.contains(slot) {
            fills.insert(slot.clone(), items.clone());
        }
    }
    fills
}

pub(super) fn expand_component_instance(
    instance_label: &str,
    instance_array_index: &Option<Expr>,
    instance_props: &[Property],
    instance_children: &[InlineItem],
    component: &ComponentEntry,
    components: &HashMap<String, ComponentEntry>,
    ctx: &mut ExpansionCtx,
) -> (Vec<Stmt>, InstanceFnRegistry) {
    // Retain the existing resource budget. Repeated active definitions alone
    // are not proof of a cycle: finite same-type slot nesting can be legal.
    if ctx.depth >= MAX_EXPANSION_DEPTH {
        use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
        let chain = ctx
            .active
            .iter()
            .map(|(_, name, instance)| format!("{name}({instance})"))
            .chain(std::iter::once(format!("{}({instance_label})", component.definition.name)))
            .collect::<Vec<_>>()
            .join(" -> ");
        let code = DiagnosticCode::ComponentExpansionDepthExceeded;
        let message = format!(
            "Component expansion exceeds the guarded depth budget of {MAX_EXPANSION_DEPTH}; possible recursive reference: {chain}"
        );
        ctx.diagnostics.push(
            Diagnostic::error(code, DiagnosticPhase::Build, message)
                .with_subject(instance_label)
                .with_path(&component.source_path),
        );
        return (Vec::new(), InstanceFnRegistry::new());
    }
    ctx.depth += 1;
    ctx.active.push((
        component.source_path.clone(),
        component.definition.name.clone(),
        instance_label.to_string(),
    ));

    // Slot fills keep caller names; the component's defining module wins
    // when both scopes define a name.
    let scoped_components = ctx.component_scope(&component.source_path).map(|scope| {
        let mut merged = components.clone();
        merged.extend(scope.iter().map(|(name, entry)| (name.clone(), entry.clone())));
        merged
    });
    let components_for_body = scoped_components.as_ref().unwrap_or(components);

    let bindings = component_bindings(&component.definition.params, instance_props);
    let component_captures = component_capture_names(&component.definition.params, instance_props);
    let known_labels = collect_labels(&component.definition.body);

    let slot_fills = collect_instance_slots(instance_children, component, instance_label, ctx);

    // Resolve slots before rewriting their original labels.
    let resolved = resolve_slots(&component.definition.body, &slot_fills);

    let domain = ctx.domain;
    let root_label = first_labeled_stmt(&resolved);

    let rewritten = resolved
        .iter()
        .map(|stmt| rewrite_stmt(stmt, instance_label, None, &known_labels, &bindings))
        .collect::<Vec<_>>();
    let rewritten =
        specialize_component_references(rewritten, instance_label, instance_array_index.as_ref());

    // Forward instance placement to the root or wrapper Group. Appended
    // properties win over authored defaults in the build.
    let forwarded: Vec<Property> = instance_props
        .iter()
        .filter(|p| {
            INSTANCE_FORWARDED_PROPS.contains(&p.name.as_str())
                && !component.definition.params.iter().any(|param| param.name == p.name)
        })
        .cloned()
        .collect();

    let mut instance_methods: HashMap<String, crate::module::FnTemplate> = HashMap::new();
    let mut exported_aliases: HashSet<String> = HashSet::new();
    let filtered: Vec<Stmt> = rewritten
        .into_iter()
        .filter_map(|stmt| match stmt {
            Stmt::FnDecl {
                is_pub,
                name,
                params,
                return_type,
                body,
                span,
            } => {
                instance_methods.insert(
                    name,
                    crate::module::FnTemplate {
                        params,
                        return_type,
                        body: specialize_component_references(
                            super::stmt::expand_embedded_plans_in_stmts(
                                &body,
                                components_for_body,
                                ctx,
                            ),
                            instance_label,
                            instance_array_index.as_ref(),
                        ),
                        is_pub,
                        definition_path: component.source_path.clone(),
                        span,
                        instance_index: instance_array_index.clone(),
                        component_captures: component_captures.clone(),
                    },
                );
                None
            },
            Stmt::PublicProp {
                target,
                property,
                alias,
                owner,
                span,
            } if owner.is_empty() => validate_and_bind_public_prop(
                target,
                property,
                alias,
                span,
                instance_label,
                &known_labels,
                component,
                &mut exported_aliases,
                ctx,
            ),
            other => Some(other),
        })
        .collect();

    let (expanded_stmts, mut registry) =
        expand_statements_inner(&filtered, components_for_body, ctx);
    specialize_nested_instance_methods(
        &mut registry,
        instance_label,
        instance_array_index.as_ref(),
    );
    let expanded_stmts = specialize_component_references(
        expanded_stmts,
        instance_label,
        instance_array_index.as_ref(),
    );
    if !instance_methods.is_empty() {
        registry.insert(instance_label.to_string(), instance_methods);
    }
    ctx.depth -= 1;
    ctx.active.pop();

    assemble_component_instance(
        expanded_stmts,
        instance_label,
        root_label.as_deref(),
        domain,
        forwarded,
        registry,
    )
}

fn assemble_component_instance(
    expanded_stmts: Vec<Stmt>,
    instance_label: &str,
    root_label: Option<&str>,
    domain: Domain,
    forwarded: Vec<Property>,
    registry: InstanceFnRegistry,
) -> (Vec<Stmt>, InstanceFnRegistry) {
    let mut children = Vec::new();
    let mut hoisted = Vec::new();
    let mut group_props = forwarded;
    let first_part = root_label.map(|name| format!("{instance_label}.{name}"));
    for mut stmt in expanded_stmts {
        if !is_inline_structure(&stmt) {
            if matches!(
                stmt,
                Stmt::LetDecl { .. }
                    | Stmt::Conditional { .. }
                    | Stmt::Match { .. }
                    | Stmt::ForLoop { .. }
                    | Stmt::Sequence { .. }
                    | Stmt::Stagger { .. }
            ) {
                children.push(InlineItem::ComponentBody(vec![stmt]));
            } else {
                hoisted.push(stmt);
            }
            continue;
        }
        if domain != Domain::Model
            && let Stmt::ActorDecl { label, props, .. } = &mut stmt
            && first_part.as_ref() == Some(label)
            && let Some(size) = props.iter().find(|p| p.name == "size").cloned()
        {
            group_props.push(size);
            normalize_group_root_size(props);
        }
        if let Some(inline) = stmt_to_inline_item(&stmt) {
            children.push(inline);
        } else {
            hoisted.push(stmt);
        }
    }
    let group = Stmt::ActorDecl {
        is_pub: false,
        is_anonymous: false,
        label: instance_label.to_string(),
        array_index: None,
        ty: "Group".to_string(),
        props: group_props,
        modifiers: vec![],
        children,
        span: None,
    };
    let mut out = vec![group];
    out.extend(hoisted);
    (out, registry)
}

/// Convert relative dimensions on a component's inner root to
/// `fill`; the wrapper Group owns the original authored dimensions.
fn normalize_group_root_size(props: &mut [Property]) {
    let Some(size) = props.iter_mut().find(|property| property.name == "size") else {
        return;
    };
    size.value = match crate::module::resource_markers::plain_argument(&size.value) {
        Expr::Tuple(axes) => Expr::Tuple(axes.iter().map(relative_axis_to_fill).collect()),
        Expr::Percent(_) => Expr::Ident("fill".to_string()),
        Expr::Str(value) if value == "fill" || is_percent_literal(value) => {
            Expr::Ident("fill".to_string())
        },
        _ => size.value.clone(),
    };
}

fn relative_axis_to_fill(axis: &Expr) -> Expr {
    match crate::module::resource_markers::plain_argument(axis) {
        Expr::Percent(_) => Expr::Ident("fill".to_string()),
        Expr::Str(value) if value == "fill" || is_percent_literal(value) => {
            Expr::Ident("fill".to_string())
        },
        Expr::Ident(value) if value == "fill" => Expr::Ident("fill".to_string()),
        _ => axis.clone(),
    }
}

fn is_percent_literal(value: &str) -> bool {
    value.strip_suffix('%').is_some_and(|number| number.parse::<f64>().is_ok())
}

/// Inherit the index in the first path segment of nested method targets
/// (e.g. `cards.badge`) unless the nested instance has its own index.
fn specialize_nested_instance_methods(
    registry: &mut InstanceFnRegistry,
    instance_label: &str,
    instance_index: Option<&Expr>,
) {
    let Some(index) = instance_index else {
        return;
    };
    for (label, methods) in registry {
        if !label.strip_prefix(instance_label).is_some_and(|rest| rest.starts_with('.')) {
            continue;
        }
        for template in methods.values_mut() {
            if template.instance_index.is_some() {
                continue;
            }
            template.body =
                specialize_component_references(template.body.clone(), instance_label, Some(index));
            template.instance_index = Some(index.clone());
        }
    }
}

pub(super) fn component_bindings(
    params: &[ParamDef],
    instance_props: &[Property],
) -> HashMap<String, Expr> {
    let mut bindings = HashMap::new();

    for param in params {
        if let Some(default) = &param.default {
            bindings.insert(param.name.clone(), default.clone());
        }
    }

    for prop in instance_props {
        bindings.insert(prop.name.clone(), prop.value.clone());
    }

    bindings
}

/// Collect the caller-scope names used to supply this component instance's
/// declared parameters. Component defaults are declared in the component's
/// own module, so they resolve through the method's definition context.
fn component_capture_names(params: &[ParamDef], instance_props: &[Property]) -> Vec<String> {
    let mut captures = std::collections::BTreeSet::new();
    for property in instance_props {
        if !params.iter().any(|param| param.name == property.name) {
            continue;
        }
        crate::walk::walk_expr(&property.value, &mut |expr| {
            if let Expr::Ident(name) = expr {
                captures.insert(name.clone());
            }
        });
    }
    captures.into_iter().collect()
}

pub(super) fn first_labeled_stmt(body: &[Stmt]) -> Option<String> {
    for stmt in body {
        if let Stmt::ActorDecl { label, .. } = stmt {
            return Some(label.clone());
        }
    }
    None
}

fn validate_and_bind_public_prop(
    target: Vec<TargetSegment>,
    property: String,
    alias: Option<String>,
    span: Option<crate::ast::Span>,
    instance_label: &str,
    known_labels: &HashSet<String>,
    component: &ComponentEntry,
    exported_aliases: &mut HashSet<String>,
    ctx: &mut ExpansionCtx,
) -> Option<Stmt> {
    use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
    let export_name = alias.as_deref().unwrap_or(property.as_str());
    let prefix_len = instance_label.split('.').count();

    if let Some(part_seg) = target.get(prefix_len)
        && !known_labels.contains(part_seg.label_str())
    {
        ctx.diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::UnknownTargetPath,
                DiagnosticPhase::Build,
                format!(
                    "Component '{}' has no part '{}' for public property '{export_name}'",
                    component.definition.name,
                    part_seg.label_str(),
                ),
            )
            .with_subject(instance_label)
            .with_ast_span(span),
        );
        return None;
    }

    let conflict_reason = if !exported_aliases.insert(export_name.to_string()) {
        Some(format!(
            "Duplicate public property alias '{export_name}' on component '{}'",
            component.definition.name
        ))
    } else if animatix_core::builtins::caps_for_type("Group").is_some_and(|caps| {
        animatix_core::property::descriptor(export_name)
            .is_some_and(|desc| desc.applicable.includes(&caps, "Group"))
    }) {
        Some(format!(
            "Public property alias '{export_name}' conflicts with built-in Group property '{export_name}'; use `as` to choose another name"
        ))
    } else {
        None
    };

    if let Some(message) = conflict_reason {
        ctx.diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                message,
            )
            .with_subject(instance_label)
            .with_ast_span(span),
        );
        return None;
    }

    let owner = instance_label
        .split('.')
        .map(|segment| TargetSegment::Static(segment.to_string()))
        .collect();
    Some(Stmt::PublicProp {
        target,
        property,
        alias,
        owner,
        span,
    })
}

#[cfg(test)]
mod component_index_tests {
    use super::*;
    use crate::ast::TargetSegment;

    #[test]
    fn dotted_instance_prefix_indexes_the_component_root_segment() {
        let index = Expr::Num(3.0);
        let folder = ComponentIndexFolder {
            root: "layout.cards",
            index: &index,
        };
        assert_eq!(
            folder.specialize_target_path(vec![
                TargetSegment::Static("layout".into()),
                TargetSegment::Static("cards".into()),
                TargetSegment::Static("title".into()),
            ]),
            vec![
                TargetSegment::Static("layout".into()),
                TargetSegment::Indexed {
                    base: "cards".into(),
                    index: Box::new(Expr::Num(3.0)),
                },
                TargetSegment::Static("title".into()),
            ]
        );
    }

    #[test]
    fn group_root_size_normalizes_only_literal_relative_axes() {
        let mut props = vec![Property {
            name: "size".into(),
            value: Expr::Tuple(vec![Expr::Str("50%".into()), Expr::Str("fit".into())]),
            value_span: None,
            trailing_comment: None,
        }];
        normalize_group_root_size(&mut props);
        assert_eq!(
            props[0].value,
            Expr::Tuple(vec![Expr::Ident("fill".into()), Expr::Str("fit".into())]),
        );
        assert_eq!(relative_axis_to_fill(&Expr::Num(120.0)), Expr::Num(120.0));
        assert_eq!(relative_axis_to_fill(&Expr::Ident("auto".into())), Expr::Ident("auto".into()));
    }
}
