//! Read the enclosing actor bodies from the token prefix. Completion runs while
//! the declaration under the cursor may still be syntactically incomplete.
use super::*;
use animatix_core::actor_query::{Slot, SlotName};
use animatix_core::spatial::{Domain, SpatialRole, role_for_type};

#[derive(Clone)]
struct Scope<'a> {
    domain: Option<Domain>,
    slot: Slot,
    owner: Option<&'a str>,
    label: Option<&'a str>,
    is_always: bool,
}

fn ident(token: &Token) -> Option<&str> {
    match &token.kind {
        TokenKind::Ident(s) => Some(s),
        _ => None,
    }
}

fn declared_type_after_colon<'a>(
    tokens: &'a [Token],
    source: Option<&'a str>,
    colon_idx: usize,
    symbols: &SymbolTable,
) -> Option<&'a str> {
    if tokens.get(colon_idx)?.kind != TokenKind::Colon {
        return None;
    }
    let first = tokens.get(colon_idx + 1)?;
    let first_ident = ident(first)?;
    let mut last_idx = colon_idx + 1;
    while let Some([sep, next]) = tokens.get(last_idx + 1..last_idx + 3) {
        if sep.kind == TokenKind::ColonColon && ident(next).is_some() {
            last_idx += 2;
        } else {
            break;
        }
    }
    if last_idx == colon_idx + 1 {
        return symbols.has_actor_or_component_type(first_ident).then_some(first_ident);
    }
    let src = source?;
    let last = &tokens[last_idx];
    let raw = src.get(first.span.start..last.span.end)?;
    (!raw.chars().any(char::is_whitespace) && symbols.has_actor_or_component_type(raw))
        .then_some(raw)
}

fn before_body<'a>(
    tokens: &'a [Token],
    open: usize,
    symbols: &SymbolTable,
) -> (Option<&'a str>, Option<&'a str>) {
    let header = &tokens[..open];
    // A face name can also be an actor label elsewhere in the file.
    if let [.., at, name] = header
        && at.kind == TokenKind::At
    {
        return (ident(name), None);
    }
    for (i, t) in header.iter().enumerate().rev() {
        match &t.kind {
            TokenKind::LBrace | TokenKind::RBrace | TokenKind::Hash => break,
            TokenKind::Keyword(k) if matches!(k.as_str(), "component" | "fn" | "scene") => {
                return (Some(k), None);
            },
            TokenKind::Ident(ty) if symbols.has_actor_or_component_type(ty) => {
                if let [.., name, colon] = &header[..i]
                    && colon.kind == TokenKind::Colon
                {
                    return (Some(ty), ident(name));
                }
                // Anonymous child actors can introduce their own space.
                if i == 0 || matches!(header[i - 1].kind, TokenKind::LBrace | TokenKind::RBrace) {
                    return (Some(ty), None);
                }
            },
            _ => {},
        }
    }
    (None, None)
}

fn root_scope<'a>() -> Scope<'a> {
    Scope {
        domain: Some(Domain::Canvas),
        slot: Slot::root(Some(Domain::Canvas)),
        owner: None,
        label: None,
        is_always: false,
    }
}

