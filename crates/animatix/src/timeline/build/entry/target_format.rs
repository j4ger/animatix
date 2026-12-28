//! Source-like rendering of assignment targets for diagnostics.
//!
//! The engine only needs enough of the surface syntax to describe a target in
//! a warning (`sw_a`, `bars[2]`, `group[*]`). Keeping this local avoids pulling
//! the full formatter into the Wasm build.

use crate::ast::{Expr, TargetSegment};

/// Render target segments as they were authored for a diagnostic message.
pub(super) fn format_target_segments(segments: &[TargetSegment]) -> String {
    let mut out = String::new();
    for (i, segment) in segments.iter().enumerate() {
        if i > 0 {
            out.push('.');
        }
        match segment {
            TargetSegment::Static(name) => out.push_str(name),
            TargetSegment::Indexed { base, index } => {
                out.push_str(base);
                out.push('[');
                format_index_expr(index, &mut out);
                out.push(']');
            },
            TargetSegment::Wildcard { base } => {
                out.push_str(base);
                out.push_str("[*]");
            },
            TargetSegment::Slice { base, start, end } => {
                out.push_str(base);
                out.push('[');
                format_index_expr(start, &mut out);
                out.push_str("..=");
                format_index_expr(end, &mut out);
                out.push(']');
            },
        }
    }
    out
}

/// Render the small expression shapes that can appear inside a target index.
fn format_index_expr(expr: &Expr, out: &mut String) {
    match expr {
        Expr::Num(n) => out.push_str(&n.to_string()),
        Expr::Percent(n) => {
            out.push_str(&n.to_string());
            out.push('%');
        },
        Expr::Angle(n) => {
            out.push_str(&n.to_string());
            out.push_str("deg");
        },
        Expr::Str(s) => {
            out.push('"');
            for ch in s.chars() {
                if ch == '"' || ch == '\\' {
                    out.push('\\');
                }
                out.push(ch);
            }
            out.push('"');
        },
        Expr::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Expr::Null => out.push_str("null"),
        Expr::Ident(name) => out.push_str(name),
        Expr::Path(parts) => out.push_str(&parts.join(".")),
        Expr::QualifiedPath(parts) => out.push_str(&parts.join("::")),
        Expr::Field(receiver, field) => {
            format_index_expr(receiver, out);
            out.push('.');
            out.push_str(field);
        },
        Expr::Index(base, index) => {
            format_index_expr(base, out);
            out.push('[');
            format_index_expr(index, out);
            out.push(']');
        },
        Expr::Unary(op, inner) => {
            out.push_str(op.as_str());
            format_index_expr(inner, out);
        },
        Expr::Binary(left, op, right) => {
            format_index_expr(left, out);
            out.push(' ');
            out.push_str(op.as_str());
            out.push(' ');
            format_index_expr(right, out);
        },
        Expr::Call(callee, args) => {
            format_index_expr(callee, out);
            out.push('(');
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                format_index_expr(&arg.value, out);
            }
            out.push(')');
        },
        // Other shapes cannot be re-rendered faithfully here; name the shape so
        // the diagnostic still identifies the target without the full formatter.
        _ => out.push_str("<expr>"),
    }
}
