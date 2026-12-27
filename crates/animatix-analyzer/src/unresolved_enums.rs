//! Typed enum-literal recognition for `unresolved-variable` suppression.
//!
//! Bare enum variants passed positionally to components or functions
//! (`Backdrop(dot_grid)`, `fx::Backdrop(paper_grain, grain_amount: 0.03)`),
//! nested inside `if`/`else` or `match` arms of typed enum properties,
//! used as `Enum(...)` parameter defaults, assigned to exported component
//! enum properties, or compared against `Enum(...)` parameters inside a
//! component/function body are valid enum literals rather than variable reads.

use std::collections::HashMap;

use animatix_core::callable::CallableType;
use animatix_syntax::ast::{ParamDef, Stmt, TypeAnnotation};
use animatix_syntax::module::Namespace;
use animatix_syntax::token::{Token, TokenKind};
use animatix_syntax::typing;

use crate::symbol_table::SymbolTable;

pub(crate) fn is_typed_enum_literal(
    tokens: &[Token],
    index: usize,
    ident: &str,
    symbols: &SymbolTable,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
) -> bool {
    for lparen in enclosing_lparens(tokens, index) {
        if matches_paren_context(tokens, lparen, index, ident, symbols, imported_namespaces) {
            return true;
        }
    }
    if matches_inline_property_expr(tokens, index, ident, symbols, imported_namespaces) {
        return true;
    }
    if matches_enum_assignment(tokens, index, ident, symbols, imported_namespaces) {
        return true;
    }
    matches_enclosing_param_comparison(tokens, index, ident, symbols, imported_namespaces)
}

fn prev_sig(tokens: &[Token], mut before: usize) -> Option<usize> {
    while before > 0 {
        before -= 1;
        if !matches!(tokens[before].kind, TokenKind::Comment(_)) {
            return Some(before);
        }
    }
    None
}

fn next_sig(tokens: &[Token], mut after: usize) -> Option<usize> {
    after += 1;
    while after < tokens.len() {
        if !matches!(tokens[after].kind, TokenKind::Comment(_)) {
            return Some(after);
        }
        after += 1;
    }
    None
}

fn enclosing_lparens(tokens: &[Token], index: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut parens = 0i32;
    let mut braces = 0i32;
    let mut brackets = 0i32;
    let mut i = index;
    while i > 0 {
        i -= 1;
        match &tokens[i].kind {
            TokenKind::Comment(_) => {},
            TokenKind::RParen => parens += 1,
            TokenKind::LParen => {
                if parens > 0 {
                    parens -= 1;
                } else {
                    out.push(i);
                }
            },
            TokenKind::RBrace => braces += 1,
            TokenKind::LBrace => {
                if braces > 0 {
                    braces -= 1;
                }
            },
            TokenKind::RBracket => brackets += 1,
            TokenKind::LBracket => {
                if brackets > 0 {
                    brackets -= 1;
                } else {
                    break;
                }
            },
            _ => {},
        }
    }
    out
}

struct ParenArgSlot<'a> {
    arg_index: usize,
    named_key: Option<&'a str>,
    after_assign: bool,
}

fn slot_in_parens<'a>(tokens: &'a [Token], lparen: usize, target: usize) -> ParenArgSlot<'a> {
    let mut d_paren = 0i32;
    let mut d_brace = 0i32;
    let mut d_bracket = 0i32;
    let mut arg_index = 0usize;
    let mut seg_start = lparen + 1;
    let mut after_assign = false;

    for (pos, tok) in tokens.iter().enumerate().take(target).skip(lparen + 1) {
        match &tok.kind {
            TokenKind::Comment(_) => {},
            TokenKind::LParen => d_paren += 1,
            TokenKind::RParen => d_paren -= 1,
            TokenKind::LBrace => d_brace += 1,
            TokenKind::RBrace => d_brace -= 1,
            TokenKind::LBracket => d_bracket += 1,
            TokenKind::RBracket => d_bracket -= 1,
            TokenKind::Comma if d_paren == 0 && d_brace == 0 && d_bracket == 0 => {
                arg_index += 1;
                seg_start = pos + 1;
                after_assign = false;
            },
            TokenKind::Assign if d_paren == 0 && d_brace == 0 && d_bracket == 0 => {
                after_assign = true;
            },
            _ => {},
        }
    }

    let first = (seg_start..=target).find(|&k| !matches!(tokens[k].kind, TokenKind::Comment(_)));
    let named_key = first.and_then(|k| match &tokens[k].kind {
        TokenKind::Ident(name) => {
            let colon = next_sig(tokens, k)?;
            (colon < target && matches!(tokens[colon].kind, TokenKind::Colon))
                .then_some(name.as_str())
        },
        _ => None,
    });

    ParenArgSlot {
        arg_index,
        named_key,
        after_assign,
    }
}

