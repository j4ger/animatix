//! Content-aware token alignment between original `.amx` source and formatted output.
//!
//! `format_core` lowers several surface shorthands (`#rrggbb`, string
//! interpolation, static indexed targets, easing aliases, text/math shorthands,
//! bracket lists) into canonical AST forms whose token counts differ from the
//! original source. Aligning by token content and recognizing compound lowering
//! spans keeps both multiline break preservation and comment reinsertion
//! anchored without drifting.

use crate::token::{Token, TokenKind};

/// Half-open index range `start..end` in the formatted code-token stream
/// corresponding to a source code token (invariant: `start < end`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AlignedSpan {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

const RESYNC_WINDOW: usize = 32;
const FALLBACK_WINDOW: usize = 8;

/// Map each source code token to its aligned span in `formatted`.
pub(crate) fn align_code_tokens(
    source: &[&Token],
    formatted: &[&Token],
) -> Vec<Option<AlignedSpan>> {
    let mut mapping = vec![None; source.len()];
    let mut si = 0usize;
    let mut fi = 0usize;

    while si < source.len() && fi < formatted.len() {
        if tokens_match_exact(source[si], formatted[fi]) {
            mapping[si] = Some(AlignedSpan {
                start: fi,
                end: fi + 1,
            });
            si += 1;
            fi += 1;
            continue;
        }

        if let Some((src_len, fmt_len)) = match_compound_lowering(source, si, formatted, fi) {
            let span = AlignedSpan {
                start: fi,
                end: fi + fmt_len,
            };
            for slot in &mut mapping[si..si + src_len] {
                *slot = Some(span);
            }
            si += src_len;
            fi += fmt_len;
            continue;
        }

        if is_bracket_brace_pair(source[si], formatted[fi]) {
            mapping[si] = Some(AlignedSpan {
                start: fi,
                end: fi + 1,
            });
            si += 1;
            fi += 1;
            continue;
        }

        // Trailing commas before closing delimiters are dropped by `format_core`.
        // Skip them directly so consecutive closing braces stay aligned 1-to-1.
        if matches!(source[si].kind, TokenKind::Comma)
            && source.get(si + 1).is_some_and(|next| {
                matches!(next.kind, TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket)
                    && tokens_match_exact(next, formatted[fi])
            })
        {
            si += 1;
            continue;
        }

        if let Some((ds, df)) = find_resync(source, si, formatted, fi) {
            si += ds;
            fi += df;
        } else {
            si += 1;
            fi += 1;
        }
    }

    mapping
}

fn find_resync(
    source: &[&Token],
    si: usize,
    formatted: &[&Token],
    fi: usize,
) -> Option<(usize, usize)> {
    // Pass 1: prefer a 2-token anchor (or end-of-stream 1-token anchor) within
    // the wider window so reordered modifiers or inserted tokens never latch
    // onto an unrelated comma or parenthesis.
    if let Some(pair) = search_window(source, si, formatted, fi, RESYNC_WINDOW, true) {
        return Some(pair);
    }
    // Pass 2: allow a single exact content match within a tighter window.
    search_window(source, si, formatted, fi, FALLBACK_WINDOW, false)
}

fn search_window(
    source: &[&Token],
    si: usize,
    formatted: &[&Token],
    fi: usize,
    max_skip: usize,
    require_two: bool,
) -> Option<(usize, usize)> {
    let max_ds = max_skip.min(source.len().saturating_sub(si + 1));
    let max_df = max_skip.min(formatted.len().saturating_sub(fi + 1));

    let mut best: Option<(usize, usize, usize)> = None;
    for ds in 0..=max_ds {
        for df in 0..=max_df {
            if ds == 0 && df == 0 {
                continue;
            }
            let cost = ds + df;
            if best.is_some_and(|(best_cost, _, _)| cost > best_cost) {
                continue;
            }
            let s_idx = si + ds;
            let f_idx = fi + df;
            let Some((s_step, f_step)) = single_step_match(source, s_idx, formatted, f_idx) else {
                continue;
            };
            if require_two {
                let s_next = s_idx + s_step;
                let f_next = f_idx + f_step;
                let at_end = s_next >= source.len() && f_next >= formatted.len();
                let second_matches = s_next < source.len()
                    && f_next < formatted.len()
                    && single_step_match(source, s_next, formatted, f_next).is_some();
                if !at_end && !second_matches {
                    continue;
                }
            }
            let better = match best {
                None => true,
                Some((best_cost, best_ds, best_df)) => {
                    cost < best_cost
                        || (cost == best_cost
                            && (ds == 0 || df == 0)
                            && !(best_ds == 0 || best_df == 0))
                        || (cost == best_cost && ds < best_ds)
                },
            };
            if better {
                best = Some((cost, ds, df));
            }
        }
    }
    best.map(|(_, ds, df)| (ds, df))
}

