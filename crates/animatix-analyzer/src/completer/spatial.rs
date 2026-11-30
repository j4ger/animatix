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
}

fn ident(token: &Token) -> Option<&str> {
    match &token.kind {
        TokenKind::Ident(s) => Some(s),
        _ => None,
    }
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
            TokenKind::Ident(ty) if symbols.types.contains(ty) => {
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

pub(crate) struct CursorSpace<'a> {
    pub domain: Option<Domain>,
    pub owner: Option<&'a str>,
    pub slot: Slot,
    pub target: Option<(&'a str, Option<Domain>)>,
}

impl<'a> CursorSpace<'a> {
    pub fn at(
        tokens: &'a [Token],
        byte: usize,
        symbols: &SymbolTable,
        receiver: Option<&str>,
    ) -> Self {
        let mut scopes = vec![Scope {
            domain: Some(Domain::Canvas),
            slot: Slot::root(Some(Domain::Canvas)),
            owner: None,
            label: None,
        }];
        let mut target = None;
        let mut exact_target = None;
        let mut ambiguous = false;
        let mut scene = None;
        for (i, t) in tokens.iter().enumerate().take_while(|(_, t)| t.span.end <= byte) {
            let current = scopes.last().expect("canvas scope");
            if let (Some(wanted), Some(label)) = (receiver, ident(t))
                && wanted.rsplit('.').next() == Some(label)
                && let [colon, ty, ..] = &tokens[i + 1..]
                && colon.kind == TokenKind::Colon
                && let Some(ty) = ident(ty)
                && symbols.types.contains(ty)
            {
                let qualified = scopes
                    .iter()
                    .filter_map(|s| s.label)
                    .chain(Some(label))
                    .collect::<Vec<_>>()
                    .join(".");
                if qualified == wanted {
                    exact_target = Some((ty, current.domain));
                } else if qualified.strip_suffix(wanted).is_some_and(|prefix| prefix.ends_with('.'))
                {
                    let info = (ty, current.domain);
                    if target.is_some_and(|existing| existing != info) {
                        ambiguous = true;
                    }
                    target = Some(info);
                }
            }
            match t.kind {
                TokenKind::LBrace => {
                    let (owner, label) = before_body(tokens, i, symbols);
                    let face = current.owner.map(role_for_type).and_then(|role| {
                        let owner = owner?;
                        role.face_slots()
                            .iter()
                            .find(|&&face| face == owner)
                            .filter(|_| i >= 2 && tokens[i - 2].kind == TokenKind::At)
                            .map(|&face| (role, face))
                    });
                    let domain = match owner {
                        Some("fn" | "component") => None,
                        Some("scene") => {
                            target = None;
                            exact_target = None;
                            ambiguous = false;
                            scene = Some(scopes.len());
                            Some(Domain::Canvas)
                        },
                        _ if face.is_some() => Some(Domain::Surface),
                        _ => {
                            owner.and_then(|ty| role_for_type(ty).child_domain()).or(current.domain)
                        },
                    };
                    let slot =
                        if face.is_some() || matches!(owner, Some("fn" | "component" | "scene")) {
                            Slot::root(domain)
                        } else {
                            Slot {
                                owner: owner.map(role_for_type),
                                domain: current.domain,
                                name: Some(SlotName::Default),
                                occupied: false,
                                effects: owner
                                    .and_then(|ty| symbols.caps_of(ty))
                                    .map(|caps| caps.is_effect_scope()),
                            }
                        };
                    scopes.push(Scope {
                        domain,
                        slot,
                        owner,
                        label,
                    });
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
        let current = scopes.last().expect("canvas scope");
        Self {
            domain: current.domain,
            owner: current.owner,
            slot: current.slot,
            target: exact_target.or_else(|| target.filter(|_| !ambiguous)),
        }
    }
}

pub(super) fn face_slots(owner: SpatialRole, tokens: &[Token], byte: usize) -> Vec<CompletionItem> {
    let (kind, region) = if owner == SpatialRole::Cylinder {
        ("Cylinder cap", "cap")
    } else {
        ("Box3D face", "face")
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

pub(super) fn inside_always(tokens: &[Token], byte: usize) -> bool {
    let end = tokens.partition_point(|token| token.span.end <= byte);
    let mut depth = 0;
    for (i, token) in tokens[..end].iter().enumerate().rev() {
        match token.kind {
            TokenKind::RBrace => depth += 1,
            TokenKind::LBrace if depth > 0 => depth -= 1,
            TokenKind::LBrace
                if i > 0
                    && matches!(&tokens[i - 1].kind,
                TokenKind::Keyword(name) if name == "always") =>
            {
                return true;
            },
            _ => {},
        }
    }
    false
}