enum CalleeRef<'a> {
    DefHeader { is_component: bool, name: &'a str },
    Path(String),
    Method { receiver: &'a str, method: &'a str },
}

fn parse_callee_before_lparen(tokens: &[Token], lparen: usize) -> Option<CalleeRef<'_>> {
    let name_idx = prev_sig(tokens, lparen)?;
    let TokenKind::Ident(last_seg) = &tokens[name_idx].kind else {
        return None;
    };

    if let Some(kw_idx) = prev_sig(tokens, name_idx) {
        match &tokens[kw_idx].kind {
            TokenKind::Keyword(k) if k == "component" => {
                return Some(CalleeRef::DefHeader {
                    is_component: true,
                    name: last_seg.as_str(),
                });
            },
            TokenKind::Keyword(k) if k == "fn" => {
                return Some(CalleeRef::DefHeader {
                    is_component: false,
                    name: last_seg.as_str(),
                });
            },
            TokenKind::Dot => {
                if let Some(recv_idx) = prev_sig(tokens, kw_idx)
                    && let TokenKind::Ident(receiver) = &tokens[recv_idx].kind
                {
                    return Some(CalleeRef::Method {
                        receiver: receiver.as_str(),
                        method: last_seg.as_str(),
                    });
                }
            },
            _ => {},
        }
    }

    let mut segments = vec![last_seg.as_str()];
    let mut cursor = name_idx;
    while let Some(cc_idx) = prev_sig(tokens, cursor) {
        if !matches!(tokens[cc_idx].kind, TokenKind::ColonColon) {
            break;
        }
        let Some(seg_idx) = prev_sig(tokens, cc_idx) else {
            break;
        };
        let TokenKind::Ident(seg) = &tokens[seg_idx].kind else {
            break;
        };
        segments.push(seg.as_str());
        cursor = seg_idx;
    }
    segments.reverse();
    Some(CalleeRef::Path(segments.join("::")))
}

fn matches_paren_context(
    tokens: &[Token],
    lparen: usize,
    index: usize,
    ident: &str,
    symbols: &SymbolTable,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
) -> bool {
    let Some(callee) = parse_callee_before_lparen(tokens, lparen) else {
        return false;
    };
    let slot = slot_in_parens(tokens, lparen, index);

    match callee {
        CalleeRef::DefHeader { is_component, name } => {
            if !slot.after_assign {
                return false;
            }
            if is_component {
                component_accepts_enum(
                    name,
                    slot.named_key,
                    Some(slot.arg_index),
                    ident,
                    symbols,
                    imported_namespaces,
                )
            } else {
                function_accepts_enum(
                    name,
                    slot.named_key,
                    Some(slot.arg_index),
                    ident,
                    symbols,
                    imported_namespaces,
                )
            }
        },
        CalleeRef::Path(path) => {
            let pos = slot.named_key.is_none().then_some(slot.arg_index);
            component_accepts_enum(&path, slot.named_key, pos, ident, symbols, imported_namespaces)
                || builtin_actor_accepts_enum(&path, slot.named_key, pos, ident, symbols)
                || function_accepts_enum(
                    &path,
                    slot.named_key,
                    pos,
                    ident,
                    symbols,
                    imported_namespaces,
                )
                || standard_callable_accepts_enum(&path, slot.named_key, pos, ident)
        },
        CalleeRef::Method { receiver, method } => method_accepts_enum(
            receiver,
            method,
            slot.named_key,
            slot.named_key.is_none().then_some(slot.arg_index),
            ident,
            symbols,
            imported_namespaces,
        ),
    }
}

