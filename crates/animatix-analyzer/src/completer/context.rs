use super::*;
use crate::positions::token_index_at_start;

impl CompletionContext {
    pub(super) fn from_tokens(
        tokens: &[Token],
        byte: usize,
        symbols: &SymbolTable,
        source: &str,
    ) -> Self {
        let end = tokens.partition_point(|token| token.span.end <= byte);
        let previous = tokens[..end]
            .iter()
            .rposition(|token| !matches!(token.kind, TokenKind::Comment(_)));
        let Some(previous) = previous else {
            return CompletionContext::TopLevel;
        };

        if let Some(call) = call_context(tokens, previous, byte, source) {
            return call;
        }

        let prev = &tokens[previous];
        match &prev.kind {
            TokenKind::ColonColon => namespace_prefix(tokens, previous)
                .map(|prefix| CompletionContext::NamespacePosition { prefix })
                .unwrap_or(CompletionContext::Unknown),
            TokenKind::At
                if super::spatial::CursorSpace::at(tokens, byte, symbols, None)
                    .owner
                    .is_some_and(|ty| {
                        animatix_core::builtins::catalog::caps_for_type(ty).is_some_and(|c| {
                            c.child_processing == animatix_core::caps::ChildProcessingKind::Mask
                        })
                            || !animatix_core::spatial::role_for_type(ty).face_slots().is_empty()
                    }) =>
            {
                CompletionContext::FaceSlot
            },
            TokenKind::Comma => {
                if inside_evolve_modifiers(tokens, previous + 1) {
                    CompletionContext::EvolveModifierList
                } else {
                    CompletionContext::PropertyBlock {
                        actor_type: find_inline_actor_type(tokens, previous, symbols),
                    }
                }
            },
            TokenKind::Dot => receiver_before_dot(tokens, previous)
                .map(|receiver| CompletionContext::MethodPosition { receiver })
                .unwrap_or(CompletionContext::Unknown),
            TokenKind::Colon => {
                let name = tokens[..previous]
                    .iter()
                    .rev()
                    .find(|token| !matches!(token.kind, TokenKind::Comment(_)))
                    .and_then(|token| match &token.kind {
                        TokenKind::Ident(name) => Some(name),
                        _ => None,
                    });
                if let Some(key) = name
                    && inside_config_block(tokens, previous)
                {
                    return CompletionContext::ConfigValue { key: key.clone() };
                }
                let parent = enclosing_actor_type(tokens, previous, symbols);
                let known_label = name.is_some_and(|name| symbols.labels.contains_key(name));
                let property = name.is_some_and(|name| {
                    animatix_core::property::descriptor(name).is_some()
                        || animatix_core::builtins::is_property_alias(name)
                });
                if known_label
                    || !property && can_declare_child(tokens, byte, symbols, parent.as_deref())
                {
                    CompletionContext::TypePosition { parent }
                } else {
                    let actor_type = find_inline_actor_type(tokens, previous, symbols);
                    CompletionContext::PropertyValue {
                        property_name: name.cloned(),
                        actor_type,
                        receiver: None,
                    }
                }
            },
            TokenKind::Assign
            | TokenKind::PlusAssign
            | TokenKind::MinusAssign
            | TokenKind::StarAssign
            | TokenKind::ReactiveAssign => {
                let property_name = previous
                    .checked_sub(1)
                    .and_then(|idx| tokens.get(idx))
                    .and_then(|token| match &token.kind {
                        TokenKind::Ident(n) => Some(n.clone()),
                        _ => None,
                    });
                let receiver =
                    previous.checked_sub(2).and_then(|dot| receiver_before_dot(tokens, dot));
                CompletionContext::PropertyValue {
                    property_name,
                    actor_type: None,
                    receiver,
                }
            },
            TokenKind::LBracket => {
                if inside_evolve_modifiers(tokens, previous + 1) {
                    CompletionContext::EvolveModifierList
                } else {
                    CompletionContext::ModifierList
                }
            },
            TokenKind::Ident(_) => {
                if inside_evolve_modifiers(tokens, previous + 1)
                    && prev_non_comment(tokens, previous).is_some_and(|p| {
                        matches!(tokens[p].kind, TokenKind::LBracket | TokenKind::Comma)
                    })
                {
                    CompletionContext::EvolveModifierList
                } else if let Some(key) = config_value_key_before_value(tokens, previous) {
                    CompletionContext::ConfigValue { key }
                } else if in_verb_position(tokens, prev, source) {
                    CompletionContext::CallablePosition
                } else {
                    CompletionContext::Unknown
                }
            },
            TokenKind::Str(_) | TokenKind::RawStr(_) => {
                if is_unterminated_string(prev, source)
                    && let Some(key) = config_value_key_before_value(tokens, previous)
                {
                    CompletionContext::ConfigValue { key }
                } else {
                    CompletionContext::Unknown
                }
            },
            TokenKind::LBrace => {
                if enclosing_evolve_block(tokens, previous + 1).is_some() {
                    CompletionContext::EvolveBody
                } else {
                    CompletionContext::PropertyBlock {
                        actor_type: find_actor_type_before_brace(tokens, prev, symbols),
                    }
                }
            },
            _ => CompletionContext::Unknown,
        }
    }
}

