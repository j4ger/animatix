use super::callables::method_completions_with_inferred;
use super::*;
use crate::positions::LineStartsRef;
use animatix_core::actor_query::Access;
use animatix_core::spatial::{SpatialRole, role_for_type};

/// Get completions at a cursor position.
pub fn completions_at(
    symbols: &SymbolTable,
    tokens: &[Token],
    source: &str,
    line: usize,
    col: usize,
    manifest: &ExtensionManifest,
) -> Vec<CompletionItem> {
    let byte = line_col_to_byte_utf16(source, line, col);
    completions_at_byte(symbols, tokens, source, byte, manifest, &[])
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn completions_at_with_line_starts(
    symbols: &SymbolTable,
    tokens: &[Token],
    source: &str,
    line_index: LineStartsRef<'_>,
    line: usize,
    col: usize,
    manifest: &ExtensionManifest,
    custom_themes: &[(String, animatix_core::theme::ThemeOrigin)],
) -> Vec<CompletionItem> {
    let byte = line_index.line_col_to_byte_utf16(line, col);
    completions_at_byte(symbols, tokens, source, byte, manifest, custom_themes)
}

fn completions_at_byte(
    symbols: &SymbolTable,
    tokens: &[Token],
    source: &str,
    byte: usize,
    manifest: &ExtensionManifest,
    custom_themes: &[(String, animatix_core::theme::ThemeOrigin)],
) -> Vec<CompletionItem> {
    let mut items = Vec::new();

    let (context_byte, prefix) = member_prefix(tokens, byte);
    let context = if tokens.is_empty() {
        None
    } else {
        // LSP positions count UTF-16 code units, not Unicode scalar values.
        Some(CompletionContext::from_tokens(tokens, context_byte, symbols, source))
    };

    let receiver = match &context {
        Some(CompletionContext::MethodPosition { receiver }) => Some(receiver.as_str()),
        Some(CompletionContext::PropertyValue { receiver, .. }) => receiver.as_deref(),
        _ => None,
    };
    let space = spatial::CursorSpace::at_with_source(tokens, Some(source), byte, symbols, receiver);
    let owner = space.owner.map_or(SpatialRole::Planar, role_for_type);
    let evolve_block = {
        let end = tokens.partition_point(|token| token.span.end <= context_byte);
        context::enclosing_evolve_block(tokens, end)
    };
    match context {
        Some(CompletionContext::ConfigValue { key }) => {
            items.extend(config_value_completions(&key, custom_themes));
        },
        Some(CompletionContext::FaceSlot) => {
            items.extend(
                spatial::face_slots(
                    owner,
                    spatial::is_mask_owner(space.owner),
                    tokens,
                    context_byte,
                )
                .into_iter()
                .filter(|item| item.label.starts_with(prefix)),
            );
        },
        None => {
            items.extend(snippet_completions());
            items.extend(keyword_completions(symbols));
            items.extend(label_completions(symbols));
            items.extend(type_completions(symbols, manifest, None, space.slot));
            items.extend(callable_completions(symbols, manifest));
        },
        Some(CompletionContext::TopLevel) => {
            items.extend(snippet_completions());
            items.extend(keyword_completions(symbols));
            items.extend(label_completions(symbols));
            items.extend(type_completions(symbols, manifest, None, space.slot));
            items.extend(callable_completions(symbols, manifest));
        },
        Some(CompletionContext::TypePosition { parent }) => {
            items.extend(type_completions(symbols, manifest, parent.as_deref(), space.slot));
        },
        Some(CompletionContext::PropertyBlock { actor_type }) => {
            items.extend(property_completions(
                symbols,
                actor_type.as_deref(),
                manifest,
                space.domain,
                Access::Declare,
                "",
            ));
            items.extend(value_completions());
        },
        Some(CompletionContext::CallablePosition) => {
            if let Some(open_brace) = evolve_block {
                items.extend(evolve_body_completions());
                extend_evolve_local_states(&mut items, tokens, open_brace);
            }
            items.extend(callable_completions(symbols, manifest));
            items.extend(keyword_completions(symbols));
            items.extend(super::callables::builtin_namespace_completions());
        },
        Some(CompletionContext::NamespacePosition { prefix }) => {
            if prefix == "roles" {
                let roles = animatix_core::roles::ROLES
                    .iter()
                    .map(|&(_, name)| name.to_owned())
                    .collect::<Vec<_>>();
                items.extend(enum_completions(&roles));
            } else if prefix == "icons" {
                let icons = animatix_core::stroke_icons::stroke_icon_names()
                    .iter()
                    .map(|name| animatix_core::stroke_icons::stroke_icon_ident(name))
                    .collect::<Vec<_>>();
                items.extend(enum_completions(&icons));
            }
            let prefix = format!("{prefix}::");
            items.extend(callable_completions(symbols, manifest).into_iter().filter_map(
                |mut item| {
                    let leaf = item.label.strip_prefix(&prefix)?.to_owned();
                    item.label = leaf;
                    if let Some(insert) = item.insert_text.as_deref()
                        && let Some(stripped) = insert.strip_prefix(&prefix)
                    {
                        item.insert_text = Some(stripped.to_owned());
                    }
                    Some(item)
                },
            ));
        },
        Some(CompletionContext::MethodPosition { receiver }) => {
            return method_position_completions(
                symbols,
                manifest,
                tokens,
                byte,
                context_byte,
                source,
                &receiver,
                prefix,
                space.target,
                space.inside_always,
            );
        },
        Some(CompletionContext::CallArgument {
            callee,
            argument_index,
            current_name,
            supplied_names,
        }) => {
            if callee.as_deref() == Some("prev")
                && let Some(open_brace) = evolve_block
            {
                extend_evolve_local_states(&mut items, tokens, open_brace);
            } else {
                let receiver_ty =
                    callee.as_deref().and_then(|c| c.rsplit_once('.')).and_then(|(recv, _)| {
                        spatial::CursorSpace::at_with_source(
                            tokens,
                            Some(source),
                            byte,
                            symbols,
                            Some(recv),
                        )
                        .target
                        .map(|(ty, _)| ty)
                    });
                items.extend(super::callables::argument_completions_with_receiver(
                    symbols,
                    manifest,
                    callee.as_deref(),
                    receiver_ty,
                    argument_index,
                    current_name.as_deref(),
                    &supplied_names,
                ));
            }
        },
        Some(CompletionContext::ModifierList) => {
            items.extend(modifier_completions());
        },
        Some(CompletionContext::EvolveModifierList) => {
            items.extend(evolve_modifier_completions());
        },
        Some(CompletionContext::EvolveBody) => {
            items.extend(evolve_body_completions());
            items.extend(label_completions(symbols));
            if let Some(open_brace) = evolve_block {
                extend_evolve_local_states(&mut items, tokens, open_brace);
            }
            items.extend(keyword_completions(symbols));
            items.extend(callable_completions(symbols, manifest));
            items.extend(value_completions());
        },
        Some(CompletionContext::PropertyValue {
            property_name,
            actor_type,
            receiver,
        }) => {
            if receiver.is_none()
                && let Some(open_brace) = evolve_block
            {
                items.extend(evolve_body_completions());
                items.extend(label_completions(symbols));
                extend_evolve_local_states(&mut items, tokens, open_brace);
            }
            let (actor_type, domain) = if receiver.is_some() {
                space.target.map_or((None, None), |(ty, domain)| (Some(ty), domain))
            } else {
                (actor_type.as_deref(), space.domain)
            };
            items.extend(value_for_property(&property_name, actor_type, domain, symbols));
            items.extend(callable_completions(symbols, manifest));
            items.extend(super::callables::builtin_namespace_completions());
        },
        Some(CompletionContext::Unknown) => {
            if let Some(open_brace) = evolve_block {
                items.extend(evolve_body_completions());
                items.extend(label_completions(symbols));
                extend_evolve_local_states(&mut items, tokens, open_brace);
                items.extend(keyword_completions(symbols));
                items.extend(callable_completions(symbols, manifest));
                items.extend(value_completions());
                items.extend(super::callables::builtin_namespace_completions());
            } else {
                items.extend(keyword_completions(symbols));
                items.extend(label_completions(symbols));
                items.extend(type_completions(symbols, manifest, None, space.slot));
                items.extend(callable_completions(symbols, manifest));
                items.extend(super::callables::builtin_namespace_completions());
            }
        },
    }

    items
}

#[allow(clippy::too_many_arguments)]
fn method_position_completions(
    symbols: &SymbolTable,
    manifest: &ExtensionManifest,
    tokens: &[Token],
    byte: usize,
    context_byte: usize,
    source: &str,
    receiver: &str,
    prefix: &str,
    space_target: Option<(&str, Option<animatix_core::spatial::Domain>)>,
    inside_always: bool,
) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    let access = member_access(inside_always, byte, source);
    if receiver == animatix_core::property::CAMERA_TARGET {
        let line = source[..context_byte].rsplit('\n').next().unwrap_or_default().trim();
        let writing =
            matches!(access, Access::KeyframeWrite | Access::FrameWrite) || line == "camera.";
        if writing {
            for &name in animatix_core::property::CAMERA_TARGET_MEMBERS {
                if name.starts_with(prefix)
                    && !(inside_always
                        && animatix_core::property::CAMERA_ALWAYS_FORBIDDEN_MEMBERS.contains(&name))
                {
                    items.push(CompletionItem {
                        label: name.into(),
                        kind: CompletionKind::Property,
                        detail: None,
                        detail_message: None,
                        documentation: None,
                        insert_text: Some(name.into()),
                    });
                }
            }
        }
        return items;
    }
    if let Some(space_receiver) = receiver.strip_suffix(".view") {
        let is_space = |ty: &str| {
            animatix_core::spatial::role_for_type(ty) == animatix_core::spatial::SpatialRole::Space
        };
        let is_space3d = super::callables::receiver_type(symbols, space_receiver)
            .as_deref()
            .is_some_and(is_space)
            || spatial::CursorSpace::at(tokens, byte, symbols, Some(space_receiver))
                .target
                .is_some_and(|(ty, _)| is_space(ty));
        if is_space3d {
            for &name in animatix_core::property::SPACE3D_VIEW_KWARGS {
                if name.starts_with(prefix) {
                    items.push(CompletionItem {
                        label: name.into(),
                        kind: CompletionKind::Property,
                        detail: Some("Num".into()),
                        detail_message: None,
                        documentation: property_documentation(name).map(str::to_string),
                        insert_text: Some(name.into()),
                    });
                }
            }
            return items;
        }
    }
    if let Some((ty, domain)) = space_target {
        items.extend(member_property_completions(symbols, ty, manifest, domain, access, prefix));
        if let Some(component) =
            symbols.components.get(ty).or_else(|| symbols.resolve_namespaced_component(ty))
        {
            for public_prop in &component.public_props {
                if public_prop.export_name.starts_with(prefix)
                    && !items.iter().any(|item| item.label == public_prop.export_name)
                {
                    let prefix_label = if public_prop.is_default {
                        "default alias for"
                    } else {
                        "alias for"
                    };
                    let target_path = public_prop.target.join(".");
                    items.push(CompletionItem {
                        label: public_prop.export_name.clone(),
                        kind: CompletionKind::Property,
                        detail: Some(format!(
                            "{prefix_label} {target_path}.{}",
                            public_prop.property
                        )),
                        detail_message: None,
                        documentation: None,
                        insert_text: Some(public_prop.export_name.clone()),
                    });
                }
            }
        }
    }
    if matches!(access, Access::BuildRead | Access::FrameRead) {
        let inferred_ty = symbols.infer_expr_type(&animatix_syntax::ast::Expr::Path(
            receiver.split('.').map(str::to_owned).collect(),
        ));
        items.extend(face_members(symbols, receiver, &inferred_ty, prefix));
        for member in member_completions(symbols, receiver, &inferred_ty, prefix) {
            if !items.iter().any(|item| item.label == member.label) {
                items.push(member);
            }
        }
        for method in method_completions_with_inferred(
            symbols,
            receiver,
            &inferred_ty,
            space_target.and_then(|(_, d)| d),
            space_target.map(|(ty, _)| ty),
            prefix,
            access == Access::FrameRead,
        ) {
            if !items.iter().any(|item| item.label == method.label) {
                items.push(method);
            }
        }
    }
    items
}

