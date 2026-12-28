//! Hover information provider.

use animatix_syntax::token::{LineIndex, Token, TokenKind, token_at_byte};

use crate::extension_manifest::ExtensionManifest;
use crate::positions::utf16_range_from_index;
use crate::symbol_table::{LabelKind, SymbolTable};
use crate::types::HoverInfo;

/// Get hover information at a cursor position.
pub fn hover_at(
    symbols: &SymbolTable,
    tokens: &[Token],
    source: &str,
    line: usize,
    col: usize,
    manifest: &ExtensionManifest,
) -> Option<HoverInfo> {
    // LSP positions count UTF-16 code units, not Unicode scalar values.
    let index = LineIndex::new(source);
    let byte = index.line_col_to_byte_utf16(line, col);
    let token = token_at_byte(tokens, byte)?;
    let text = token_text(source, token)?;
    let range = Some(utf16_range_from_index(&index, token.span));

    match &token.kind {
        TokenKind::Str(_) | TokenKind::RawStr(_) | TokenKind::Math(_) => {
            return Some(HoverInfo {
                contents: format!("**String** `{}`", text),
                range,
            });
        },
        TokenKind::HexColor(_) => {
            return Some(HoverInfo {
                contents: format!("**Color** `{}`", text),
                range,
            });
        },
        TokenKind::Number(_)
        | TokenKind::Time { .. }
        | TokenKind::Percent(_)
        | TokenKind::Angle(_) => {
            return Some(HoverInfo {
                contents: format!("**Number** `{}`", text),
                range,
            });
        },
        TokenKind::Comment(_) => {
            return Some(HoverInfo {
                contents: format!("*Comment*\n\n{}", text),
                range,
            });
        },
        TokenKind::Ident(_) | TokenKind::Keyword(_) => {},
        _ => return None,
    }

    if let Some(info) = hover_evolve(symbols, tokens, token, text, range) {
        return Some(info);
    }

    // Labels, types, callables, and keywords take precedence over property names.
    if let Some(info) = symbols.labels.get(text) {
        let kind = match info.kind {
            LabelKind::Actor => "Actor",
            LabelKind::Let => "Variable",
            LabelKind::For => "Loop variable",
            LabelKind::Always => "Always block",
            LabelKind::Component => "Component",
            LabelKind::State => "State variable",
        };
        let inferred_ty = info.inferred_type.as_ref().map(|t| t.to_string());
        let ty = info.ty.as_deref().or(inferred_ty.as_deref()).unwrap_or("unknown");
        let is_spatial_group = |t: &str| {
            animatix_core::spatial::role_for_type(t) == animatix_core::spatial::SpatialRole::Group
        };
        let placement = if is_spatial_group(ty)
            || symbols.inline_child_type(text).is_some_and(is_spatial_group)
        {
            let cursor = crate::completer::spatial::CursorSpace::at(
                tokens,
                token.span.end,
                symbols,
                Some(text),
            );
            match cursor.target.and_then(|(_, d)| d) {
                Some(animatix_core::spatial::Domain::Canvas) => " · canvas coordinates (at)",
                Some(animatix_core::spatial::Domain::Model) => " · model coordinates (xyz)",
                Some(animatix_core::spatial::Domain::Surface) => " · surface coordinates (at)",
                None => "",
            }
        } else {
            ""
        };
        return Some(HoverInfo {
            contents: format!("**{}** `{}`\n\nType: {}{}", kind, text, ty, placement),
            range,
        });
    }
    if let Some(info) = symbols.components.get(text) {
        let params_str = info
            .params
            .iter()
            .map(|p| match &p.param_type {
                Some(ty) => format!("{}: {:?}", p.name, ty),
                None => p.name.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mut contents = format!("**Component** `{}`\n\nParameters: ({})", text, params_str);
        if let Some(default_prop) = &info.default_prop {
            contents.push_str(&format!("\n\nDefault property: `{}`", default_prop.export_name));
        }
        if !info.public_props.is_empty() {
            let exports = info
                .public_props
                .iter()
                .map(|p| {
                    if p.is_default {
                        format!("`{}` (default)", p.export_name)
                    } else {
                        format!("`{}`", p.export_name)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            contents.push_str(&format!("\n\nPublic properties: {}", exports));
        }
        return Some(HoverInfo { contents, range });
    }
    if symbols.has_type(text) {
        if let Some(primitive) =
            manifest.primitives.iter().find(|primitive| primitive.type_name == text)
        {
            return Some(HoverInfo {
                contents: format!(
                    "**Type** `{}`\n\n{} ({})",
                    text,
                    primitive.display_name,
                    primitive.category.label()
                ),
                range,
            });
        }
        let doc = symbols.doc_of(text).unwrap_or("Unknown type.");
        let mut details = vec![format!("**Type** `{}`\n\n{}", text, doc)];
        if let Some(keys) = animatix_core::builtins::positional_keys_for_type(text)
            && !keys.is_empty()
        {
            details.push(format!("Positional: `{}({})`", text, keys.join(", ")));
        }
        if let Some(prop) = animatix_core::builtins::value_prop_for_type(text) {
            details.push(format!("Primary property: `{}`", prop));
        }
        return Some(HoverInfo {
            contents: details.join("\n\n"),
            range,
        });
    }
    let qualified_name = qualified_callable_at(tokens, token, text);
    let callable = qualified_name
        .as_deref()
        .and_then(|name| crate::completer::callable_for(name, symbols, manifest))
        .or_else(|| crate::completer::callable_for(text, symbols, manifest));
    if let Some(callable) = callable {
        return Some(HoverInfo {
            contents: format!(
                "**Callable** `{}`\n\n{}",
                crate::completer::callable_signature(&callable),
                callable.help
            ),
            range,
        });
    }
    if symbols.has_function(text)
        || qualified_name.as_ref().is_some_and(|name| symbols.has_function(name))
    {
        return Some(HoverInfo {
            contents: format!("**Callable** `{}`", qualified_name.as_deref().unwrap_or(text)),
            range,
        });
    }
    if symbols.has_keyword(text) {
        return Some(HoverInfo {
            contents: format!(
                "**Keyword** `{}`\n\n{}",
                text,
                animatix_syntax::builtins::keyword_documentation(text)
            ),
            range,
        });
    }

    // Property names are identifiers followed by `:` in a property list or
    // preceded by `.` in an access path.
    if is_property_position(tokens, token) {
        if let Some(property) = manifest.properties.iter().find(|property| property.name == text) {
            let actor_types = property.actor_types.join(", ");
            return Some(HoverInfo {
                contents: format!(
                    "**Property** `{}`\n\nType: {:?}\nExtensions: {}",
                    text, property.ty, actor_types
                ),
                range,
            });
        }
        if let Some(doc) = crate::completer::property_documentation(text) {
            return Some(HoverInfo {
                contents: format!("**Property** `{}`\n\n{}", text, doc),
                range,
            });
        }
    }

    None
}

fn qualified_callable_at(tokens: &[Token], token: &Token, text: &str) -> Option<String> {
    let index = tokens.iter().position(|candidate| candidate.span == token.span)?;
    if index >= 2
        && matches!(tokens[index - 1].kind, TokenKind::ColonColon)
        && let TokenKind::Ident(namespace) = &tokens[index - 2].kind
    {
        return Some(format!("{namespace}::{text}"));
    }
    if index >= 2
        && matches!(tokens[index - 1].kind, TokenKind::Dot)
        && let TokenKind::Ident(receiver) = &tokens[index - 2].kind
    {
        return Some(format!("{receiver}.{text}"));
    }
    // A standard callable is also available unqualified, but explicit `std::`
    // qualification should be reflected in the displayed signature.
    None
}

fn token_text<'a>(source: &'a str, token: &Token) -> Option<&'a str> {
    source.get(token.span.start..token.span.end)
}

fn is_property_position(tokens: &[Token], token: &Token) -> bool {
    let idx = tokens.iter().position(|t| t.span == token.span);
    match idx {
        Some(i) => {
            let next_is_colon =
                tokens.get(i + 1).is_some_and(|t| matches!(t.kind, TokenKind::Colon));
            let prev_is_dot = i > 0 && matches!(tokens[i - 1].kind, TokenKind::Dot);
            next_is_colon || prev_is_dot
        },
        None => false,
    }
}

fn hover_evolve(
    symbols: &SymbolTable,
    tokens: &[Token],
    token: &Token,
    text: &str,
    range: Option<(usize, usize, usize, usize)>,
) -> Option<HoverInfo> {
    let idx = tokens.iter().position(|t| t.span == token.span)?;
    if is_property_position(tokens, token)
        && crate::completer::inside_evolve_modifiers(tokens, idx)
        && let Some(doc) = crate::completer::evolve_modifier_documentation(text)
    {
        return Some(HoverInfo {
            contents: format!("**Evolve modifier** `{}`\n\n{}", text, doc),
            range,
        });
    }
    let open_brace = crate::completer::enclosing_evolve_block(tokens, idx)?;
    if let Some(doc) = crate::completer::evolve_builtin_hover(text) {
        return Some(HoverInfo {
            contents: doc.to_string(),
            range,
        });
    }
    if !symbols.labels.contains_key(text)
        && crate::completer::evolve_local_states(tokens, open_brace)
            .iter()
            .any(|(name, _)| *name == text)
    {
        return Some(HoverInfo {
            contents: format!(
                "**State variable** `{}`\n\nPrivate state variable in this `evolve` block.",
                text
            ),
            range,
        });
    }
    None
}