fn can_declare_child(
    tokens: &[Token],
    byte: usize,
    symbols: &SymbolTable,
    parent: Option<&str>,
) -> bool {
    use animatix_core::spatial::Domain;

    parent.is_some_and(|p| {
        animatix_core::builtins::caps_for_type(p)
            .is_some_and(|c| c.is_captions() || c.is_group_like())
            || matches!(
                animatix_core::spatial::role_for_type(p),
                animatix_core::spatial::SpatialRole::Space
                    | animatix_core::spatial::SpatialRole::Group
                    | animatix_core::spatial::SpatialRole::Plane
            )
    })
        || matches!(
            super::spatial::CursorSpace::at(tokens, byte, symbols, None).domain,
            Some(Domain::Model | Domain::Surface)
        )
}

fn receiver_before_dot(tokens: &[Token], mut dot: usize) -> Option<String> {
    let mut parts = Vec::new();
    while dot > 0 && tokens[dot].kind == TokenKind::Dot {
        let TokenKind::Ident(name) = &tokens[dot - 1].kind else {
            break;
        };
        parts.push(name.as_str());
        let Some(previous) = dot.checked_sub(2) else {
            break;
        };
        dot = previous;
    }
    parts.reverse();
    (!parts.is_empty()).then(|| parts.join("."))
}

fn enclosing_actor_type(tokens: &[Token], cursor: usize, symbols: &SymbolTable) -> Option<String> {
    let mut depth = 0;
    for (index, token) in tokens[..cursor].iter().enumerate().rev() {
        match token.kind {
            TokenKind::RBrace => depth += 1,
            TokenKind::LBrace if depth > 0 => depth -= 1,
            TokenKind::LBrace => {
                return tokens[..index]
                    .windows(2)
                    .rev()
                    .take_while(|pair| {
                        !matches!(
                            pair[1].kind,
                            TokenKind::LBrace | TokenKind::RBrace | TokenKind::Time { .. }
                        )
                    })
                    .find_map(|pair| match (&pair[0].kind, &pair[1].kind) {
                        (TokenKind::Colon, TokenKind::Ident(name)) if symbols.has_type(name) => {
                            Some(name.clone())
                        },
                        _ => None,
                    });
            },
            _ => {}, // Only braces delimit the containing actor body.
        }
    }
    None
}

// At an inline property's colon, search back to the declaration's type.
fn find_inline_actor_type(tokens: &[Token], colon: usize, symbols: &SymbolTable) -> Option<String> {
    for (index, token) in tokens[..colon].iter().enumerate().rev() {
        match &token.kind {
            TokenKind::Ident(name)
                if index >= 2
                    && matches!(tokens[index - 1].kind, TokenKind::Colon)
                    && animatix_syntax::typing::known_properties().contains_key(name) =>
            {
                return Some(name.clone());
            },
            TokenKind::RBrace if index + 1 == colon => return None,
            TokenKind::LBrace => return find_actor_type_before_brace(tokens, token, symbols),
            _ => {},
        }
    }
    None
}

fn namespace_prefix(tokens: &[Token], separator: usize) -> Option<String> {
    let mut segments = Vec::new();
    let mut cursor = separator.checked_sub(1)?;
    let TokenKind::Ident(name) = &tokens[cursor].kind else {
        return None;
    };
    segments.push(name.clone());
    while cursor >= 2 && matches!(&tokens[cursor - 1].kind, TokenKind::ColonColon) {
        cursor -= 2;
        let TokenKind::Ident(name) = &tokens[cursor].kind else {
            break;
        };
        segments.push(name.clone());
    }
    segments.reverse();
    Some(segments.join("::"))
}