fn member_prefix(tokens: &[Token], byte: usize) -> (usize, &str) {
    let end = tokens.partition_point(|token| token.span.start < byte);
    if let Some([dot, token]) = tokens.get(end.saturating_sub(2)..end)
        && matches!(dot.kind, TokenKind::Dot | TokenKind::At)
        && byte <= token.span.end
        && let TokenKind::Ident(name) = &token.kind
        && let Some(prefix) = name.get(..byte - token.span.start)
    {
        return (dot.span.end, prefix);
    }
    (byte, "")
}

fn member_access(frame: bool, byte: usize, source: &str) -> Access {
    let after = &source[byte..];
    let suffix = after.trim_start_matches(|c: char| c.is_alphanumeric() || c == '_').trim_start();
    if suffix.starts_with('=') && !suffix.starts_with("==") {
        if frame {
            Access::FrameWrite
        } else {
            Access::KeyframeWrite
        }
    } else if suffix.starts_with(":=") {
        Access::FrameWrite
    } else if frame {
        Access::FrameRead
    } else {
        Access::BuildRead
    }
}

fn face_members(
    symbols: &SymbolTable,
    receiver: &str,
    inferred_ty: &animatix_syntax::typing::Type,
    prefix: &str,
) -> Vec<CompletionItem> {
    let (solid, inside) = receiver.strip_suffix(".faces").map_or((receiver, false), |s| (s, true));
    let ty = if inside {
        super::callables::receiver_type(symbols, solid)
    } else {
        super::callables::receiver_type_from_inferred(symbols, solid, inferred_ty)
    };
    let Some(ty) = ty else {
        return Vec::new();
    };
    let faces = role_for_type(&ty).face_slots();
    let names: &[&str] = if inside {
        faces
    } else if !faces.is_empty() {
        &["faces"]
    } else {
        &[]
    };
    names
        .iter()
        .filter(|name| name.starts_with(prefix))
        .map(|name| CompletionItem {
            label: (*name).into(),
            kind: CompletionKind::Property,
            detail: Some(if inside { "Plane" } else { "Faces" }.into()),
            detail_message: None,
            documentation: None,
            insert_text: Some((*name).into()),
        })
        .collect()
}