fn single_step_match(
    source: &[&Token],
    si: usize,
    formatted: &[&Token],
    fi: usize,
) -> Option<(usize, usize)> {
    if tokens_match_exact(source[si], formatted[fi]) {
        return Some((1, 1));
    }
    if let Some(pair) = match_compound_lowering(source, si, formatted, fi) {
        return Some(pair);
    }
    if is_bracket_brace_pair(source[si], formatted[fi]) {
        return Some((1, 1));
    }
    None
}

/// Content-aware token equality that tolerates representation normalization
/// (`1.0` vs `1`, `500ms` vs `0.5s`, raw vs quoted strings with identical text).
fn tokens_match_exact(left: &Token, right: &Token) -> bool {
    match (&left.kind, &right.kind) {
        (TokenKind::Keyword(a), TokenKind::Keyword(b)) => a == b,
        (TokenKind::Ident(a), TokenKind::Ident(b)) => a == b,
        (TokenKind::Number(a), TokenKind::Number(b))
        | (TokenKind::Percent(a), TokenKind::Percent(b))
        | (TokenKind::Angle(a), TokenKind::Angle(b))
        | (TokenKind::BeatTime { value: a }, TokenKind::BeatTime { value: b }) => approx_eq(*a, *b),
        (TokenKind::Time { value: a, ms: ma }, TokenKind::Time { value: b, ms: mb }) => {
            let sa = if *ma { *a / 1000.0 } else { *a };
            let sb = if *mb { *b / 1000.0 } else { *b };
            approx_eq(sa, sb)
        },
        (TokenKind::Str(a) | TokenKind::RawStr(a), TokenKind::Str(b) | TokenKind::RawStr(b)) => {
            a == b
        },
        (TokenKind::Bool(a), TokenKind::Bool(b)) => a == b,
        (TokenKind::HexColor(a), TokenKind::HexColor(b)) => {
            fn strip_opaque(s: &str) -> &str {
                if s.len() == 8 && s[6..].eq_ignore_ascii_case("ff") {
                    &s[..6]
                } else {
                    s
                }
            }
            strip_opaque(a).eq_ignore_ascii_case(strip_opaque(b))
        },
        (TokenKind::Math(a), TokenKind::Math(b)) => a == b,
        _ => left.kind == right.kind,
    }
}

fn approx_eq(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn is_bracket_brace_pair(left: &Token, right: &Token) -> bool {
    matches!(
        (&left.kind, &right.kind),
        (TokenKind::LBracket, TokenKind::LBrace) | (TokenKind::RBracket, TokenKind::RBrace)
    )
}

/// Recognize AST-lowering expansions/contractions where `src_len` source tokens
/// correspond to `fmt_len` formatted tokens.
fn match_compound_lowering(
    source: &[&Token],
    si: usize,
    formatted: &[&Token],
    fi: usize,
) -> Option<(usize, usize)> {
    // 1. `hex_color("rrggbb")` -> `#rrggbb`
    if is_hex_color_call(&source[si..]) && matches!(formatted[fi].kind, TokenKind::HexColor(_)) {
        return Some((4, 1));
    }

    // 2. String interpolation `"..."` -> `format(...)`
    if matches!(source[si].kind, TokenKind::Str(_))
        && let Some(fmt_len) = match_format_call(&formatted[fi..])
    {
        return Some((1, fmt_len));
    }

    // 3. Static indexed target `base[0]` -> `base__0`
    if let Some(pair) = match_static_indexed_target(&source[si..], formatted[fi]) {
        return Some(pair);
    }

    // 4. Text actor shorthand `label: "Hello"` -> `label: Text, text: "Hello"` / `format(...)`
    if matches!(source[si].kind, TokenKind::Str(_) | TokenKind::RawStr(_))
        && let Some(fmt_len) = match_text_shorthand(&formatted[fi..])
    {
        return Some((1, fmt_len));
    }

    // 5. Math shorthand `$$...$$` -> `Math, text: "..."` or `"..."`
    if matches!(source[si].kind, TokenKind::Math(_)) {
        if let Some(fmt_len) = match_math_actor_shorthand(&formatted[fi..]) {
            return Some((1, fmt_len));
        }
        if matches!(formatted[fi].kind, TokenKind::Str(_) | TokenKind::RawStr(_)) {
            return Some((1, 1));
        }
    }

    // 6. Easing shorthands (`in` -> `ease_in`, `spring` -> `spring(0.7, 15)`, `spring(0.7)` -> `spring(0.7, 15)`)
    if let Some(pair) = match_easing_shorthand(&source[si..], &formatted[fi..]) {
        return Some(pair);
    }

    None
}

fn is_hex_color_call(tokens: &[&Token]) -> bool {
    matches!(
        tokens,
        [t0, t1, t2, t3, ..]
            if matches!(&t0.kind, TokenKind::Keyword(kw) if kw == "hex_color")
                && matches!(t1.kind, TokenKind::LParen)
                && matches!(t2.kind, TokenKind::Str(_))
                && matches!(t3.kind, TokenKind::RParen)
    )
}

fn match_format_call(tokens: &[&Token]) -> Option<usize> {
    if !matches!(tokens.first().map(|t| &t.kind), Some(TokenKind::Ident(name)) if name == "format")
    {
        return None;
    }
    match_paren_call(tokens)
}

fn match_paren_call(tokens: &[&Token]) -> Option<usize> {
    if !matches!(tokens.get(1).map(|t| &t.kind), Some(TokenKind::LParen)) {
        return None;
    }
    let mut depth = 0usize;
    for (idx, token) in tokens.iter().enumerate().skip(1) {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx + 1);
                }
            },
            _ => {},
        }
    }
    None
}

