use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use animatix_core::builtins::callable::TimelineBuiltin;
use animatix_core::callable::{CallableDescriptor, CallableParam, CallablePhase, CallableType};
use animatix_core::spatial::{FACES, role_for_type};
use animatix_syntax::ast::{Expr as StmtExpr, Stmt, TypeAnnotation};
use animatix_syntax::typing::Type;

use super::*;

struct StandardActorMethod {
    name: &'static str,
    build_and_frame: bool,
    action: Option<TimelineBuiltin>,
    item: CompletionItem,
}

static STANDARD_CALLABLE_COMPLETIONS: LazyLock<Vec<CompletionItem>> = LazyLock::new(|| {
    animatix_core::builtins::callable::callables()
        .iter()
        .map(|callable| {
            let name = if callable.namespace == "std" {
                callable.name.clone()
            } else {
                callable.qualified_name()
            };
            let insert_text = Some(format!("{name}("));
            CompletionItem {
                label: name,
                kind: CompletionKind::Callable,
                detail: Some(signature(callable)),
                detail_message: None,
                documentation: Some(callable.help.clone()),
                insert_text,
            }
        })
        .collect()
});

static STANDARD_CALLABLE_LABELS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    STANDARD_CALLABLE_COMPLETIONS.iter().map(|item| item.label.as_str()).collect()
});

static STANDARD_CALLABLES_BY_KEY: LazyLock<HashMap<String, &'static CallableDescriptor>> =
    LazyLock::new(|| {
        let mut map = HashMap::new();
        for callable in animatix_core::builtins::callable::callables() {
            map.entry(callable.qualified_name()).or_insert(callable);
            if callable.namespace == "std" {
                map.entry(callable.name.clone()).or_insert(callable);
            }
        }
        map
    });

static STANDARD_ACTOR_METHODS: LazyLock<Vec<StandardActorMethod>> = LazyLock::new(|| {
    animatix_core::builtins::callable::callables()
        .iter()
        .filter(|callable| {
            callable.name != "face"
                && callable.namespace == "std"
                && callable.params.first().is_some_and(|param| accepts_actor(&param.ty))
        })
        .map(|callable| {
            let mut method = callable.clone();
            method.params.remove(0);
            StandardActorMethod {
                name: callable.name.as_str(),
                build_and_frame: callable.phase == CallablePhase::BuildAndFrame,
                action: TimelineBuiltin::from_name(&callable.name),
                item: CompletionItem {
                    label: callable.name.clone(),
                    kind: CompletionKind::Callable,
                    detail: Some(signature(&method)),
                    detail_message: None,
                    documentation: Some(callable.help.clone()),
                    insert_text: Some(format!("{}(", callable.name)),
                },
            }
        })
        .collect()
});

static STANDARD_ACTOR_METHOD_DESCRIPTORS: LazyLock<HashMap<&'static str, CallableDescriptor>> =
    LazyLock::new(|| {
        let mut map = HashMap::new();
        for callable in animatix_core::builtins::callable::callables() {
            if callable.namespace == "std"
                && callable.params.first().is_some_and(|param| accepts_actor(&param.ty))
            {
                map.entry(callable.name.as_str()).or_insert_with(|| {
                    let mut method = callable.clone();
                    method.params.remove(0);
                    method
                });
            }
        }
        map
    });

static FACE_METHOD_DESCRIPTOR: LazyLock<Option<CallableDescriptor>> = LazyLock::new(|| {
    let mut descriptor = animatix_core::builtins::callable::callables()
        .iter()
        .find(|d| d.namespace == "std" && d.name == "face")?
        .clone();
    descriptor.params.remove(0);
    Some(descriptor)
});

static FACE_METHOD_COMPLETION: LazyLock<Option<CompletionItem>> = LazyLock::new(|| {
    let descriptor = FACE_METHOD_DESCRIPTOR.as_ref()?;
    Some(CompletionItem {
        label: "face".into(),
        kind: CompletionKind::Callable,
        detail: Some(signature(descriptor)),
        detail_message: None,
        documentation: Some(descriptor.help.clone()),
        insert_text: Some("face(".into()),
    })
});

