//! AST serialization for [`crate::formatter`] and [`crate::to_source`].

mod expr;
mod stmt;

use crate::ast::*;

pub use expr::{format_expr, format_match_pat, op_precedence};
pub use stmt::{
    format_actor_like, format_component_def, format_inline_item, format_stmt_raw, format_stmts_raw,
};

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
    let mut s = format!("{}: {}", prop.name, format_expr(&prop.value));
    if let Some(comment) = &prop.trailing_comment {
        s.push_str(&format!("  //{}", comment));
    }
    s
}

/// Serialize a modifier to source text.
pub fn format_modifier(m: &Modifier) -> String {
    match &m.name {
        Some(name) => format!("{}: {}", name, format_expr(&m.value)),
        None => format_expr(&m.value),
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

/// Indent a multi-line string by `depth` levels of `indent_size` spaces.
pub fn indent(text: &str, depth: usize, indent_size: usize) -> String {
    let pad = " ".repeat(indent_size * depth);
    text.lines()
        .map(|line| format!("{}{}", pad, line))
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_modifiers(modifiers: &[Modifier], easing: Option<&crate::easing::Easing>) -> String {
    let mut parts = modifiers.iter().map(format_modifier).collect::<Vec<_>>();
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