fn lookup_namespace<'a>(
    namespaces: &'a HashMap<String, Namespace>,
    prefix: &str,
) -> Option<&'a Namespace> {
    let mut parts = prefix.split("::");
    let mut ns = namespaces.get(parts.next()?)?;
    for part in parts {
        ns = ns.namespaces.get(part)?;
    }
    Some(ns)
}

fn annotation_has_enum(
    ann: &TypeAnnotation,
    ident: &str,
    symbols: &SymbolTable,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
    local_aliases: Option<&HashMap<String, TypeAnnotation>>,
    depth: u8,
) -> bool {
    if depth > 8 {
        return false;
    }
    match ann {
        TypeAnnotation::Enum(variants) => variants.iter().any(|v| v == ident),
        TypeAnnotation::Union(parts) => parts.iter().any(|p| {
            annotation_has_enum(p, ident, symbols, imported_namespaces, local_aliases, depth + 1)
        }),
        TypeAnnotation::Alias(alias) => {
            if let Some(target) = local_aliases.and_then(|m| m.get(alias)) {
                return annotation_has_enum(
                    target,
                    ident,
                    symbols,
                    imported_namespaces,
                    local_aliases,
                    depth + 1,
                );
            }
            if let Some((ns_prefix, type_name)) = alias.rsplit_once("::") {
                if let Some(ns_table) = symbols.namespace_table(ns_prefix)
                    && let Some(target) = ns_table.type_aliases.get(type_name)
                {
                    return annotation_has_enum(
                        target,
                        ident,
                        ns_table,
                        imported_namespaces,
                        Some(&ns_table.type_aliases),
                        depth + 1,
                    );
                }
                if let Some(ns) = imported_namespaces.and_then(|m| lookup_namespace(m, ns_prefix))
                    && let Some(target) = ns.type_exports.get(type_name)
                {
                    return annotation_has_enum(
                        target,
                        ident,
                        symbols,
                        imported_namespaces,
                        Some(&ns.type_exports),
                        depth + 1,
                    );
                }
            }
            symbols.type_aliases.get(alias).is_some_and(|target| {
                annotation_has_enum(
                    target,
                    ident,
                    symbols,
                    imported_namespaces,
                    local_aliases,
                    depth + 1,
                )
            })
        },
        _ => false,
    }
}

fn typing_has_enum(ty: &typing::Type, ident: &str) -> bool {
    match ty {
        typing::Type::Enum(variants) => variants.iter().any(|v| v == ident),
        typing::Type::Union(parts) => parts.iter().any(|p| typing_has_enum(p, ident)),
        _ => false,
    }
}

fn callable_has_enum(ty: &CallableType, ident: &str) -> bool {
    match ty {
        CallableType::Enum(variants) => variants.iter().any(|v| v == ident),
        CallableType::Union(parts) => parts.iter().any(|p| callable_has_enum(p, ident)),
        _ => false,
    }
}

