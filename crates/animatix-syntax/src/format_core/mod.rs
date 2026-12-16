//! AST serialization for [`crate::formatter`] and [`crate::to_source`].

mod expr;
mod stmt;
#[cfg(test)]
mod tests;

use crate::ast::*;

pub use expr::{format_expr, format_match_pat, op_precedence};
pub use stmt::{
    format_actor_like, format_component_def, format_inline_item, format_stmt_raw, format_stmts_raw,
};

use expr::format_expr_with_indent;

/// Format a slice of `TargetSegment`s as a source string.
/// Static segments are written as-is; Indexed segments are written as
/// `base[index_expr]` using the provided expression formatter.
pub fn format_target_segments(
    segments: &[TargetSegment],
    format_expr: fn(&Expr) -> String,
) -> String {
    segments
        .iter()
        .map(|s| match s {
            TargetSegment::Static(name) => name.clone(),
            TargetSegment::Indexed { base, index } => {
                format!("{}[{}]", base, format_expr(index))
            },
            TargetSegment::Wildcard { base } => format!("{}[*]", base),
            TargetSegment::Slice { base, start, end } => {
                format!("{}[{}..={}]", base, format_expr(start), format_expr(end))
            },
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// Serialize a property to source text.
pub fn format_property(prop: &Property) -> String {
    format_property_with_indent(prop, 2)
}

pub(super) fn format_property_with_indent(prop: &Property, indent_size: usize) -> String {
    let mut s = format!("{}: {}", prop.name, format_expr_with_indent(&prop.value, indent_size));
    if let Some(comment) = &prop.trailing_comment {
        s.push_str(&format!("  //{}", comment));
    }
    s
}

/// Serialize a modifier to source text.
pub fn format_modifier(m: &Modifier) -> String {
    format_modifier_with_indent(m, 2)
}

pub(super) fn format_modifier_with_indent(m: &Modifier, indent_size: usize) -> String {
    match &m.name {
        Some(name) => format!("{}: {}", name, format_expr_with_indent(&m.value, indent_size)),
        None => format_expr_with_indent(&m.value, indent_size),
    }
}

/// Serialize a time value to source text.
pub fn format_time(t: &Time) -> String {
    match t {
        Time::Seconds(s) => format!("{s}s"),
        Time::Milliseconds(ms) => format!("{}ms", ms),
        Time::Beats(b) => format!("{b}b"),
        Time::Expression(expr) => format!("({})", format_expr(expr)),
        Time::SpeechMarker {
            track,
            marker,
            offset_ms,
        } => {
            if *offset_ms > 0 {
                format!("{track}@{marker} + {}ms", offset_ms)
            } else if *offset_ms < 0 {
                format!("{track}@{marker} - {}ms", -offset_ms)
            } else {
                format!("{track}@{marker}")
            }
        },
        Time::SpeechWord {
            track,
            word,
            occurrence,
            offset_ms,
        } => {
            let occ_str = if *occurrence > 1 {
                format!(", {occurrence}")
            } else {
                String::new()
            };
            if *offset_ms > 0 {
                format!("{track}[\"{word}\"{occ_str}] + {}ms", offset_ms)
            } else if *offset_ms < 0 {
                format!("{track}[\"{word}\"{occ_str}] - {}ms", -offset_ms)
            } else {
                format!("{track}[\"{word}\"{occ_str}]")
            }
        },
    }
}

/// Serialize a parameter definition to source text.
pub fn format_param_def(p: &ParamDef) -> String {
    match (&p.param_type, &p.default) {
        (Some(ty), Some(expr)) => format!("{}: {} = {}", p.name, ty, format_expr(expr)),
        (Some(ty), None) => format!("{}: {}", p.name, ty),
        (None, Some(expr)) => format!("{}: {}", p.name, format_expr(expr)),
        (None, None) => p.name.clone(),
    }
}

/// Serialize a transition to source text.
pub fn format_transition(t: &Transition) -> String {
    let mut parts = vec![t.id.clone()];
    if t.duration_ms > 0 {
        parts.push(format!("{}ms", t.duration_ms));
    }
    if t.easing != crate::easing::Easing::Linear {
        parts.push(format!("ease: {}", crate::easing::easing_source_form(t.easing)));
    }
    parts.join(", ")
}

/// Indent a multi-line string by `depth` levels of `indent_size` spaces,
/// leaving blank lines empty.
pub fn indent(text: &str, depth: usize, indent_size: usize) -> String {
    let pad = " ".repeat(indent_size * depth);
    text.lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{pad}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Indent every line after the first by `depth` levels of `indent_size` spaces,
/// leaving blank lines empty.
pub(super) fn indent_continuation(text: &str, depth: usize, indent_size: usize) -> String {
    if depth == 0 || indent_size == 0 || !text.contains('\n') {
        return text.to_string();
    }
    let pad = " ".repeat(indent_size * depth);
    let mut lines = text.lines();
    let Some(first) = lines.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(text.len() + pad.len() * 4);
    out.push_str(first);
    for line in lines {
        out.push('\n');
        if !line.is_empty() {
            out.push_str(&pad);
            out.push_str(line);
        }
    }
    out
}

pub(super) fn format_modifiers(
    modifiers: &[Modifier],
    easing: Option<&crate::easing::Easing>,
    indent_size: usize,
) -> String {
    let mut parts = modifiers
        .iter()
        .map(|m| format_modifier_with_indent(m, indent_size))
        .collect::<Vec<_>>();
    // The parser lifts an assignment's `ease:` out of the modifier list.
    if let Some(easing) = easing {
        parts.push(format!("ease: {}", crate::easing::easing_source_form(*easing)));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" [{}]", parts.join(", "))
    }
}