fn call_context(
    tokens: &[Token],
    previous: usize,
    byte: usize,
    source: &str,
) -> Option<CompletionContext> {
    let mut nested = 0usize;
    let mut open = None;
    for index in (0..=previous).rev() {
        match &tokens[index].kind {
            TokenKind::RParen => nested += 1,
            TokenKind::LParen if nested == 0 => {
                open = Some(index);
                break;
            },
            TokenKind::LParen => nested -= 1,
            _ => {},
        }
    }
    let open = open?;
    let name_index = open.checked_sub(1)?;
    let TokenKind::Ident(_) = &tokens[name_index].kind else {
        return None;
    };
    let mut callee_start = name_index;
    while callee_start >= 2
        && matches!(&tokens[callee_start - 1].kind, TokenKind::ColonColon | TokenKind::Dot)
        && matches!(&tokens[callee_start - 2].kind, TokenKind::Ident(_))
    {
        callee_start -= 2;
    }
    let callee = tokens[callee_start..=name_index]
        .iter()
        .map(|token| match &token.kind {
            TokenKind::Ident(name) => name.as_str(),
            TokenKind::ColonColon => "::",
            TokenKind::Dot => ".",
            _ => "",
        })
        .collect::<String>();

    let args_start = tokens[open].span.end;
    let text = source.get(args_start..byte).unwrap_or_default();
    let segments = call_segments(text);
    let argument_index = segments.len().saturating_sub(1);
    let current = segments.last().copied().unwrap_or_default();
    let current_name = top_level_named_argument(current).map(str::to_owned);
    let supplied_names = segments
        .iter()
        .take(segments.len().saturating_sub(1))
        .filter_map(|segment| top_level_named_argument(segment).map(str::to_owned))
        .collect();
    Some(CompletionContext::CallArgument {
        callee: Some(callee),
        argument_index,
        current_name,
        supplied_names,
    })
}

fn call_segments(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut parens = 0i32;
    let mut brackets = 0i32;
    let mut braces = 0i32;
    let mut quote = None;
    let mut escaped = false;
    for (index, ch) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            continue;
        }
        match ch {
            '(' => parens += 1,
            ')' => parens -= 1,
            '[' => brackets += 1,
            ']' => brackets -= 1,
            '{' => braces += 1,
            '}' => braces -= 1,
            ',' if parens == 0 && brackets == 0 && braces == 0 => {
                parts.push(text[start..index].trim());
                start = index + ch.len_utf8();
            },
            _ => {},
        }
    }
    parts.push(text[start..].trim());
    parts
}

fn top_level_named_argument(segment: &str) -> Option<&str> {
    let mut depth = 0i32;
    for (index, ch) in segment.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ':' if depth == 0 => {
                let name = segment[..index].trim();
                return (!name.is_empty()).then_some(name);
            },
            _ => {},
        }
    }
    None
}

/// True when this identifier starts an expression statement, where callable
/// completion is useful for replacing a misspelled function name.
pub(super) fn in_verb_position(tokens: &[Token], token: &Token, source: &str) -> bool {
    let Some(index) = token_index_at_start(tokens, token.span.start) else {
        return false;
    };
    let before = tokens[..index].iter().rev().find(|t| !matches!(t.kind, TokenKind::Comment(_)));
    let Some(before) = before else {
        return true;
    };
    let has_newline_between = source
        .get(before.span.start..token.span.start)
        .is_some_and(|gap| gap.as_bytes().contains(&b'\n'));
    has_newline_between || matches!(before.kind, TokenKind::Time { .. } | TokenKind::LBrace)
}

pub(super) fn find_actor_type_before_brace(
    tokens: &[Token],
    brace: &Token,
    symbols: &SymbolTable,
) -> Option<String> {
    let idx = token_index_at_start(tokens, brace.span.start)?;
    for t in tokens[..idx].iter().rev() {
        if let TokenKind::Ident(name) = &t.kind
            && symbols.has_type(name)
        {
            return Some(name.clone());
        }
    }
    None
}

fn inside_config_block(tokens: &[Token], cursor: usize) -> bool {
    let mut depth = 0usize;
    for (index, token) in tokens[..cursor].iter().enumerate().rev() {
        match token.kind {
            TokenKind::RBrace => depth += 1,
            TokenKind::LBrace if depth > 0 => depth -= 1,
            TokenKind::LBrace => {
                return tokens[..index]
                    .iter()
                    .rev()
                    .find(|t| !matches!(t.kind, TokenKind::Comment(_)))
                    .is_some_and(|t| matches!(&t.kind, TokenKind::Keyword(kw) if kw == "config"));
            },
            _ => {},
        }
    }
    false
}