fn component_accepts_enum(
    callee: &str,
    named_key: Option<&str>,
    positional: Option<usize>,
    ident: &str,
    symbols: &SymbolTable,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
) -> bool {
    let ns_aliases = callee
        .rsplit_once("::")
        .and_then(|(prefix, _)| symbols.namespace_table(prefix))
        .map(|t| &t.type_aliases);

    if let Some(comp) = symbols
        .components
        .get(callee)
        .or_else(|| symbols.resolve_namespaced_component(callee))
    {
        let param = if let Some(key) = named_key {
            comp.params.iter().find(|p| p.name == key)
        } else {
            positional.and_then(|idx| comp.params.get(idx))
        };
        if let Some(ann) = param.and_then(|p| p.param_type.as_ref())
            && annotation_has_enum(ann, ident, symbols, imported_namespaces, ns_aliases, 0)
        {
            return true;
        }
        if let Some(key) = named_key
            && comp
                .public_props
                .iter()
                .find(|p| p.export_name == key)
                .and_then(|p| p.ty.as_ref())
                .is_some_and(|ty| typing_has_enum(ty, ident))
        {
            return true;
        }
    }

    if let Some((ns_prefix, comp_name)) = callee.rsplit_once("::")
        && let Some(ns) = imported_namespaces.and_then(|m| lookup_namespace(m, ns_prefix))
        && let Some(def) = ns.component_exports.get(comp_name)
    {
        let param = if let Some(key) = named_key {
            def.params.iter().find(|p| p.name == key)
        } else {
            positional.and_then(|idx| def.params.get(idx))
        };
        if let Some(ann) = param.and_then(|p| p.param_type.as_ref())
            && annotation_has_enum(
                ann,
                ident,
                symbols,
                imported_namespaces,
                Some(&ns.type_exports),
                0,
            )
        {
            return true;
        }
    }

    if let Some(scopes) = &symbols.spatial_imports
        && let Some(entry) = scopes.visible.get(callee)
    {
        let param = if let Some(key) = named_key {
            entry.definition.params.iter().find(|p| p.name == key)
        } else {
            positional.and_then(|idx| entry.definition.params.get(idx))
        };
        if let Some(ann) = param.and_then(|p| p.param_type.as_ref())
            && annotation_has_enum(ann, ident, symbols, imported_namespaces, None, 0)
        {
            return true;
        }
    }

    false
}

fn builtin_actor_accepts_enum(
    callee: &str,
    named_key: Option<&str>,
    positional: Option<usize>,
    ident: &str,
    symbols: &SymbolTable,
) -> bool {
    let canonical_ty = animatix_core::builtins::canonical_actor_type(callee);
    let prop_key = if let Some(key) = named_key {
        Some(animatix_core::builtins::canonical_property_alias(callee, key))
    } else {
        positional.and_then(|idx| {
            animatix_core::builtins::positional_keys_for_type(callee)
                .and_then(|keys| keys.get(idx).copied())
                .map(|k| animatix_core::builtins::canonical_property_alias(callee, k))
        })
    };
    let Some(prop) = prop_key else {
        return false;
    };
    symbols
        .property_type(canonical_ty, prop)
        .or_else(|| symbols.property_type(callee, prop))
        .is_some_and(|ty| typing_has_enum(ty, ident))
}

fn param_defs_accept_enum(
    params: &[ParamDef],
    named_key: Option<&str>,
    positional: Option<usize>,
    ident: &str,
    symbols: &SymbolTable,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
    local_aliases: Option<&HashMap<String, TypeAnnotation>>,
) -> bool {
    let param = if let Some(key) = named_key {
        params.iter().find(|p| p.name == key)
    } else {
        positional.and_then(|idx| params.get(idx))
    };
    param.and_then(|p| p.param_type.as_ref()).is_some_and(|ann| {
        annotation_has_enum(ann, ident, symbols, imported_namespaces, local_aliases, 0)
    })
}

fn function_accepts_enum(
    callee: &str,
    named_key: Option<&str>,
    positional: Option<usize>,
    ident: &str,
    symbols: &SymbolTable,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
) -> bool {
    let ns_aliases = callee
        .rsplit_once("::")
        .and_then(|(prefix, _)| symbols.namespace_table(prefix))
        .map(|t| &t.type_aliases);

    if let Some(func) = symbols
        .function_defs
        .get(callee)
        .or_else(|| symbols.resolve_namespaced_function(callee))
        && param_defs_accept_enum(
            &func.params,
            named_key,
            positional,
            ident,
            symbols,
            imported_namespaces,
            ns_aliases,
        )
    {
        return true;
    }

    if let Some((ns_prefix, fn_name)) = callee.rsplit_once("::")
        && let Some(ns) = imported_namespaces.and_then(|m| lookup_namespace(m, ns_prefix))
        && let Some(template) = ns.function_exports.get(fn_name)
    {
        return param_defs_accept_enum(
            &template.params,
            named_key,
            positional,
            ident,
            symbols,
            imported_namespaces,
            Some(&ns.type_exports),
        );
    }

    false
}