static MODIFIER_COMPLETIONS: LazyLock<Vec<CompletionItem>> = LazyLock::new(|| {
    [
        ("delay", "Delay before this property transition starts.", "delay: "),
        ("ease", "Easing curve for this property transition.", "ease: "),
        ("duration", "Property transition duration.", "duration: "),
        ("step", "Build-time time advance for each loop iteration.", "step: "),
        (
            "hold",
            "Peak plateau of a `yoyo` round trip, e.g. `[0.5s, yoyo, hold: 0.1s]`.",
            "hold: ",
        ),
        ("yoyo", "Animate out to the value and back over the full duration.", "yoyo"),
    ]
    .into_iter()
    .map(|(name, help, insert)| CompletionItem {
        label: name.to_string(),
        kind: CompletionKind::Parameter,
        detail: Some("Modifier".to_string()),
        detail_message: Some(CompletionDetail::Modifier),
        documentation: Some(help.to_string()),
        insert_text: Some(insert.to_string()),
    })
    .collect()
});

pub(super) fn callable_completions(
    symbols: &SymbolTable,
    manifest: &ExtensionManifest,
) -> Vec<CompletionItem> {
    let mut items = STANDARD_CALLABLE_COMPLETIONS.clone();
    for callable in &manifest.callables {
        let name = if callable.namespace == "std" {
            callable.name.clone()
        } else {
            callable.qualified_name()
        };
        let insert_text = Some(format!("{name}("));
        items.push(CompletionItem {
            label: name,
            kind: CompletionKind::Callable,
            detail: Some(signature(callable)),
            detail_message: None,
            documentation: Some(callable.help.clone()),
            insert_text,
        });
    }
    let standard_len = STANDARD_CALLABLE_COMPLETIONS.len();
    for name in function_names(symbols) {
        if STANDARD_CALLABLE_LABELS.contains(name.as_str())
            || items[standard_len..].iter().any(|item| item.label == name)
        {
            continue;
        }
        let descriptor = callable_for(&name, symbols, manifest);
        items.push(CompletionItem {
            label: name.clone(),
            kind: CompletionKind::Callable,
            detail: descriptor.as_ref().map(signature).or_else(|| Some("Function".to_string())),
            detail_message: descriptor.is_none().then_some(CompletionDetail::Function),
            documentation: descriptor.as_ref().map(|callable| callable.help.clone()),
            insert_text: Some(format!("{name}(")),
        });
    }
    items
}

pub(super) fn receiver_type_from_inferred<'s>(
    symbols: &'s SymbolTable,
    receiver: &str,
    inferred: &Type,
) -> Option<std::borrow::Cow<'s, str>> {
    if let Type::Actor(ty) | Type::Component(ty) = inferred {
        return Some(std::borrow::Cow::Owned(ty.clone()));
    }
    let leaf = receiver.rsplit('.').next().unwrap_or(receiver);
    symbols
        .inline_child_type(leaf)
        .or_else(|| symbols.labels.get(leaf).and_then(|l| l.ty.as_deref()))
        .map(std::borrow::Cow::Borrowed)
}

pub(super) fn receiver_type<'s>(
    symbols: &'s SymbolTable,
    receiver: &str,
) -> Option<std::borrow::Cow<'s, str>> {
    let inferred =
        symbols.infer_expr_type(&StmtExpr::Path(receiver.split('.').map(str::to_owned).collect()));
    receiver_type_from_inferred(symbols, receiver, &inferred)
}