fn is_unterminated_string(token: &Token, source: &str) -> bool {
    let Some(raw) = source.get(token.span.start..token.span.end) else {
        return false;
    };
    let Some(quote) = raw.bytes().next().filter(|&b| b == b'"' || b == b'\'') else {
        return false;
    };
    if raw.len() < 2 || raw.as_bytes()[raw.len() - 1] != quote {
        return true;
    }
    let backslashes = raw[..raw.len() - 1].bytes().rev().take_while(|&b| b == b'\\').count();
    backslashes % 2 == 1
}

fn config_value_key_before_value(tokens: &[Token], value_index: usize) -> Option<String> {
    let colon_index = tokens[..value_index]
        .iter()
        .enumerate()
        .rev()
        .find(|(_, token)| !matches!(token.kind, TokenKind::Comment(_)))
        .filter(|(_, token)| matches!(token.kind, TokenKind::Colon))
        .map(|(idx, _)| idx)?;
    if !inside_config_block(tokens, colon_index) {
        return None;
    }
    tokens[..colon_index]
        .iter()
        .rev()
        .find(|token| !matches!(token.kind, TokenKind::Comment(_)))
        .and_then(|token| match &token.kind {
            TokenKind::Ident(name) => Some(name.clone()),
            _ => None,
        })
}

fn prev_non_comment(tokens: &[Token], index: usize) -> Option<usize> {
    tokens[..index]
        .iter()
        .rposition(|token| !matches!(token.kind, TokenKind::Comment(_)))
}

fn is_evolve_brace(tokens: &[Token], open_brace: usize) -> bool {
    let Some(mut idx) = prev_non_comment(tokens, open_brace) else {
        return false;
    };
    if matches!(tokens[idx].kind, TokenKind::RBracket) {
        let mut depth = 1usize;
        while idx > 0 && depth > 0 {
            idx -= 1;
            match tokens[idx].kind {
                TokenKind::RBracket => depth += 1,
                TokenKind::LBracket => depth -= 1,
                _ => {},
            }
        }
        if depth != 0 {
            return false;
        }
        let Some(before_bracket) = prev_non_comment(tokens, idx) else {
            return false;
        };
        idx = before_bracket;
    }
    matches!(&tokens[idx].kind, TokenKind::Keyword(kw) if kw == "evolve")
}

/// Return the opening `{` token index of the enclosing `evolve { ... }` block, if any.
pub(crate) fn enclosing_evolve_block(tokens: &[Token], cursor: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens[..cursor].iter().enumerate().rev() {
        match token.kind {
            TokenKind::RBrace => depth += 1,
            TokenKind::LBrace if depth > 0 => depth -= 1,
            TokenKind::LBrace if is_evolve_brace(tokens, index) => return Some(index),
            _ => {},
        }
    }
    None
}

/// True when `tokens[..cursor]` sits inside an `evolve [...]` modifier bracket list.
pub(crate) fn inside_evolve_modifiers(tokens: &[Token], cursor: usize) -> bool {
    let mut depth = 0usize;
    for (index, token) in tokens[..cursor].iter().enumerate().rev() {
        match token.kind {
            TokenKind::RBracket => depth += 1,
            TokenKind::LBracket if depth > 0 => depth -= 1,
            TokenKind::LBracket => {
                return prev_non_comment(tokens, index).is_some_and(
                    |prev| matches!(&tokens[prev].kind, TokenKind::Keyword(kw) if kw == "evolve"),
                );
            },
            TokenKind::LBrace | TokenKind::RBrace => return false,
            _ => {},
        }
    }
    false
}

/// Collect `(name, is_pub)` for all `state` / `pub state` declarations at the top level
/// of the `evolve` block starting at `open_brace`.
pub(crate) fn evolve_local_states(tokens: &[Token], open_brace: usize) -> Vec<(&str, bool)> {
    let mut states = Vec::new();
    let mut depth = 0usize;
    let mut i = open_brace + 1;
    while i < tokens.len() {
        match &tokens[i].kind {
            TokenKind::LBrace => depth += 1,
            TokenKind::RBrace => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            },
            TokenKind::Keyword(kw) if depth == 0 && kw == "state" => {
                let is_pub = prev_non_comment(tokens, i).is_some_and(
                    |p| matches!(&tokens[p].kind, TokenKind::Keyword(k) if k == "pub"),
                );
                if let Some(next) =
                    tokens[i + 1..].iter().find(|t| !matches!(t.kind, TokenKind::Comment(_)))
                    && let TokenKind::Ident(name) = &next.kind
                {
                    states.push((name.as_str(), is_pub));
                }
            },
            _ => {},
        }
        i += 1;
    }
    states
}
