//! Compact source rendering for diagnostics and parser fallbacks.
//!
//! The wasm player links the parser and typechecker but never formats a whole
//! file, so these helpers deliberately avoid [`crate::format_core`]. They cover
//! the expression shapes that appear in diagnostic subjects and parser
//! fallbacks; round-trippable full-file formatting still lives in
//! `format_core`.

use crate::ast::{BinaryOp, CallArgument, Expr, MatchPattern, TargetSegment, Time, UnaryOp};

/// Render an expression for a diagnostic message or synthesized identifier.
pub(crate) fn format_expr(expr: &Expr) -> String {
    match expr {
        Expr::Num(n) => n.to_string(),
        Expr::Percent(n) => format!("{n}%"),
        Expr::Angle(n) => format!("{n}deg"),
        Expr::Str(s) => format!("{s:?}"),
        Expr::Color([r, g, b, 255]) => format!("hex_color(\"{r:02x}{g:02x}{b:02x}\")"),
        Expr::Color([r, g, b, a]) => format!("hex_color(\"{r:02x}{g:02x}{b:02x}{a:02x}\")"),
        Expr::Bool(true) => "true".into(),
        Expr::Bool(false) => "false".into(),
        Expr::Null => "null".into(),
        Expr::Duration(seconds) => format!("{seconds}s"),
        Expr::Unit => "()".into(),
        Expr::Ident(name) => name.clone(),
        Expr::Path(segments) => segments.join("."),
        Expr::QualifiedPath(segments) => segments.join("::"),
        Expr::Field(receiver, field) => format!("{}.{field}", format_expr(receiver)),
        Expr::Index(base, index) => format!("{}[{}]", format_expr(base), format_expr(index)),
        Expr::List(items) => {
            let inner = items.iter().map(format_expr).collect::<Vec<_>>().join(", ");
            format!("{{{inner}}}")
        },
        Expr::Tuple(items) => match items.as_slice() {
            [item] => format_expr(item),
            _ => {
                let inner = items.iter().map(format_expr).collect::<Vec<_>>().join(", ");
                format!("({inner})")
            },
        },
        Expr::Binary(lhs, op, rhs) => {
            format!("{} {} {}", format_expr(lhs), binary_op_str(op), format_expr(rhs))
        },
        Expr::Unary(op, operand) => format!("{}{}", unary_op_str(op), format_expr(operand)),
        Expr::Call(callee, args) => {
            let inner = args.iter().map(format_call_argument).collect::<Vec<_>>().join(", ");
            format!("{}({inner})", format_expr(callee))
        },
        Expr::Closure(params, body) => {
            format!("({}) => {}", params.join(", "), format_expr(body))
        },
        Expr::LetChain(bindings, tail) => {
            let mut parts: Vec<String> = bindings
                .iter()
                .map(|(name, value)| format!("let {name} = {}", format_expr(value)))
                .collect();
            parts.push(format_expr(tail));
            format!("{{ {} }}", parts.join("; "))
        },
        Expr::Conditional(cond, then_expr, else_expr) => format!(
            "if {} {{ {} }} else {{ {} }}",
            format_expr(cond),
            format_expr(then_expr),
            format_expr(else_expr)
        ),
        Expr::Match(scrutinee, arms) => {
            let arms = arms
                .iter()
                .map(|(pattern, value)| {
                    format!("{} => {}", format_match_pattern(pattern), format_expr(value))
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("match {} {{ {arms} }}", format_expr(scrutinee))
        },
        Expr::Construct(name, props) => {
            let inner = props
                .iter()
                .map(|prop| format!("{}: {}", prop.name, format_expr(&prop.value)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{name} {{ {inner} }}")
        },
        Expr::Timeline(_) => "#{ ... }".into(),
        Expr::Sequence(_) => "sequence { ... }".into(),
        Expr::Stagger { .. } => "stagger { ... }".into(),
    }
}

/// Render a time value the same way the full formatter spells a timestamp.
pub(crate) fn format_time(time: &Time) -> String {
    match time {
        Time::Seconds(seconds) => format!("{seconds}s"),
        Time::Milliseconds(ms) => format!("{ms}ms"),
        Time::Beats(beats) => format!("{beats}b"),
        Time::Expression(expr) => format!("({})", format_expr(expr)),
        Time::SpeechMarker {
            track,
            marker,
            offset_ms,
        } => match offset_ms.cmp(&0) {
            std::cmp::Ordering::Greater => format!("{track}@{marker} + {offset_ms}ms"),
            std::cmp::Ordering::Less => format!("{track}@{marker} - {}ms", -offset_ms),
            std::cmp::Ordering::Equal => format!("{track}@{marker}"),
        },
        Time::SpeechWord {
            track,
            word,
            occurrence,
            offset_ms,
        } => {
            let suffix = format_speech_offset(*offset_ms);
            if *occurrence > 1 {
                format!("{track}[\"{word}\", {occurrence}]{suffix}")
            } else {
                format!("{track}[\"{word}\"]{suffix}")
            }
        },
    }
}

fn format_speech_offset(offset_ms: i64) -> String {
    match offset_ms.cmp(&0) {
        std::cmp::Ordering::Greater => format!(" + {offset_ms}ms"),
        std::cmp::Ordering::Less => format!(" - {}ms", -offset_ms),
        std::cmp::Ordering::Equal => String::new(),
    }
}

/// Render an assignment target path (`bars[0]`, `box[*]`, `range[0..=mid]`).
pub(crate) fn format_target_segments(segments: &[TargetSegment]) -> String {
    let rendered = segments
        .iter()
        .map(|segment| match segment {
            TargetSegment::Static(name) => name.clone(),
            TargetSegment::Indexed { base, index } => {
                format!("{base}[{}]", format_expr(index))
            },
            TargetSegment::Wildcard { base } => format!("{base}[*]"),
            TargetSegment::Slice { base, start, end } => {
                format!("{base}[{}..={}]", format_expr(start), format_expr(end))
            },
        })
        .collect::<Vec<_>>();
    rendered.join(".")
}

fn format_call_argument(argument: &CallArgument) -> String {
    let value = format_expr(&argument.value);
    match &argument.name {
        Some(name) => format!("{name}: {value}"),
        None => value,
    }
}

fn format_match_pattern(pattern: &MatchPattern) -> String {
    match pattern {
        MatchPattern::Wildcard => "_".into(),
        MatchPattern::Num(n) => n.to_string(),
        MatchPattern::Str(s) => format!("{s:?}"),
        MatchPattern::Bool(b) => b.to_string(),
        MatchPattern::Range(lo, hi) => {
            format!("{}..={}", format_match_pattern(lo), format_match_pattern(hi))
        },
        MatchPattern::Or(patterns) => {
            patterns.iter().map(format_match_pattern).collect::<Vec<_>>().join(" | ")
        },
        MatchPattern::Tuple(patterns) => {
            let inner = patterns.iter().map(format_match_pattern).collect::<Vec<_>>().join(", ");
            format!("({inner})")
        },
    }
}

fn binary_op_str(op: &BinaryOp) -> &'static str {
    match op {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Mod => "%",
        BinaryOp::Pow => "^",
        BinaryOp::Eq => "==",
        BinaryOp::Neq => "!=",
        BinaryOp::Lt => "<",
        BinaryOp::Gt => ">",
        BinaryOp::Lte => "<=",
        BinaryOp::Gte => ">=",
        BinaryOp::And => "&&",
        BinaryOp::Or => "||",
    }
}

fn unary_op_str(op: &UnaryOp) -> &'static str {
    match op {
        UnaryOp::Neg => "-",
        UnaryOp::Not => "!",
        UnaryOp::Ref => "&",
    }
}