#[cfg(test)]
pub(super) fn method_completions(
    symbols: &SymbolTable,
    receiver: &str,
    domain: Option<animatix_core::spatial::Domain>,
    known_type: Option<&str>,
    prefix: &str,
    frame: bool,
) -> Vec<CompletionItem> {
    let inferred =
        symbols.infer_expr_type(&StmtExpr::Path(receiver.split('.').map(str::to_owned).collect()));
    method_completions_with_inferred(
        symbols, receiver, &inferred, domain, known_type, prefix, frame,
    )
}

pub(super) fn method_completions_with_inferred(
    symbols: &SymbolTable,
    receiver: &str,
    inferred_ty: &Type,
    domain: Option<animatix_core::spatial::Domain>,
    known_type: Option<&str>,
    prefix: &str,
    frame: bool,
) -> Vec<CompletionItem> {
    if !inferred_ty.operation_members().is_empty() {
        return inferred_ty
            .operation_members()
            .iter()
            .filter(|name| name.starts_with(prefix))
            .map(|name| CompletionItem {
                label: (*name).into(),
                kind: CompletionKind::Callable,
                detail: Some(format!("{inferred_ty} method")),
                detail_message: None,
                documentation: None,
                insert_text: Some(format!("{name}(")),
            })
            .collect();
    }
    let Some(actor_type) = receiver_type_from_inferred(symbols, receiver, inferred_ty)
        .or_else(|| known_type.map(std::borrow::Cow::Borrowed))
    else {
        return Vec::new();
    };
    let component = lookup_component_def(symbols, actor_type.as_ref());
    let component_methods = component
        .into_iter()
        .flat_map(|component| component.body.iter())
        .filter_map(|stmt| match stmt {
            Stmt::FnDecl {
                is_pub: true, name, ..
            } => Some(name.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let actor = animatix_core::actor_query::Actor::builtin(&actor_type, domain);
    let mut items = actor_receiver_method_completions(actor, prefix, &component_methods, frame);
    if !role_for_type(&actor_type).face_slots().is_empty() {
        if "face".starts_with(prefix)
            && !component_methods.contains(&"face")
            && let Some(item) = FACE_METHOD_COMPLETION.as_ref()
        {
            items.push(item.clone());
        }
        items.extend(component_method_completions(component, &actor_type, symbols, prefix));
        return items;
    }
    let Some(component) = component else {
        return items;
    };
    items.extend(component_method_completions(Some(component), &actor_type, symbols, prefix));
    items
}

fn component_method_completions(
    component: Option<&animatix_syntax::ast::ComponentDef>,
    actor_type: &str,
    symbols: &SymbolTable,
    prefix: &str,
) -> Vec<CompletionItem> {
    let ns_scope = actor_type.rsplit_once("::").map_or("", |(ns, _)| ns);
    component
        .into_iter()
        .flat_map(|component| component.body.iter())
        .filter_map(|stmt| match stmt {
            Stmt::FnDecl {
                is_pub: true,
                name,
                params,
                return_type,
                ..
            } if name.starts_with(prefix) => {
                let descriptor =
                    from_function_parts("", ns_scope, name, params, return_type.as_ref(), symbols);
                Some(CompletionItem {
                    label: name.clone(),
                    kind: CompletionKind::Callable,
                    detail: Some(signature(&descriptor)),
                    detail_message: None,
                    documentation: None,
                    insert_text: Some(format!("{name}(")),
                })
            },
            Stmt::PublicProp {
                target,
                property,
                alias,
                is_default,
                ..
            } => {
                let label = alias.as_ref().unwrap_or(property);
                if !label.starts_with(prefix) {
                    return None;
                }
                let target_path =
                    target.iter().map(|seg| seg.label_str()).collect::<Vec<_>>().join(".");
                let prefix_label = if *is_default {
                    "default alias for"
                } else {
                    "alias for"
                };
                Some(CompletionItem {
                    label: label.clone(),
                    kind: CompletionKind::Property,
                    detail: Some(format!("{prefix_label} {target_path}.{property}")),
                    detail_message: None,
                    documentation: None,
                    insert_text: None,
                })
            },
            _ => None,
        })
        .collect()
}

fn actor_receiver_method_completions(
    actor: animatix_core::actor_query::Actor<'_>,
    prefix: &str,
    shadowed: &[&str],
    frame: bool,
) -> Vec<CompletionItem> {
    STANDARD_ACTOR_METHODS
        .iter()
        .filter(|method| {
            (!frame || method.build_and_frame)
                && method.name.starts_with(prefix)
                && !shadowed.contains(&method.name)
                && !method.action.is_some_and(|action| {
                    actor
                        .supports(animatix_core::actor_query::Operation::Action(action))
                        .is_denied()
                })
        })
        .map(|method| method.item.clone())
        .collect()
}

#[cfg(test)]
pub(super) fn argument_completions(
    symbols: &SymbolTable,
    manifest: &ExtensionManifest,
    callee: Option<&str>,
    argument_index: usize,
    current_name: Option<&str>,
    supplied_names: &[String],
) -> Vec<CompletionItem> {
    argument_completions_with_receiver(
        symbols,
        manifest,
        callee,
        None,
        argument_index,
        current_name,
        supplied_names,
    )
}

pub(super) fn argument_completions_with_receiver(
    symbols: &SymbolTable,
    manifest: &ExtensionManifest,
    callee: Option<&str>,
    known_receiver_type: Option<&str>,
    argument_index: usize,
    current_name: Option<&str>,
    supplied_names: &[String],
) -> Vec<CompletionItem> {
    let Some(callee) = callee else {
        return label_completions(symbols);
    };
    let Some(callable) = callable_for_with_receiver(callee, known_receiver_type, symbols, manifest)
    else {
        if let Some(items) = actor_constructor_argument_completions(
            symbols,
            manifest,
            callee,
            argument_index,
            current_name,
            supplied_names,
        ) {
            return items;
        }
        return label_completions(symbols);
    };
    let parameter = current_name
        .and_then(|name| callable.params.iter().find(|param| param.name == name))
        .or_else(|| {
            current_name
                .is_none()
                .then(|| callable.params.iter().filter(|param| !param.variadic).nth(argument_index))
                .flatten()
        });
    let mut items = Vec::new();
    for param in &callable.params {
        if supplied_names.iter().any(|name| name == &param.name)
            || current_name == Some(param.name.as_str())
        {
            continue;
        }
        items.push(CompletionItem {
            label: param.name.clone(),
            kind: CompletionKind::Parameter,
            detail: Some(type_name(&param.ty)),
            detail_message: None,
            documentation: (!param.help.is_empty()).then(|| param.help.clone()),
            insert_text: Some(format!("{}: ${{1}}", param.name)),
        });
    }
    if callable.name == "face"
        && callable.namespace == "std"
        && parameter.is_some_and(|p| p.name == "name")
    {
        let faces = callee
            .rsplit_once('.')
            .and_then(|(receiver, _)| receiver_type(symbols, receiver))
            .map(|ty| role_for_type(&ty).face_slots())
            .unwrap_or(&FACES);
        items.extend(quoted_choices(faces));
    }
    if let Some(param) = parameter {
        let variants = enum_variants(&param.ty);
        if !variants.is_empty() {
            items.extend(values::enum_completions(&variants));
        }
        if accepts_actor(&param.ty) {
            items.extend(actor_completions(symbols));
        }
        if accepts_bool(&param.ty) {
            items.extend(bool_completions());
        }
    }
    items
}

fn bool_completions() -> Vec<CompletionItem> {
    ["true", "false"]
        .into_iter()
        .map(|label| CompletionItem {
            label: label.to_string(),
            kind: CompletionKind::Keyword,
            detail: Some("Bool".to_string()),
            detail_message: None,
            documentation: None,
            insert_text: Some(label.to_string()),
        })
        .collect()
}

fn enum_variants(ty: &CallableType) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    fn collect(ty: &CallableType, out: &mut Vec<String>, seen: &mut HashSet<String>) {
        match ty {
            CallableType::Enum(variants) => {
                for variant in variants {
                    if seen.insert(variant.clone()) {
                        out.push(variant.clone());
                    }
                }
            },
            CallableType::Union(parts) => {
                for part in parts {
                    collect(part, out, seen);
                }
            },
            _ => {},
        }
    }
    collect(ty, &mut out, &mut seen);
    out
}

fn accepts_bool(ty: &CallableType) -> bool {
    match ty {
        CallableType::Bool => true,
        CallableType::Union(parts) => parts.iter().any(accepts_bool),
        _ => false,
    }
}

pub(super) fn modifier_completions() -> Vec<CompletionItem> {
    MODIFIER_COMPLETIONS.clone()
}

// In member-call form the receiver already supplies the first Actor parameter.
fn face_method(name: &str) -> Option<CallableDescriptor> {
    if name != "face" {
        return None;
    }
    FACE_METHOD_DESCRIPTOR.clone()
}

fn lookup_component_def<'a>(
    symbols: &'a SymbolTable,
    actor_type: &str,
) -> Option<&'a animatix_syntax::ast::ComponentDef> {
    symbols
        .component_defs
        .get(actor_type)
        .or_else(|| symbols.resolve_namespaced_component_def(actor_type))
        .or_else(|| {
            symbols
                .spatial_imports
                .as_ref()
                .and_then(|scopes| scopes.visible.get(actor_type))
                .map(|entry| &entry.definition)
        })
}

