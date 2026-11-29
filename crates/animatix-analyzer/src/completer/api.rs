use super::callables::method_completions;
use super::*;

/// Get completions at a cursor position.
pub fn completions_at(
    symbols: &SymbolTable,
    tokens: &[Token],
    source: &str,
    line: usize,
    col: usize,
    manifest: &ExtensionManifest,
) -> Vec<CompletionItem> {
    let mut items = Vec::new();

    let byte = line_col_to_byte_utf16(source, line, col);
    let context = if tokens.is_empty() {
        None
    } else {
        // LSP positions count UTF-16 code units, not Unicode scalar values.
        Some(CompletionContext::from_tokens(tokens, byte, symbols, source))
    };

    let receiver = match &context {
        Some(CompletionContext::MethodPosition { receiver }) => Some(receiver.as_str()),
        _ => None,
    };
    let space = spatial::CursorSpace::at(tokens, byte, symbols, receiver);
    match context {
        Some(CompletionContext::FaceSlot) => items.extend(spatial::face_slots()),
        None => {
            items.extend(snippet_completions());
            items.extend(keyword_completions(symbols));
            items.extend(label_completions(symbols));
            items.extend(type_completions(symbols, manifest, None));
            items.extend(callable_completions(symbols, manifest));
        },
        Some(CompletionContext::TopLevel) => {
            items.extend(snippet_completions());
            items.extend(keyword_completions(symbols));
            items.extend(label_completions(symbols));
            items.extend(type_completions(symbols, manifest, None));
            items.extend(callable_completions(symbols, manifest));
        },
        Some(CompletionContext::TypePosition { parent }) => {
            items.extend(type_completions(symbols, manifest, parent.as_deref()));
        },
        Some(CompletionContext::PropertyBlock { actor_type }) => {
            items.extend(
                property_completions(symbols, actor_type.as_deref(), manifest)
                    .into_iter()
                    .filter(|item| {
                        space.domain.is_none_or(|d| d.property_error(&item.label).is_none())
                    }),
            );
            items.extend(value_completions());
        },
        Some(CompletionContext::CallablePosition) => {
            items.extend(callable_completions(symbols, manifest));
            items.extend(keyword_completions(symbols));
        },
        Some(CompletionContext::NamespacePosition { prefix }) => {
            if prefix == "roles" {
                let roles = animatix_core::roles::ROLES
                    .iter()
                    .map(|&(_, name)| name.to_owned())
                    .collect::<Vec<_>>();
                items.extend(enum_completions(&roles));
            }
            let prefix = format!("{prefix}::");
            items.extend(
                callable_completions(symbols, manifest)
                    .into_iter()
                    .filter(|item| item.label.starts_with(&prefix)),
            );
        },
        Some(CompletionContext::MethodPosition { receiver }) => {
            if let Some((ty, domain)) = space.target {
                for mut member in property_completions(symbols, Some(ty), manifest) {
                    if domain.property_error(&member.label).is_none()
                        && symbols.properties.get(ty).is_some_and(|p| p.contains(&member.label))
                    {
                        member.insert_text = Some(member.label.clone());
                        items.push(member);
                    }
                }
            }
            for member in member_completions(symbols, &receiver) {
                if !items.iter().any(|item| item.label == member.label) {
                    items.push(member);
                }
            }
            items.extend(method_completions(symbols, &receiver));
        },
        Some(CompletionContext::CallArgument {
            callee,
            argument_index,
            current_name,
            supplied_names,
        }) => {
            items.extend(argument_completions(
                symbols,
                manifest,
                callee.as_deref(),
                argument_index,
                current_name.as_deref(),
                &supplied_names,
            ));
        },
        Some(CompletionContext::ModifierList) => {
            items.extend(modifier_completions());
        },
        Some(CompletionContext::PropertyValue {
            property_name,
            actor_type,
        }) => {
            items.extend(value_for_property(&property_name, actor_type.as_deref(), symbols));
            items.extend(callable_completions(symbols, manifest));
        },
        Some(CompletionContext::Unknown) => {
            items.extend(keyword_completions(symbols));
            items.extend(label_completions(symbols));
            items.extend(type_completions(symbols, manifest, None));
            items.extend(callable_completions(symbols, manifest));
        },
    }

    if let Some(domain) = space.domain {
        items.retain(|item| {
            item.kind != CompletionKind::Type
                || (space.owner != Some("Box3D")
                    && space.owner != Some("Sphere")
                    && (animatix_core::builtins::caps_for_type(&item.label).is_none()
                        || domain.placement_error(&item.label).is_none()))
        });
    }
    items
}

fn member_completions(symbols: &SymbolTable, receiver: &str) -> Vec<CompletionItem> {
    use animatix_core::builtins::members::{ACTOR_GEOMETRY_MEMBERS, BOX_POINT_MEMBERS};
    use animatix_syntax::{ast::Expr, typing::Type};
    let ty = symbols.infer_expr_type(&Expr::Path(receiver.split('.').map(str::to_owned).collect()));
    let (names, additional, detail, detail_message) = match ty {
        Type::Actor(_) | Type::Component(_) => (
            BOX_POINT_MEMBERS,
            ACTOR_GEOMETRY_MEMBERS,
            "Vec2 · read-only geometry",
            CompletionDetail::ReadOnlyGeometry,
        ),
        Type::List(_) | Type::Str => (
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