fn standard_callable_accepts_enum(
    callee: &str,
    named_key: Option<&str>,
    positional: Option<usize>,
    ident: &str,
) -> bool {
    for callable in animatix_core::builtins::callable::callables() {
        let matches_name = callable.qualified_name() == callee
            || (callable.namespace == "std" && callable.name == callee);
        if !matches_name {
            continue;
        }
        let param = if let Some(key) = named_key {
            callable.params.iter().find(|p| p.name == key)
        } else {
            positional.and_then(|idx| callable.params.get(idx))
        };
        if param.is_some_and(|p| callable_has_enum(&p.ty, ident)) {
            return true;
        }
    }
    false
}

fn receiver_actor_type<'a>(receiver: &str, symbols: &'a SymbolTable) -> Option<&'a str> {
    symbols
        .labels
        .get(receiver)
        .and_then(|info| info.ty.as_deref())
        .or_else(|| symbols.inline_child_type(receiver))
}

fn method_accepts_enum(
    receiver: &str,
    method: &str,
    named_key: Option<&str>,
    positional: Option<usize>,
    ident: &str,
    symbols: &SymbolTable,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
) -> bool {
    if let Some(actor_ty) = receiver_actor_type(receiver, symbols) {
        let body = symbols
            .component_defs
            .get(actor_ty)
            .or_else(|| symbols.resolve_namespaced_component_def(actor_ty))
            .map(|d| d.body.as_slice())
            .or_else(|| {
                symbols
                    .spatial_imports
                    .as_ref()
                    .and_then(|s| s.visible.get(actor_ty))
                    .map(|e| e.definition.body.as_slice())
            })
            .or_else(|| {
                let (ns_prefix, comp_name) = actor_ty.rsplit_once("::")?;
                imported_namespaces
                    .and_then(|m| lookup_namespace(m, ns_prefix))
                    .and_then(|ns| ns.component_exports.get(comp_name))
                    .map(|d| d.body.as_slice())
            });

        if let Some(stmts) = body {
            for stmt in stmts {
                if let Stmt::FnDecl {
                    is_pub: true,
                    name,
                    params,
                    ..
                } = stmt
                    && name == method
                    && param_defs_accept_enum(
                        params,
                        named_key,
                        positional,
                        ident,
                        symbols,
                        imported_namespaces,
                        None,
                    )
                {
                    return true;
                }
            }
        }
    }

    // Standard actor methods take the receiver as implicit parameter 0.
    standard_callable_accepts_enum(method, named_key, positional.map(|i| i + 1), ident)
}

fn matches_inline_property_expr(
    tokens: &[Token],
    index: usize,
    ident: &str,
    symbols: &SymbolTable,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
) -> bool {
    let mut parens = 0i32;
    let mut braces = 0i32;
    let mut brackets = 0i32;
    let mut prop_colon = None;
    let mut i = index;
    while i > 0 {
        i -= 1;
        match &tokens[i].kind {
            TokenKind::Comment(_) => {},
            TokenKind::RParen => parens += 1,
            TokenKind::LParen => {
                if parens > 0 {
                    parens -= 1;
                } else {
                    return false;
                }
            },
            TokenKind::RBracket => brackets += 1,
            TokenKind::LBracket => {
                if brackets > 0 {
                    brackets -= 1;
                } else {
                    return false;
                }
            },
            TokenKind::RBrace => braces += 1,
            TokenKind::LBrace => {
                if braces > 0 {
                    braces -= 1;
                }
            },
            TokenKind::Comma | TokenKind::Assign if parens == 0 && braces == 0 && brackets == 0 => {
                return false;
            },
            TokenKind::Colon if parens == 0 && brackets == 0 => {
                prop_colon = Some(i);
                break;
            },
            _ => {},
        }
    }

    let Some(colon_idx) = prop_colon else {
        return false;
    };
    let Some(prop_idx) = prev_sig(tokens, colon_idx) else {
        return false;
    };
    let TokenKind::Ident(prop_name) = &tokens[prop_idx].kind else {
        return false;
    };

    // Walk backward across preceding `, prop: val` pairs on this declaration to find its type.
    let mut j = prop_idx;
    let mut p = 0i32;
    let mut b = 0i32;
    let mut k = 0i32;
    while j > 0 {
        j -= 1;
        match &tokens[j].kind {
            TokenKind::Comment(_) => {},
            TokenKind::RParen => p += 1,
            TokenKind::LParen => p = (p - 1).max(0),
            TokenKind::RBrace => b += 1,
            TokenKind::LBrace => {
                if b > 0 {
                    b -= 1;
                } else {
                    break;
                }
            },
            TokenKind::RBracket => k += 1,
            TokenKind::LBracket => k = (k - 1).max(0),
            TokenKind::Colon if p == 0 && b == 0 && k == 0 => {
                // `label: TypeName(...) , prop: ...` or `label: ns::TypeName, prop: ...`
                if let Some(ty_start) = next_sig(tokens, j)
                    && let Some(ty_path) = read_forward_type_path(tokens, ty_start)
                    && (component_accepts_enum(
                        &ty_path,
                        Some(prop_name),
                        None,
                        ident,
                        symbols,
                        imported_namespaces,
                    ) || builtin_actor_accepts_enum(
                        &ty_path,
                        Some(prop_name),
                        None,
                        ident,
                        symbols,
                    ))
                {
                    return true;
                }
            },
            _ => {},
        }
    }
    false
}