pub(crate) fn callable_for(
    callee: &str,
    symbols: &SymbolTable,
    manifest: &ExtensionManifest,
) -> Option<CallableDescriptor> {
    callable_for_with_receiver(callee, None, symbols, manifest)
}

fn callable_for_with_receiver(
    callee: &str,
    known_receiver_type: Option<&str>,
    symbols: &SymbolTable,
    manifest: &ExtensionManifest,
) -> Option<CallableDescriptor> {
    if let Some((receiver, method)) = callee.rsplit_once('.')
        && let Some(actor_type) = receiver_type(symbols, receiver)
            .or_else(|| known_receiver_type.map(std::borrow::Cow::Borrowed))
        && let Some(component) = lookup_component_def(symbols, actor_type.as_ref())
        && let Some(Stmt::FnDecl {
            is_pub: true,
            params,
            return_type,
            ..
        }) = component
            .body
            .iter()
            .find(|stmt| matches!(stmt, Stmt::FnDecl { is_pub: true, name, .. } if name == method))
    {
        let ns_scope = actor_type.rsplit_once("::").map_or("", |(ns, _)| ns);
        return Some(from_function_parts(
            "",
            ns_scope,
            method,
            params,
            return_type.as_ref(),
            symbols,
        ));
    }
    if let Some((receiver, name)) = callee.rsplit_once('.')
        && receiver_type(symbols, receiver)
            .is_some_and(|ty| !role_for_type(&ty).face_slots().is_empty())
        && let Some(method) = face_method(name)
    {
        return Some(method);
    }
    if let Some((receiver, name)) = callee.rsplit_once('.')
        && receiver_type(symbols, receiver).is_some()
        && let Some(method) = STANDARD_ACTOR_METHOD_DESCRIPTORS.get(name)
    {
        return Some(method.clone());
    }
    let callee = callee.replace('.', "::");
    if let Some(callable) = STANDARD_CALLABLES_BY_KEY.get(&callee) {
        return Some((*callable).clone());
    }
    if let Some(callable) =
        manifest.callables.iter().find(|callable| callable.qualified_name() == callee)
    {
        return Some(callable.clone());
    }
    if let Some(info) = symbols.resolve_namespaced_function(&callee) {
        let (namespace, name) = callee.rsplit_once("::").unwrap_or(("", callee.as_str()));
        return Some(from_function_info(namespace, name, info, symbols));
    }
    if !callee.contains("::")
        && let Some(info) = symbols.function_defs.get(&callee)
    {
        return Some(from_function_info("", &callee, info, symbols));
    }
    if let Some((receiver, method)) = callee.rsplit_once("::")
        && let Some(actor_type) = symbols
            .labels
            .get(receiver)
            .and_then(|label| label.ty.as_deref())
            .or(known_receiver_type)
        && let Some(component) = lookup_component_def(symbols, actor_type)
        && let Some(Stmt::FnDecl {
            is_pub,
            params,
            return_type,
            ..
        }) = component
            .body
            .iter()
            .find(|stmt| matches!(stmt, Stmt::FnDecl { name, .. } if name == method))
        && *is_pub
    {
        let ns_scope = actor_type.rsplit_once("::").map_or("", |(ns, _)| ns);
        return Some(from_function_parts(
            "",
            ns_scope,
            method,
            params,
            return_type.as_ref(),
            symbols,
        ));
    }
    None
}

