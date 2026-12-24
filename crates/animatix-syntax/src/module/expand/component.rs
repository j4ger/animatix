use super::*;
use crate::visit::{AstFolder, walk_fold_stmt};
use std::borrow::Cow;

/// Resolve a particle component in the same lexical scope as an ordinary instance.
/// Its constructor stays private to the emitter and never enters the scene graph.
pub(super) fn expand_particle_shape<'a>(
    ty: &str,
    props: &'a [Property],
    components: &HashMap<String, ComponentEntry>,
    ctx: &mut ExpansionCtx,
) -> Cow<'a, [Property]> {
    if ty != "Emitter" {
        return Cow::Borrowed(props);
    }
    let mut props = props.to_vec();
    for prop in props.iter_mut().filter(|p| p.name == "particle_shape") {
        let name = match &prop.value {
            Expr::Ident(name) => name.clone(),
            Expr::QualifiedPath(parts) => parts.join("::"),
            _ => continue,
        };
        if let Some(component) = components.get(&name) {
            if let Some(param) = component.definition.params.iter().find(|p| p.default.is_none()) {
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
    Cow::Owned(props)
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
                op,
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
                    op,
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
                is_default,
                target,
                property,
                alias,
                owner,
                span,
            } => Stmt::PublicProp {
                is_default,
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
pub(super) fn stmt_to_inline_item(stmt: &Stmt) -> Option<InlineItem> {
    match stmt {
        Stmt::ActorDecl {
            span,
            label,
            array_index,
            ty,
            positional_args,
            props,
            modifiers,
            children,
            ..
        } => Some(InlineItem::Labeled {
            span: *span,
            label: label.clone(),
            array_index: array_index.clone(),
            ty: ty.clone(),
            positional_args: positional_args.clone(),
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
    "above",
    "below",
    "left_of",
    "right_of",
    "gap",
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

    let mut bindings = component_bindings(&component.definition.params, instance_props);
    let state_prefix = instance_label.replace('.', "__");
    for state_name in collect_pub_state_names(&component.definition.body) {
        let hygienic = format!("{state_prefix}__{state_name}");
        bindings.insert(state_name, Expr::Ident(hygienic));
    }
    let component_captures = component_capture_names(&component.definition.params, instance_props);
    let known_labels = collect_labels(&component.definition.body);

    let slot_fills = collect_instance_slots(instance_children, component, instance_label, ctx);

    // Resolve slots before rewriting their original labels. When there are no
    // slot fills and the body has no slot markers, borrow the body directly
    // instead of deep-cloning the component AST.
    let resolved: std::borrow::Cow<'_, [Stmt]> =
        if slot_fills.is_empty() && !has_any_slot_marker(&component.definition.body) {
            std::borrow::Cow::Borrowed(&component.definition.body)
        } else {
            std::borrow::Cow::Owned(resolve_slots(&component.definition.body, &slot_fills))
        };

    let domain = ctx.domain;
    let root_label = first_labeled_stmt(&resolved);
    let colliding_labels = collect_colliding_nested_labels(&component.definition.body);

    let rewritten = resolved
        .iter()
        .map(|stmt| rewrite_stmt(stmt, instance_label, None, &known_labels, &bindings))
        .collect::<Vec<_>>();
    let rewritten = if colliding_labels.is_empty() {
        rewritten
    } else {
        disambiguate_colliding_labels(rewritten, instance_label, &colliding_labels)
    };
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
    let mut has_default_export = false;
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
                is_default,
                target,
                property,
                alias,
                owner,
                span,
            } if owner.is_empty() => validate_and_bind_public_prop(
                is_default,
                target,
                property,
                alias,
                span,
                instance_label,
                &known_labels,
                component,
                &mut exported_aliases,
                &mut has_default_export,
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
                    | Stmt::Evolve { .. }
            ) {
                children.push(InlineItem::ComponentBody(vec![stmt]));
            } else {
                hoisted.push(stmt);
            }
            continue;
        }
        if domain != Domain::Model
            && let Stmt::ActorDecl {
                label, ty, props, ..
            } = &mut stmt
            && first_part.as_ref() == Some(label)
        {
            if let Some(size) = props.iter().find(|p| p.name == "size").cloned() {
                group_props.push(size);
                normalize_group_root_size(props);
            } else if ty == "Ellipse"
                && let Some(radius) = props.iter().find(|p| p.name == "radius")
            {
                let diameter = Expr::Binary(
                    Box::new(Expr::Num(2.0)),
                    crate::ast::BinaryOp::Mul,
                    Box::new(radius.value.clone()),
                );
                group_props.push(Property {
                    name: "size".to_string(),
                    value: Expr::Tuple(vec![diameter.clone(), diameter]),
                    trailing_comment: None,
                    value_span: radius.value_span,
                });
            }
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
        positional_args: Vec::new(),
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
    is_default: bool,
    target: Vec<TargetSegment>,
    property: String,
    alias: Option<String>,
    span: Option<crate::ast::Span>,
    instance_label: &str,
    known_labels: &HashSet<String>,
    component: &ComponentEntry,
    exported_aliases: &mut HashSet<String>,
    has_default_export: &mut bool,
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

    let conflict_reason = if is_default && *has_default_export {
        Some(format!(
            "Component '{}' can declare at most one `pub default` property",
            component.definition.name
        ))
    } else if !exported_aliases.insert(export_name.to_string()) {
        Some(format!(
            "Duplicate public property alias '{export_name}' on component '{}'",
            component.definition.name
        ))
    } else if animatix_core::builtins::caps_for_type("Group").is_some_and(|caps| {
        animatix_core::property::descriptor(export_name)
            .is_some_and(|desc| desc.applies_to(&caps, "Group"))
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

    if is_default {
        *has_default_export = true;
    }

    let owner = instance_label
        .split('.')
        .map(|segment| TargetSegment::Static(segment.to_string()))
        .collect();
    Some(Stmt::PublicProp {
        is_default,
        target,
        property,
        alias,
        owner,
        span,
    })
}

/// Detect local actor labels declared under more than one distinct enclosing
/// container inside a component body. Same-container re-declarations (morphs or
/// duplicate declarations in the exact same parent) and later assignments or
/// keyframes are not treated as cross-container collisions.
fn collect_colliding_nested_labels(body: &[Stmt]) -> HashMap<String, HashSet<Vec<String>>> {
    let mut parents_by_label: HashMap<String, HashSet<Vec<String>>> = HashMap::new();
    let mut chain = Vec::new();
    collect_decl_parents_in_stmts(body, &mut chain, &mut parents_by_label);
    parents_by_label.retain(|_, parents| parents.len() > 1);
    parents_by_label
}

fn collect_decl_parents_in_stmts(
    stmts: &[Stmt],
    chain: &mut Vec<String>,
    out: &mut HashMap<String, HashSet<Vec<String>>>,
) {
    for stmt in stmts {
        match stmt {
            Stmt::ActorDecl {
                is_anonymous,
                label,
                children,
                ..
            } => {
                if !is_anonymous && !label.is_empty() {
                    out.entry(label.clone()).or_default().insert(chain.clone());
                    chain.push(label.clone());
                    collect_decl_parents_in_inline_items(children, chain, out);
                    chain.pop();
                } else {
                    collect_decl_parents_in_inline_items(children, chain, out);
                }
            },
            Stmt::ForLoop { body, .. }
            | Stmt::Keyframe { body, .. }
            | Stmt::RelativeKeyframe { body, .. }
            | Stmt::RelativeEndKeyframe { body, .. }
            | Stmt::Sequence { body, .. }
            | Stmt::Stagger { body, .. }
            | Stmt::Always { body, .. }
            | Stmt::Evolve { body, .. } => collect_decl_parents_in_stmts(body, chain, out),
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                collect_decl_parents_in_stmts(then_branch, chain, out);
                if let Some(else_branch) = else_branch {
                    collect_decl_parents_in_stmts(else_branch, chain, out);
                }
            },
            Stmt::Match { arms, .. } => {
                for (_, arm_body) in arms {
                    collect_decl_parents_in_stmts(arm_body, chain, out);
                }
            },
            // Component/fn definitions own their own scopes; assignments and
            // reactive bindings are not actor declarations.
            _ => {},
        }
    }
}

fn collect_decl_parents_in_inline_items(
    items: &[InlineItem],
    chain: &mut Vec<String>,
    out: &mut HashMap<String, HashSet<Vec<String>>>,
) {
    for item in items {
        match item {
            InlineItem::Labeled {
                label, children, ..
            } => {
                if !label.is_empty() {
                    out.entry(label.clone()).or_default().insert(chain.clone());
                    chain.push(label.clone());
                    collect_decl_parents_in_inline_items(children, chain, out);
                    chain.pop();
                } else {
                    collect_decl_parents_in_inline_items(children, chain, out);
                }
            },
            InlineItem::Anonymous { children, .. } => {
                collect_decl_parents_in_inline_items(children, chain, out);
            },
            InlineItem::ForLoop { body, .. } => {
                collect_decl_parents_in_inline_items(body, chain, out);
            },
            InlineItem::ComponentBody(stmts) => {
                collect_decl_parents_in_stmts(stmts, chain, out);
            },
            InlineItem::SlotFill { .. }
            | InlineItem::SlotMarker
            | InlineItem::Expr(..)
            | InlineItem::LetDecl { .. } => {},
        }
    }
}

fn disambiguate_colliding_labels(
    statements: Vec<Stmt>,
    instance_label: &str,
    colliding_parents: &HashMap<String, HashSet<Vec<String>>>,
) -> Vec<Stmt> {
    let instance_segments: Vec<&str> = instance_label.split('.').collect();
    let mut disambiguator = CollidingLabelDisambiguator {
        instance_label,
        instance_segments,
        colliding_parents,
        parent_chain: Vec::new(),
    };
    disambiguator.fold_stmts(statements)
}

struct CollidingLabelDisambiguator<'a> {
    instance_label: &'a str,
    instance_segments: Vec<&'a str>,
    colliding_parents: &'a HashMap<String, HashSet<Vec<String>>>,
    parent_chain: Vec<String>,
}

impl CollidingLabelDisambiguator<'_> {
    fn local_label_from_rewritten<'b>(&self, rewritten: &'b str) -> Option<&'b str> {
        rewritten
            .strip_prefix(self.instance_label)
            .and_then(|rest| rest.strip_prefix('.'))
    }

    fn colliding_key<'b>(&self, local: &'b str) -> Option<&'b str> {
        if self.colliding_parents.contains_key(local) {
            Some(local)
        } else if let Some(base) = crate::ast::is_array_member_label(local)
            && self.colliding_parents.contains_key(base)
        {
            Some(base)
        } else {
            None
        }
    }

    fn resolve_scope_prefix(&self, key: &str) -> Option<&[String]> {
        let parents = self.colliding_parents.get(key)?;
        for len in (0..=self.parent_chain.len()).rev() {
            let candidate = &self.parent_chain[..len];
            if parents.contains(candidate) {
                return Some(candidate);
            }
        }
        None
    }

    fn disambiguate_rewritten_label(&self, rewritten: &str) -> String {
        let Some(local) = self.local_label_from_rewritten(rewritten) else {
            return rewritten.to_string();
        };
        let Some(key) = self.colliding_key(local) else {
            return rewritten.to_string();
        };
        let Some(prefix_chain) = self.resolve_scope_prefix(key) else {
            return rewritten.to_string();
        };
        if prefix_chain.is_empty() {
            rewritten.to_string()
        } else {
            format!("{}.{}.{}", self.instance_label, prefix_chain.join("."), local)
        }
    }

    fn disambiguate_target_path(&self, mut target: Vec<TargetSegment>) -> Vec<TargetSegment> {
        let prefix_len = self.instance_segments.len();
        if target.len() <= prefix_len {
            return target;
        }
        let matches_instance = target
            .iter()
            .take(prefix_len)
            .zip(&self.instance_segments)
            .all(|(seg, inst)| matches!(seg, TargetSegment::Static(s) if s == inst));
        if !matches_instance {
            return target;
        }
        let local = match &target[prefix_len] {
            TargetSegment::Static(s) => s.as_str(),
            _ => return target,
        };
        let Some(key) = self.colliding_key(local) else {
            return target;
        };
        let Some(prefix_chain) = self.resolve_scope_prefix(key) else {
            return target;
        };
        if prefix_chain.is_empty() {
            return target;
        }
        let insert: Vec<TargetSegment> =
            prefix_chain.iter().map(|s| TargetSegment::Static(s.clone())).collect();
        target.splice(prefix_len..prefix_len, insert);
        target
    }

    fn disambiguate_expr_path(&self, mut parts: Vec<String>) -> Vec<String> {
        let prefix_len = self.instance_segments.len();
        if parts.len() <= prefix_len {
            return parts;
        }
        let matches_instance = parts
            .iter()
            .take(prefix_len)
            .zip(&self.instance_segments)
            .all(|(seg, inst)| seg == inst);
        if !matches_instance {
            return parts;
        }
        let Some(key) = self.colliding_key(&parts[prefix_len]) else {
            return parts;
        };
        let Some(prefix_chain) = self.resolve_scope_prefix(key) else {
            return parts;
        };
        if prefix_chain.is_empty() {
            return parts;
        }
        parts.splice(prefix_len..prefix_len, prefix_chain.iter().cloned());
        parts
    }
}