fn push_brace_scope<'a>(
    tokens: &'a [Token],
    open: usize,
    symbols: &SymbolTable,
    current: &Scope<'a>,
) -> (Scope<'a>, bool) {
    let (owner, label) = before_body(tokens, open, symbols);
    let is_named_slot_at = open >= 2 && tokens[open - 2].kind == TokenKind::At;
    let content_slot = if is_named_slot_at {
        owner.zip(current.owner).and_then(|(slot_name, owner_ty)| {
            animatix_core::builtins::named_content_slots_for_type(owner_ty)
                .contains(&slot_name)
                .then_some(slot_name)
        })
    } else {
        None
    };
    let is_mask_clip = content_slot == Some("clip");
    let is_label_slot = content_slot == Some("label");
    let face = current.owner.map(role_for_type).and_then(|role| {
        let owner = owner?;
        role.face_slots()
            .iter()
            .find(|&&face| face == owner)
            .filter(|_| is_named_slot_at)
            .map(|&face| (role, face))
    });
    let is_scene = owner == Some("scene");
    let domain = match owner {
        Some("fn" | "component") => None,
        Some("scene") => Some(Domain::Canvas),
        _ if face.is_some() => Some(Domain::Surface),
        _ if is_mask_clip || is_label_slot => current.domain,
        _ => owner.and_then(|ty| role_for_type(ty).child_domain()).or(current.domain),
    };
    let slot = if face.is_some() || matches!(owner, Some("fn" | "component" | "scene")) {
        Slot::root(domain)
    } else if is_mask_clip {
        Slot {
            owner: current.owner.map(role_for_type),
            child_processing: Some(animatix_core::caps::ChildProcessingKind::Mask),
            domain: current.domain,
            name: Some(SlotName::Clip),
            occupied: false,
            effects: Some(false),
        }
    } else if is_label_slot {
        Slot {
            owner: current.owner.map(role_for_type),
            child_processing: None,
            domain: current.domain,
            name: Some(SlotName::Label),
            occupied: false,
            effects: Some(false),
        }
    } else {
        let caps = owner.and_then(|ty| symbols.caps_of(ty));
        Slot {
            owner: owner.map(role_for_type),
            child_processing: caps.map(|caps| caps.child_processing),
            domain: current.domain,
            name: Some(SlotName::Default),
            occupied: false,
            effects: caps.map(|caps| caps.is_effect_scope()),
        }
    };
    let is_always =
        open > 0 && matches!(&tokens[open - 1].kind, TokenKind::Keyword(k) if k == "always");
    (
        Scope {
            domain,
            slot,
            owner,
            label,
            is_always,
        },
        is_scene,
    )
}

/// Replay only the enclosing open `{` indices (passed in innermost-to-outermost
/// order) to reconstruct the active [`Scope`] chain.
fn scopes_from_open_braces<'a>(
    tokens: &'a [Token],
    open_braces_rev: &[usize],
    symbols: &SymbolTable,
) -> Vec<Scope<'a>> {
    let mut scopes = Vec::with_capacity(open_braces_rev.len() + 1);
    scopes.push(root_scope());
    for &open in open_braces_rev.iter().rev() {
        let Some(current) = scopes.last() else {
            break;
        };
        let (next, _) = push_brace_scope(tokens, open, symbols, current);
        scopes.push(next);
    }
    scopes
}

/// Collect enclosing open `{` indices before `limit` (innermost-to-outermost) by
/// walking backwards and skipping closed `{ ... }` blocks.
fn enclosing_open_braces(tokens: &[Token], limit: usize) -> Vec<usize> {
    let mut depth = 0usize;
    let mut open_braces = Vec::new();
    for (i, token) in tokens[..limit].iter().enumerate().rev() {
        match token.kind {
            TokenKind::RBrace => depth += 1,
            TokenKind::LBrace if depth > 0 => depth -= 1,
            TokenKind::LBrace => open_braces.push(i),
            _ => {},
        }
    }
    open_braces
}