fn match_static_indexed_target(source: &[&Token], formatted: &Token) -> Option<(usize, usize)> {
    let [t0, t1, t2, t3, ..] = source else {
        return None;
    };
    let TokenKind::Ident(base) = &t0.kind else {
        return None;
    };
    if !matches!(t1.kind, TokenKind::LBracket) || !matches!(t3.kind, TokenKind::RBracket) {
        return None;
    }
    let TokenKind::Number(n) = t2.kind else {
        return None;
    };
    if n.trunc() != n || n < 0.0 {
        return None;
    }
    let TokenKind::Ident(combined) = &formatted.kind else {
        return None;
    };
    if *combined == format!("{base}__{}", n as usize) {
        Some((4, 1))
    } else {
        None
    }
}

fn match_text_shorthand(formatted: &[&Token]) -> Option<usize> {
    let [t0, t1, t2, t3, ..] = formatted else {
        return None;
    };
    let is_prefix = matches!(
        &t0.kind,
        TokenKind::Ident(ty)
            if animatix_core::builtins::caps_for_type(ty)
                .is_some_and(|c| c.text == Some(animatix_core::caps::TextKind::Text))
    ) && matches!(t1.kind, TokenKind::Comma)
        && matches!(&t2.kind, TokenKind::Ident(prop) if prop == "text")
        && matches!(t3.kind, TokenKind::Colon);
    if !is_prefix {
        return None;
    }
    if let Some(fmt_len) = match_format_call(&formatted[4..]) {
        return Some(4 + fmt_len);
    }
    if matches!(
        formatted.get(4).map(|t| &t.kind),
        Some(TokenKind::Str(_) | TokenKind::RawStr(_))
    ) {
        return Some(5);
    }
    None
}

fn match_math_actor_shorthand(formatted: &[&Token]) -> Option<usize> {
    let [t0, t1, t2, t3, t4, ..] = formatted else {
        return None;
    };
    if matches!(
        &t0.kind,
        TokenKind::Ident(ty)
            if animatix_core::builtins::caps_for_type(ty)
                .is_some_and(|c| c.text == Some(animatix_core::caps::TextKind::Math))
    ) && matches!(t1.kind, TokenKind::Comma)
        && matches!(&t2.kind, TokenKind::Ident(prop) if prop == "text")
        && matches!(t3.kind, TokenKind::Colon)
        && matches!(t4.kind, TokenKind::Str(_) | TokenKind::RawStr(_))
    {
        Some(5)
    } else {
        None
    }
}

fn word_of(token: &Token) -> Option<&str> {
    match &token.kind {
        TokenKind::Ident(s) | TokenKind::Keyword(s) => Some(s.as_str()),
        _ => None,
    }
}

fn match_easing_shorthand(source: &[&Token], formatted: &[&Token]) -> Option<(usize, usize)> {
    let src_word = word_of(source[0])?;
    let fmt_word = word_of(formatted[0])?;
    let src_is_easing = crate::easing::parse_easing_name(src_word).is_some()
        || matches!(src_word, crate::easing::EASING_SPRING_V0 | crate::easing::EASING_CUBIC_BEZIER);
    let fmt_is_easing = crate::easing::parse_easing_name(fmt_word).is_some()
        || matches!(fmt_word, crate::easing::EASING_SPRING_V0 | crate::easing::EASING_CUBIC_BEZIER);
    if !src_is_easing || !fmt_is_easing {
        return None;
    }

    let src_call = match_paren_call(source);
    let fmt_call = match_paren_call(formatted);
    match (src_call, fmt_call) {
        (Some(s_len), Some(f_len)) => Some((s_len, f_len)),
        (None, Some(f_len)) => Some((1, f_len)),
        (None, None) => Some((1, 1)),
        (Some(_), None) => None,
    }
}