impl AstFolder for CollidingLabelDisambiguator<'_> {
    fn fold_expr(&mut self, expr: Expr) -> Expr {
        match expr {
            Expr::Ident(name) => Expr::Ident(self.disambiguate_rewritten_label(&name)),
            Expr::Path(parts) => Expr::Path(self.disambiguate_expr_path(parts)),
            other => crate::visit::walk_fold_expr(self, other),
        }
    }

    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        match stmt {
            Stmt::ActorDecl {
                is_pub,
                is_anonymous,
                label,
                array_index,
                ty,
                positional_args,
                props,
                modifiers,
                children,
                span,
            } => {
                let new_label = if is_anonymous {
                    label.clone()
                } else {
                    self.disambiguate_rewritten_label(&label)
                };
                let array_index = array_index.map(|idx| self.fold_expr(idx));
                let positional_args =
                    positional_args.into_iter().map(|a| self.fold_positional_arg(a)).collect();
                let props = props.into_iter().map(|p| self.fold_property(p)).collect();
                let modifiers = modifiers.into_iter().map(|m| self.fold_modifier(m)).collect();
                let pushed = if is_anonymous {
                    None
                } else {
                    self.local_label_from_rewritten(&label).map(str::to_string)
                };
                let children = if let Some(local) = pushed {
                    self.parent_chain.push(local);
                    let out = children.into_iter().map(|c| self.fold_inline_item(c)).collect();
                    self.parent_chain.pop();
                    out
                } else {
                    children.into_iter().map(|c| self.fold_inline_item(c)).collect()
                };
                Stmt::ActorDecl {
                    is_pub,
                    is_anonymous,
                    label: new_label,
                    array_index,
                    ty,
                    positional_args,
                    props,
                    modifiers,
                    children,
                    span,
                }
            },
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                modifiers,
                easing,
                value_span,
                span,
            } => Stmt::Assignment {
                target: self.disambiguate_target_path(target),
                property,
                op,
                value: self.fold_expr(value),
                modifiers: modifiers.into_iter().map(|m| self.fold_modifier(m)).collect(),
                easing,
                value_span,
                span,
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                value_span,
                span,
            } => Stmt::ReactiveBinding {
                target: self.disambiguate_target_path(target),
                property,
                value: self.fold_expr(value),
                value_span,
                span,
            },
            Stmt::PublicProp {
                is_default,
                target,
                property,
                alias,
                owner,
                span,
            } => Stmt::PublicProp {
                is_default,
                target: self.disambiguate_target_path(target),
                property,
                alias,
                owner,
                span,
            },
            other @ (Stmt::ComponentDef(..) | Stmt::FnDecl { .. }) => other,
            other => walk_fold_stmt(self, other),
        }
    }

    fn fold_inline_item(&mut self, item: InlineItem) -> InlineItem {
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
                let new_label = self.disambiguate_rewritten_label(&label);
                let array_index = array_index.map(|idx| self.fold_expr(idx));
                let positional_args =
                    positional_args.into_iter().map(|a| self.fold_positional_arg(a)).collect();
                let props = props.into_iter().map(|p| self.fold_property(p)).collect();
                let modifiers = modifiers.into_iter().map(|m| self.fold_modifier(m)).collect();
                let pushed = self.local_label_from_rewritten(&label).map(str::to_string);
                let children = if let Some(local) = pushed {
                    self.parent_chain.push(local);
                    let out = children.into_iter().map(|c| self.fold_inline_item(c)).collect();
                    self.parent_chain.pop();
                    out
                } else {
                    children.into_iter().map(|c| self.fold_inline_item(c)).collect()
                };
                InlineItem::Labeled {
                    span,
                    label: new_label,
                    array_index,
                    ty,
                    positional_args,
                    props,
                    modifiers,
                    children,
                }
            },
            other => crate::visit::walk_fold_inline_item(self, other),
        }
    }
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

    fn expand_single_component_source(source: &str) -> Vec<Stmt> {
        let (stmts, errors) = crate::parser::parse_source(source);
        assert!(errors.is_empty(), "unexpected parse errors: {errors:?}");
        let stmts = stmts.expect("source parses");
        let mut components = std::collections::HashMap::new();
        for stmt in &stmts {
            if let Stmt::ComponentDef(def, _) = stmt {
                components.insert(
                    def.name.clone(),
                    ComponentEntry {
                        definition: def.clone(),
                        methods: Default::default(),
                        source_path: std::path::PathBuf::new(),
                    },
                );
            }
        }
        expand_statements(&stmts, &components).statements
    }

    fn collect_child_labels_by_parent(stmts: &[Stmt]) -> Vec<(String, Vec<String>)> {
        let mut out = Vec::new();
        for stmt in stmts {
            if let Stmt::ActorDecl {
                label, children, ..
            } = stmt
            {
                let mut names = Vec::new();
                for child in children {
                    if let InlineItem::Labeled {
                        label: child_label,
                        children: grandchildren,
                        ..
                    } = child
                    {
                        names.push(child_label.clone());
                        let sub: Vec<String> = grandchildren
                            .iter()
                            .filter_map(|item| match item {
                                InlineItem::Labeled { label, .. } => Some(label.clone()),
                                _ => None,
                            })
                            .collect();
                        if !sub.is_empty() {
                            out.push((child_label.clone(), sub));
                        }
                    }
                }
                if !names.is_empty() {
                    out.push((label.clone(), names));
                }
            }
        }
        out
    }

    #[test]
    fn sibling_containers_disambiguate_colliding_child_labels_and_refs() {
        let source = r#"
component Ripples() {
    rip1_plane: Plane {
        ring: Circle, radius: 16
        dot: Circle, radius: 4, at: ring.center
    }
    rip2_plane: Plane {
        ring: Circle, radius: 16
        dot: Circle, radius: 4, at: ring.center
    }
    holder: Group {
        unique_child: Rect, size: (10, 10)
    }
}
store: Ripples
"#;
        let expanded = expand_single_component_source(source);
        let pairs = collect_child_labels_by_parent(&expanded);

        let rip1_children = pairs
            .iter()
            .find(|(parent, _)| parent == "store.rip1_plane")
            .map(|(_, c)| c.as_slice())
            .expect("rip1_plane children");
        assert_eq!(rip1_children, &["store.rip1_plane.ring", "store.rip1_plane.dot"]);

        let rip2_children = pairs
            .iter()
            .find(|(parent, _)| parent == "store.rip2_plane")
            .map(|(_, c)| c.as_slice())
            .expect("rip2_plane children");
        assert_eq!(rip2_children, &["store.rip2_plane.ring", "store.rip2_plane.dot"]);

        // Unique nested child keeps flat backward-compatible label.
        let holder_children = pairs
            .iter()
            .find(|(parent, _)| parent == "store.holder")
            .map(|(_, c)| c.as_slice())
            .expect("holder children");
        assert_eq!(holder_children, &["store.unique_child"]);

        // Verify same-container `at: ring.center` references are also disambiguated.
        let store_children = match &expanded[0] {
            Stmt::ActorDecl { children, .. } => children,
            other => panic!("expected root group, got {other:?}"),
        };
        for (plane_label, expected_ref) in [
            ("store.rip1_plane", vec!["store", "rip1_plane", "ring", "center"]),
            ("store.rip2_plane", vec!["store", "rip2_plane", "ring", "center"]),
        ] {
            let dot_at = store_children.iter().find_map(|item| match item {
                InlineItem::Labeled {
                    label, children, ..
                } if label == plane_label => children.iter().find_map(|child| match child {
                    InlineItem::Labeled { label, props, .. } if label.ends_with(".dot") => {
                        props.iter().find(|p| p.name == "at").map(|p| p.value.clone())
                    },
                    _ => None,
                }),
                _ => None,
            });
            assert_eq!(
                dot_at,
                Some(Expr::Field(
                    Box::new(Expr::Ident(expected_ref[..expected_ref.len() - 1].join("."))),
                    expected_ref[expected_ref.len() - 1].to_string(),
                )),
                "unexpected at-ref in {plane_label}"
            );
        }
    }

    #[test]
    fn same_parent_duplicate_declaration_is_not_hidden() {
        let source = r#"
pub component DupSameParent() {
    rip1_plane: Group {
        ring: Circle, radius: 16
        ring: Circle, radius: 24
    }
}
store: DupSameParent
"#;
        let expanded = expand_single_component_source(source);
        let pairs = collect_child_labels_by_parent(&expanded);
        let rip1_children = pairs
            .iter()
            .find(|(parent, _)| parent == "store.rip1_plane")
            .map(|(_, c)| c.as_slice())
            .expect("rip1_plane children");
        assert_eq!(rip1_children, &["store.ring", "store.ring"]);
    }

    #[test]
    fn anonymous_container_does_not_produce_empty_dot_segment() {
        let source = r#"
component AnonSibling() {
    Group: {
        ring: Circle, radius: 12
    }
    rip2_plane: Plane {
        ring: Circle, radius: 16
    }
}
store: AnonSibling
"#;
        let (stmts, errors) = crate::parser::parse_source(source);
        // Fallback: if `Group: { ... }` is not the anonymous container syntax,
        // construct the anonymous container AST node directly to test the pass.
        let stmts = if errors.is_empty() {
            stmts.expect("source parses")
        } else {
            let base = r#"
component AnonSibling() {
    holder: Group {
        ring: Circle, radius: 12
    }
    rip2_plane: Plane {
        ring: Circle, radius: 16
    }
}
store: AnonSibling
"#;
            let (mut s, e) = crate::parser::parse_source(base);
            assert!(e.is_empty(), "base parse errors: {e:?}");
            let mut s = s.take().expect("base parses");
            if let Stmt::ComponentDef(def, _) = &mut s[0]
                && let Stmt::ActorDecl {
                    is_anonymous,
                    label,
                    ..
                } = &mut def.body[0]
            {
                *is_anonymous = true;
                label.clear();
            }
            s
        };
        let mut components = std::collections::HashMap::new();
        for stmt in &stmts {
            if let Stmt::ComponentDef(def, _) = stmt {
                components.insert(
                    def.name.clone(),
                    ComponentEntry {
                        definition: def.clone(),
                        methods: Default::default(),
                        source_path: std::path::PathBuf::new(),
                    },
                );
            }
        }
        let expanded = expand_statements(&stmts, &components).statements;
        let store_children = match &expanded[0] {
            Stmt::ActorDecl { children, .. } => children,
            other => panic!("expected root group, got {other:?}"),
        };
        let mut labels = Vec::new();
        for item in store_children {
            match item {
                InlineItem::Anonymous { children, .. } | InlineItem::Labeled { children, .. } => {
                    for child in children {
                        if let InlineItem::Labeled { label, .. } = child {
                            labels.push(label.clone());
                        }
                    }
                },
                _ => {},
            }
        }
        assert!(labels.contains(&"store.ring".to_string()), "got {labels:?}");
        assert!(labels.contains(&"store.rip2_plane.ring".to_string()), "got {labels:?}");
        assert!(!labels.iter().any(|l| l.contains("..")), "broken dotted label in {labels:?}");
    }

    #[test]
    fn keyframe_assignment_does_not_count_as_duplicate_declaration() {
        let source = r#"
component SingleWithAnim() {
    rip1_plane: Group {
        ring: Circle, radius: 16
    }
    always {
        ring.opacity = 0.5
    }
}
store: SingleWithAnim
"#;
        let expanded = expand_single_component_source(source);
        let pairs = collect_child_labels_by_parent(&expanded);
        let rip1_children = pairs
            .iter()
            .find(|(parent, _)| parent == "store.rip1_plane")
            .map(|(_, c)| c.as_slice())
            .expect("rip1_plane children");
        assert_eq!(rip1_children, &["store.ring"]);
    }
}