/// Match `wanted` against `scopes`'s labels followed by `label` without
/// allocating a `Vec<&str>` or joined `String` when possible.
fn match_qualified_target(scopes: &[Scope<'_>], label: &str, wanted: &str) -> (bool, bool) {
    let mut total_len = label.len();
    for s in scopes {
        if let Some(l) = s.label {
            total_len += l.len() + 1;
        }
    }
    if total_len < wanted.len() {
        return (false, false);
    }
    let mut qualified = String::with_capacity(total_len);
    for s in scopes {
        if let Some(l) = s.label {
            qualified.push_str(l);
            qualified.push('.');
        }
    }
    qualified.push_str(label);
    if qualified == wanted {
        (true, false)
    } else if qualified.strip_suffix(wanted).is_some_and(|prefix| prefix.ends_with('.')) {
        (false, true)
    } else {
        (false, false)
    }
}

pub(crate) struct CursorSpace<'a> {
    pub domain: Option<Domain>,
    pub owner: Option<&'a str>,
    pub slot: Slot,
    pub target: Option<(&'a str, Option<Domain>)>,
    pub inside_always: bool,
}

impl<'a> CursorSpace<'a> {
    pub fn at(
        tokens: &'a [Token],
        byte: usize,
        symbols: &SymbolTable,
        receiver: Option<&str>,
    ) -> Self {
        Self::at_with_source(tokens, None, byte, symbols, receiver)
    }

    pub fn at_with_source(
        tokens: &'a [Token],
        source: Option<&'a str>,
        byte: usize,
        symbols: &SymbolTable,
        receiver: Option<&str>,
    ) -> Self {
        let end = tokens.partition_point(|t| t.span.end <= byte);
        let prefix = &tokens[..end];
        let wanted_leaf = receiver.and_then(|wanted| wanted.rsplit('.').next());

        let mut depth = 0usize;
        let mut open_braces = Vec::new();
        let mut inside_always = false;
        let mut target: Option<(&'a str, Option<Domain>)> = None;
        let mut exact_target: Option<(&'a str, Option<Domain>)> = None;
        let mut ambiguous = false;

        for (i, token) in prefix.iter().enumerate().rev() {
            match &token.kind {
                TokenKind::Keyword(k) if k == "scene" => {
                    // `scene { ... }` blocks reset receiver visibility on entry/exit;
                    // fall back to the forward walk when any scene keyword exists.
                    return Self::at_forward(tokens, source, end, symbols, receiver);
                },
                TokenKind::RBrace => depth += 1,
                TokenKind::LBrace if depth > 0 => depth -= 1,
                TokenKind::LBrace => {
                    if i > 0
                        && matches!(&prefix[i - 1].kind, TokenKind::Keyword(k) if k == "always")
                    {
                        inside_always = true;
                    }
                    open_braces.push(i);
                },
                TokenKind::Ident(label)
                    if wanted_leaf == Some(label.as_str())
                        && exact_target.is_none()
                        && let Some(ty) =
                            declared_type_after_colon(tokens, source, i + 1, symbols) =>
                {
                    let decl_braces = enclosing_open_braces(tokens, i);
                    let decl_scopes = scopes_from_open_braces(tokens, &decl_braces, symbols);
                    let Some(decl_domain) = decl_scopes.last().map(|s| s.domain) else {
                        continue;
                    };
                    let Some(wanted) = receiver else {
                        continue;
                    };
                    let (is_exact, is_suffix) = match_qualified_target(&decl_scopes, label, wanted);
                    if is_exact {
                        exact_target = Some((ty, decl_domain));
                    } else if is_suffix {
                        let info = (ty, decl_domain);
                        if target.is_some_and(|existing| existing != info) {
                            ambiguous = true;
                        }
                        target = Some(info);
                    }
                },
                _ => {},
            }
        }

        let scopes = scopes_from_open_braces(tokens, &open_braces, symbols);
        let fallback = root_scope();
        let current = scopes.last().unwrap_or(&fallback);
        Self {
            domain: current.domain,
            owner: current.owner,
            slot: current.slot,
            target: exact_target.or_else(|| target.filter(|_| !ambiguous)),
            inside_always,
        }
    }

    fn at_forward(
        tokens: &'a [Token],
        source: Option<&'a str>,
        end: usize,
        symbols: &SymbolTable,
        receiver: Option<&str>,
    ) -> Self {
        let mut scopes = vec![root_scope()];
        let mut target = None;
        let mut exact_target = None;
        let mut ambiguous = false;
        let mut scene = None;
        let wanted_leaf = receiver.and_then(|wanted| wanted.rsplit('.').next());

        for (i, t) in tokens[..end].iter().enumerate() {
            let Some(current) = scopes.last() else {
                break;
            };
            if let (Some(wanted), Some(label)) = (receiver, ident(t))
                && wanted_leaf == Some(label)
                && let Some(ty) = declared_type_after_colon(tokens, source, i + 1, symbols)
            {
                let (is_exact, is_suffix) = match_qualified_target(&scopes, label, wanted);
                if is_exact {
                    exact_target = Some((ty, current.domain));
                } else if is_suffix {
                    let info = (ty, current.domain);
                    if target.is_some_and(|existing| existing != info) {
                        ambiguous = true;
                    }
                    target = Some(info);
                }
            }
            match t.kind {
                TokenKind::LBrace => {
                    let (next, is_scene) = push_brace_scope(tokens, i, symbols, current);
                    if is_scene {
                        target = None;
                        exact_target = None;
                        ambiguous = false;
                        scene = Some(scopes.len());
                    }
                    scopes.push(next);
                },
                TokenKind::RBrace if scopes.len() > 1 => {
                    scopes.pop();
                    if scene == Some(scopes.len()) {
                        scene = None;
                        target = None;
                        exact_target = None;
                        ambiguous = false;
                    }
                },
                _ => {},
            }
        }
        let fallback = root_scope();
        let current = scopes.last().unwrap_or(&fallback);
        let inside_always = scopes.iter().any(|s| s.is_always);
        Self {
            domain: current.domain,
            owner: current.owner,
            slot: current.slot,
            target: exact_target.or_else(|| target.filter(|_| !ambiguous)),
            inside_always,
        }
    }
}

pub(super) fn face_slots(
    owner: SpatialRole,
    owner_ty: Option<&str>,
    tokens: &[Token],
    byte: usize,
) -> Vec<CompletionItem> {
    let (kind, region) = match owner {
        SpatialRole::Cylinder => ("Cylinder cap", "cap"),
        SpatialRole::Extrude => ("Extrude cap", "cap"),
        _ => ("Box3D face", "face"),
    };
    let end = tokens.partition_point(|token| token.span.end <= byte);
    let mut depth = 0;
    let mut occupied = Vec::new();
    for (index, token) in tokens[..end].iter().enumerate().rev() {
        match token.kind {
            TokenKind::RBrace => depth += 1,
            TokenKind::LBrace if depth > 0 => depth -= 1,
            TokenKind::LBrace => break,
            TokenKind::At if depth == 0 => {
                if let Some([name, brace]) = tokens[..end].get(index + 1..index + 3)
                    && brace.kind == TokenKind::LBrace
                    && let Some(name) = ident(name)
                {
                    occupied.push(name);
                }
            },
            _ => {},
        }
    }
    let named_slots = owner_ty
        .map(animatix_core::builtins::named_content_slots_for_type)
        .unwrap_or(&[]);
    if !named_slots.is_empty() {
        return named_slots
            .iter()
            .copied()
            .filter(|slot| !occupied.contains(slot))
            .map(|slot| {
                let (detail, doc) = match slot {
                    "clip" => ("Mask clip", "2D shape(s) defining the mask clipping region."),
                    "label" => (
                        "Rich annotation label",
                        "2D actor subtree positioned at the computed label anchor.",
                    ),
                    _ => ("Named slot", "Content for this named slot."),
                };
                CompletionItem {
                    label: slot.to_owned(),
                    kind: CompletionKind::Snippet,
                    detail: Some(detail.into()),
                    detail_message: None,
                    documentation: Some(doc.into()),
                    insert_text: Some(format!("{slot} {{\n  ${{1}}\n}}")),
                }
            })
            .collect();
    }
    owner
        .face_slots()
        .iter()
        .copied()
        .filter(|face| !occupied.contains(face))
        .map(|face| CompletionItem {
            label: face.to_owned(),
            kind: CompletionKind::Snippet,
            detail: Some(kind.into()),
            detail_message: None,
            documentation: Some(format!("2D artwork centered on this {region}.")),
            insert_text: Some(format!("{face} {{\n  ${{1}}\n}}")),
        })
        .collect()
}