pub(crate) fn callable_signature(callable: &CallableDescriptor) -> String {
    signature(callable)
}

fn function_names(symbols: &SymbolTable) -> Vec<String> {
    fn visit(table: &SymbolTable, prefix: &str, seen: &mut HashSet<String>) {
        if prefix.is_empty() {
            for name in table.all_functions() {
                seen.insert(name.to_string());
            }
        } else {
            for name in table.user_functions() {
                if name.contains("::") {
                    seen.insert(name.clone());
                } else {
                    seen.insert(format!("{prefix}::{name}"));
                }
            }
        }
        for (namespace, nested) in &table.namespaces {
            let next = if prefix.is_empty() {
                namespace.clone()
            } else {
                format!("{prefix}::{namespace}")
            };
            visit(nested, &next, seen);
        }
    }
    let mut seen = HashSet::new();
    visit(symbols, "", &mut seen);
    let mut names: Vec<String> = seen.into_iter().collect();
    names.sort();
    names
}

fn from_function_info(
    namespace: &str,
    name: &str,
    info: &animatix_syntax::symbol_table::FunctionInfo,
    symbols: &SymbolTable,
) -> CallableDescriptor {
    from_function_parts(
        namespace,
        namespace,
        name,
        &info.params,
        info.return_type.as_ref(),
        symbols,
    )
}