fn read_forward_type_path(tokens: &[Token], start: usize) -> Option<String> {
    let TokenKind::Ident(first) = &tokens.get(start)?.kind else {
        return None;
    };
    let mut path = first.clone();
    let mut cursor = start;
    while let Some(cc) = next_sig(tokens, cursor) {
        if !matches!(tokens[cc].kind, TokenKind::ColonColon) {
            break;
        }
        let Some(seg_idx) = next_sig(tokens, cc) else {
            break;
        };
        let TokenKind::Ident(seg) = &tokens[seg_idx].kind else {
            break;
        };
        path.push_str("::");
        path.push_str(seg);
        cursor = seg_idx;
    }
    Some(path)
}

fn matches_enum_assignment(
    tokens: &[Token],
    index: usize,
    ident: &str,
    symbols: &SymbolTable,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
) -> bool {
    let mut parens = 0i32;
    let mut braces = 0i32;
    let mut brackets = 0i32;
    let mut assign_idx = None;
    let mut i = index;
    while i > 0 {
        i -= 1;
        match &tokens[i].kind {
            TokenKind::Comment(_) => {},
            TokenKind::RParen => parens += 1,
            TokenKind::LParen => {
                if parens > 0 {
                    parens -= 1;
                } else {
                    return false;
                }
            },
            TokenKind::RBracket => brackets += 1,
            TokenKind::LBracket => {
                if brackets > 0 {
                    brackets -= 1;
                } else {
                    return false;
                }
            },
            TokenKind::RBrace => braces += 1,
            TokenKind::LBrace => {
                if braces > 0 {
                    braces -= 1;
                }
            },
            TokenKind::Assign if parens == 0 && brackets == 0 => {
                assign_idx = Some(i);
                break;
            },
            TokenKind::Comma | TokenKind::Colon if parens == 0 && braces == 0 && brackets == 0 => {
                return false;
            },
            _ => {},
        }
    }
    let Some(eq_idx) = assign_idx else {
        return false;
    };
    let Some(rhs_of_lhs) = prev_sig(tokens, eq_idx) else {
        return false;
    };
    let TokenKind::Ident(last_lhs) = &tokens[rhs_of_lhs].kind else {
        return false;
    };

    // Either `actor.prop = variant` or `actor = variant` (`pub default`).
    if let Some(dot_idx) = prev_sig(tokens, rhs_of_lhs)
        && matches!(tokens[dot_idx].kind, TokenKind::Dot)
        && let Some(actor_idx) = prev_sig(tokens, dot_idx)
        && let TokenKind::Ident(actor_name) = &tokens[actor_idx].kind
        && let Some(actor_ty) = receiver_actor_type(actor_name, symbols)
    {
        return component_accepts_enum(
            actor_ty,
            Some(last_lhs),
            None,
            ident,
            symbols,
            imported_namespaces,
        ) || builtin_actor_accepts_enum(actor_ty, Some(last_lhs), None, ident, symbols);
    }

    let Some(actor_ty) = receiver_actor_type(last_lhs, symbols) else {
        return false;
    };
    symbols
        .components
        .get(actor_ty)
        .or_else(|| symbols.resolve_namespaced_component(actor_ty))
        .and_then(|c| c.default_prop.as_ref())
        .and_then(|p| p.ty.as_ref())
        .is_some_and(|ty| typing_has_enum(ty, ident))
}