fn member_completions(
    symbols: &SymbolTable,
    receiver: &str,
    inferred_ty: &animatix_syntax::typing::Type,
    prefix: &str,
) -> Vec<CompletionItem> {
    use animatix_core::builtins::members::{
        ACTOR_GEOMETRY_MEMBERS, ANCHOR_POINT_MEMBERS, BOX_POINT_MEMBERS,
    };
    use animatix_syntax::typing::Type;
    let ty_owned;
    let ty = if *inferred_ty == Type::Any
        && let Some((solid, face)) = receiver.rsplit_once(".faces.")
        && super::callables::receiver_type(symbols, solid)
            .is_some_and(|ty| role_for_type(&ty).face_slots().contains(&face))
    {
        ty_owned = Type::Actor("Plane".into());
        &ty_owned
    } else {
        inferred_ty
    };
    if matches!(ty, Type::Vec2 | Type::Vec3) {
        let names = if *ty == Type::Vec3 {
            &["x", "y", "z"][..]
        } else {
            &["x", "y"][..]
        };
        return names
            .iter()
            .filter(|name| name.starts_with(prefix))
            .map(|name| CompletionItem {
                label: (*name).into(),
                kind: CompletionKind::Property,
                detail: Some("Num".into()),
                detail_message: None,
                documentation: None,
                insert_text: Some((*name).into()),
            })
            .collect();
    }
    let (names, additional, detail, detail_message) = match ty {
        Type::Actor(actor)
            if animatix_core::spatial::role_for_type(actor)
                == animatix_core::spatial::SpatialRole::Anchor =>
        {
            (
                ANCHOR_POINT_MEMBERS,
                &[][..],
                "Vec2 · read-only anchor point",
                CompletionDetail::ReadOnlyGeometry,
            )
        },
        Type::Actor(_) | Type::Component(_) => (
            BOX_POINT_MEMBERS,
            ACTOR_GEOMETRY_MEMBERS,
            "Vec2 · read-only geometry",
            CompletionDetail::ReadOnlyGeometry,
        ),
        Type::Str => (
            &["length", "char_count"][..],
            &[][..],
            "Num · read-only count",
            CompletionDetail::ReadOnlyLength,
        ),
        Type::List(_) => (
            &["length"][..],
            &[][..],
            "Num · read-only length",
            CompletionDetail::ReadOnlyLength,
        ),
        _ if receiver == "scene" => {
            (BOX_POINT_MEMBERS, &[][..], "Vec2 · scene anchor", CompletionDetail::SceneAnchor)
        },
        _ => return Vec::new(),
    };
    names
        .iter()
        .chain(additional)
        .filter(|name| name.starts_with(prefix))
        .map(|name| CompletionItem {
            label: (*name).into(),
            kind: CompletionKind::Property,
            detail: Some(detail.into()),
            detail_message: Some(detail_message.clone()),
            documentation: None,
            insert_text: Some((*name).into()),
        })
        .collect()
}

fn extend_evolve_local_states(
    items: &mut Vec<CompletionItem>,
    tokens: &[Token],
    open_brace: usize,
) {
    for (name, is_pub) in context::evolve_local_states(tokens, open_brace) {
        if items.iter().any(|item| item.label == name) {
            continue;
        }
        items.push(CompletionItem {
            label: name.to_string(),
            kind: CompletionKind::Label,
            detail: Some(
                if is_pub {
                    "Exported state variable"
                } else {
                    "State variable"
                }
                .to_string(),
            ),
            detail_message: Some(CompletionDetail::Variable),
            documentation: None,
            insert_text: None,
        });
    }
}