fn from_function_parts(
    namespace: &str,
    alias_scope: &str,
    name: &str,
    params: &[animatix_syntax::ast::ParamDef],
    result: Option<&TypeAnnotation>,
    symbols: &SymbolTable,
) -> CallableDescriptor {
    let resolve = |ann: &TypeAnnotation| from_type_annotation(ann, symbols, alias_scope, 0);
    let params = params
        .iter()
        .map(|param| CallableParam {
            name: param.name.clone(),
            ty: param.param_type.as_ref().map_or(CallableType::Any, resolve),
            default: None,
            optional: param.default.is_some(),
            variadic: false,
            help: String::new(),
        })
        .collect();
    let return_type = result.map_or(CallableType::Any, resolve);
    let phase = if return_type == CallableType::Timeline {
        CallablePhase::Build
    } else {
        CallablePhase::BuildAndFrame
    };
    CallableDescriptor {
        namespace: namespace.to_string(),
        name: name.to_string(),
        params,
        return_type,
        phase,
        help: String::new(),
        category: "User".to_string(),
    }
}

fn from_type_annotation(
    ty: &TypeAnnotation,
    symbols: &SymbolTable,
    alias_scope: &str,
    depth: usize,
) -> CallableType {
    if depth > 8 {
        return CallableType::Any;
    }
    match ty {
        TypeAnnotation::Any => CallableType::Any,
        TypeAnnotation::Alias(alias_name) => {
            let resolved = (!alias_scope.is_empty())
                .then(|| symbols.namespace_table(alias_scope))
                .flatten()
                .and_then(|ns| ns.type_aliases.get(alias_name))
                .or_else(|| symbols.type_aliases.get(alias_name))
                .or_else(|| symbols.resolve_namespaced_type_alias(alias_name));
            resolved.map_or(CallableType::Any, |target| {
                from_type_annotation(target, symbols, alias_scope, depth + 1)
            })
        },
        TypeAnnotation::Num => CallableType::Num,
        TypeAnnotation::Duration => CallableType::Duration,
        TypeAnnotation::Timeline => CallableType::Timeline,
        TypeAnnotation::Unit => CallableType::Unit,
        TypeAnnotation::Str => CallableType::Str,
        TypeAnnotation::Bool => CallableType::Bool,
        TypeAnnotation::Vec2 => CallableType::Vec2,
        TypeAnnotation::Vec3 => CallableType::Vec3,
        TypeAnnotation::Vec4 => CallableType::Vec4,
        TypeAnnotation::Color => CallableType::Color,
        TypeAnnotation::Easing => CallableType::Easing,
        TypeAnnotation::Actor => CallableType::Actor,
        TypeAnnotation::Scene => CallableType::Scene,
        TypeAnnotation::List(item) => CallableType::List(Box::new(from_type_annotation(
            item,
            symbols,
            alias_scope,
            depth + 1,
        ))),
        TypeAnnotation::Tuple(items) => CallableType::Tuple(
            items
                .iter()
                .map(|item| from_type_annotation(item, symbols, alias_scope, depth + 1))
                .collect(),
        ),
        TypeAnnotation::Function { params, ret } => CallableType::Function {
            params: params
                .iter()
                .enumerate()
                .map(|(index, ty)| {
                    (
                        format!("arg{index}"),
                        from_type_annotation(ty, symbols, alias_scope, depth + 1),
                    )
                })
                .collect(),
            ret: Box::new(from_type_annotation(ret, symbols, alias_scope, depth + 1)),
        },
        TypeAnnotation::Union(items) => CallableType::Union(
            items
                .iter()
                .map(|item| from_type_annotation(item, symbols, alias_scope, depth + 1))
                .collect(),
        ),
        TypeAnnotation::Enum(values) => CallableType::Enum(values.clone()),
    }
}