fn enclosing_lbraces(tokens: &[Token], index: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut braces = 0i32;
    let mut i = index;
    while i > 0 {
        i -= 1;
        match &tokens[i].kind {
            TokenKind::RBrace => braces += 1,
            TokenKind::LBrace => {
                if braces > 0 {
                    braces -= 1;
                } else {
                    out.push(i);
                }
            },
            _ => {},
        }
    }
    out
}

fn def_header_before_lbrace(tokens: &[Token], lbrace: usize) -> Option<(bool, &str)> {
    let mut cursor = prev_sig(tokens, lbrace)?;
    // Skip optional `-> ReturnType` before `{` on `fn` declarations.
    let mut scan = cursor;
    let mut parens = 0i32;
    let mut angles = 0i32;
    while scan > 0 {
        match &tokens[scan].kind {
            TokenKind::RParen => {
                if parens == 0 && angles == 0 {
                    break;
                }
                parens += 1;
            },
            TokenKind::LParen => parens -= 1,
            TokenKind::Gt => angles += 1,
            TokenKind::Lt => angles = (angles - 1).max(0),
            TokenKind::ThinArrow if parens == 0 && angles == 0 => {
                cursor = prev_sig(tokens, scan)?;
                break;
            },
            TokenKind::LBrace | TokenKind::RBrace => break,
            _ => {},
        }
        scan -= 1;
    }
    if !matches!(tokens[cursor].kind, TokenKind::RParen) {
        return None;
    }
    // Walk back to matching `(`.
    let mut depth = 1i32;
    let mut i = cursor;
    while i > 0 {
        i -= 1;
        match &tokens[i].kind {
            TokenKind::RParen => depth += 1,
            TokenKind::LParen => {
                depth -= 1;
                if depth == 0 {
                    return match parse_callee_before_lparen(tokens, i)? {
                        CalleeRef::DefHeader { is_component, name } => Some((is_component, name)),
                        _ => None,
                    };
                }
            },
            _ => {},
        }
    }
    None
}

fn matches_enclosing_param_comparison(
    tokens: &[Token],
    index: usize,
    ident: &str,
    symbols: &SymbolTable,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
) -> bool {
    let is_match_pattern =
        next_sig(tokens, index).is_some_and(|n| matches!(tokens[n].kind, TokenKind::Arrow));
    let compared_ident = prev_sig(tokens, index)
        .and_then(|op| {
            matches!(tokens[op].kind, TokenKind::Eq | TokenKind::Neq)
                .then(|| prev_sig(tokens, op))
                .flatten()
        })
        .or_else(|| {
            let op = next_sig(tokens, index)?;
            matches!(tokens[op].kind, TokenKind::Eq | TokenKind::Neq)
                .then(|| next_sig(tokens, op))
                .flatten()
        })
        .and_then(|idx| match &tokens[idx].kind {
            TokenKind::Ident(name) => Some(name.as_str()),
            _ => None,
        });

    if !is_match_pattern && compared_ident.is_none() {
        return false;
    }

    for lbrace in enclosing_lbraces(tokens, index) {
        let Some((is_component, def_name)) = def_header_before_lbrace(tokens, lbrace) else {
            continue;
        };
        if is_component {
            if let Some(comp) = symbols.components.get(def_name)
                && comp.params.iter().any(|p| {
                    compared_ident.is_none_or(|other| p.name == other)
                        && p.param_type.as_ref().is_some_and(|ann| {
                            annotation_has_enum(ann, ident, symbols, imported_namespaces, None, 0)
                        })
                })
            {
                return true;
            }
        } else if let Some(func) = symbols.function_defs.get(def_name)
            && func.params.iter().any(|p| {
                compared_ident.is_none_or(|other| p.name == other)
                    && p.param_type.as_ref().is_some_and(|ann| {
                        annotation_has_enum(ann, ident, symbols, imported_namespaces, None, 0)
                    })
            })
        {
            return true;
        }
    }
    false
}