fn signature(callable: &CallableDescriptor) -> String {
    let params = callable
        .params
        .iter()
        .map(|param| {
            let optional = if param.optional { "?" } else { "" };
            format!("{}{}: {}", param.name, optional, type_name(&param.ty))
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{}({}) → {}",
        callable.qualified_name(),
        params,
        type_name(&callable.return_type)
    )
}

fn accepts_actor(ty: &CallableType) -> bool {
    match ty {
        CallableType::Actor => true,
        CallableType::List(item) => accepts_actor(item),
        CallableType::Union(items) => items.iter().any(accepts_actor),
        _ => false,
    }
}

fn type_name(ty: &CallableType) -> String {
    match ty {
        CallableType::Any => "Any".into(),
        CallableType::Num => "Num".into(),
        CallableType::Bool => "Bool".into(),
        CallableType::Str => "Str".into(),
        CallableType::Vec2 => "Vec2".into(),
        CallableType::Vec3 => "Vec3".into(),
        CallableType::Vec4 => "Vec4".into(),
        CallableType::Color => "Color".into(),
        CallableType::Duration => "Duration".into(),
        CallableType::Timeline => "Timeline".into(),
        CallableType::Unit => "Unit".into(),
        CallableType::Actor => "Actor".into(),
        CallableType::Scene => "Scene".into(),
        CallableType::Easing => "Easing".into(),
        CallableType::List(item) => format!("List[{}]", type_name(item)),
        CallableType::Tuple(items) => {
            format!("Tuple({})", items.iter().map(type_name).collect::<Vec<_>>().join(", "))
        },
        CallableType::Union(items) => items.iter().map(type_name).collect::<Vec<_>>().join(" | "),
        CallableType::Enum(items) => format!("Enum({})", items.join(", ")),
        CallableType::Function { .. } => "Function".into(),
    }
}

pub(super) fn actor_completions(symbols: &SymbolTable) -> Vec<CompletionItem> {
    symbols
        .labels
        .iter()
        .filter(|(_, info)| info.kind == LabelKind::Actor)
        .map(|(name, info)| CompletionItem {
            label: name.clone(),
            kind: CompletionKind::Label,
            detail: info.ty.as_ref().map(|ty| format!("Actor: {ty}")),
            detail_message: info.ty.clone().map(CompletionDetail::Actor),
            documentation: None,
            insert_text: None,
        })
        .collect()
}

fn actor_constructor_argument_completions(
    symbols: &SymbolTable,
    manifest: &ExtensionManifest,
    callee: &str,
    argument_index: usize,
    current_name: Option<&str>,
    supplied_names: &[String],
) -> Option<Vec<CompletionItem>> {
    if let Some(component) = symbols.components.get(callee) {
        if let Some(prop_name) = current_name {
            let mut items =
                value_for_property(&Some(prop_name.to_string()), Some(callee), None, symbols);
            items.extend(label_completions(symbols));
            return Some(items);
        }
        let mut items = Vec::new();
        for (idx, param) in component.params.iter().enumerate() {
            if supplied_names.iter().any(|name| name == &param.name) {
                continue;
            }
            let detail = match &param.param_type {
                Some(ty) if idx == argument_index => format!("{ty:?} (positional #{})", idx + 1),
                Some(ty) => format!("{ty:?}"),
                None if idx == argument_index => format!("positional #{}", idx + 1),
                None => "Parameter".to_string(),
            };
            items.push(CompletionItem {
                label: param.name.clone(),
                kind: CompletionKind::Parameter,
                detail: Some(detail),
                detail_message: None,
                documentation: None,
                insert_text: Some(format!("{}: ", param.name)),
            });
        }
        items.extend(label_completions(symbols));
        return Some(items);
    }

    if let Some(pos_keys) = animatix_core::builtins::positional_keys_for_type(callee) {
        if let Some(prop_name) = current_name {
            let mut items =
                value_for_property(&Some(prop_name.to_string()), Some(callee), None, symbols);
            items.extend(label_completions(symbols));
            return Some(items);
        }
        let mut items = Vec::new();
        if let Some(&key) = pos_keys.get(argument_index)
            && !supplied_names.iter().any(|name| name == key)
        {
            items.push(CompletionItem {
                label: key.to_string(),
                kind: CompletionKind::Parameter,
                detail: Some(format!("Positional argument #{} of {callee}", argument_index + 1)),
                detail_message: None,
                documentation: property_documentation(key).map(str::to_string),
                insert_text: Some(format!("{key}: ")),
            });
        }
        for prop in property_completions(
            symbols,
            Some(callee),
            manifest,
            None,
            animatix_core::actor_query::Access::Declare,
            "",
        ) {
            if !supplied_names.iter().any(|name| name == &prop.label)
                && !items.iter().any(|item| item.label == prop.label)
            {
                items.push(prop);
            }
        }
        items.extend(label_completions(symbols));
        return Some(items);
    }

    None
}

pub(super) fn builtin_namespace_completions() -> Vec<CompletionItem> {
    const DESCRIPTIONS: &[(&str, &str)] = &[
        (
            "phys",
            "Built-in physics, damping, optics, and coordinate-transform functions (phys::).",
        ),
        (
            "stats",
            "Built-in numerical integration, differentiation, and statistics functions (stats::).",
        ),
        ("curve", "Built-in spline, pulse, and periodic waveform functions (curve::)."),
    ];
    DESCRIPTIONS
        .iter()
        .map(|&(name, doc)| CompletionItem {
            label: name.to_string(),
            kind: CompletionKind::Keyword,
            detail: Some("namespace".to_string()),
            detail_message: None,
            documentation: Some(doc.to_string()),
            insert_text: Some(format!("{name}::")),
        })
        .collect()
}
