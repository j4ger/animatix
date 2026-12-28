use crate::ast::*;

use super::{format_modifiers, format_property_with_indent, format_stmts_raw, indent};

/// Operator precedence for binary operators (higher = tighter binding).
pub fn op_precedence(op: &BinaryOp) -> u8 {
    match op {
        BinaryOp::Pow => 5,
        BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => 4,
        BinaryOp::Add | BinaryOp::Sub => 3,
        BinaryOp::Eq
        | BinaryOp::Neq
        | BinaryOp::Lt
        | BinaryOp::Gt
        | BinaryOp::Lte
        | BinaryOp::Gte => 2,
        BinaryOp::And | BinaryOp::Or => 1,
    }
}

impl BinaryOp {
    /// Return the source text for this operator.
    pub fn as_str(&self) -> &'static str {
        match self {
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
}

impl UnaryOp {
    /// Return the source text for this operator.
    pub fn as_str(&self) -> &'static str {
        match self {
            UnaryOp::Neg => "-",
            UnaryOp::Not => "!",
            UnaryOp::Ref => "&",
        }
    }
}

/// Whether an operand of a binary expression needs parentheses to re-parse.
///
/// The grammar parses `if`/`match`/closures/`let` chains only at the top of an
/// expression, never as an atom in a binary operand position, so those kinds
/// must stay wrapped even when their own precedence would allow them.
fn binary_operand_needs_parens(expr: &Expr, parent: &BinaryOp) -> bool {
    match expr {
        Expr::Binary(_, child_op, _) => op_precedence(child_op) <= op_precedence(parent),
        Expr::Conditional(..) | Expr::Closure(..) | Expr::Match(..) | Expr::LetChain(..) => true,
        _ => false,
    }
}

/// Postfix operators are parsed as part of an atom/access chain, before unary
/// and binary expressions. Keep a grouped receiver when an AST was built with
/// one of those lower-precedence forms as its base.
fn format_postfix_operand(expr: &Expr, indent_size: usize) -> String {
    let formatted = format_expr_with_indent(expr, indent_size);
    if matches!(
        expr,
        Expr::Binary(..)
            | Expr::Unary(..)
            | Expr::Conditional(..)
            | Expr::Closure(..)
            | Expr::Match(..)
            | Expr::LetChain(..)
    ) {
        format!("({formatted})")
    } else {
        formatted
    }
}

/// Serialize an expression to source text using the default 2-space indent for
/// block expressions (`Timeline`, `Sequence`, `Stagger`, `LetChain`).
pub fn format_expr(expr: &Expr) -> String {
    format_expr_with_indent(expr, 2)
}

/// Serialize an expression to source text with a configurable indent width for
/// multi-statement block expressions.
pub(super) fn format_expr_with_indent(expr: &Expr, indent_size: usize) -> String {
    match expr {
        Expr::Num(n) => n.to_string(),
        Expr::Percent(n) => format!("{}%", n),
        Expr::Angle(n) => format!("{}deg", n),
        Expr::Str(s) => {
            if crate::parser::interpolation::would_transform_double_quoted(s) {
                format!("'{}'", escape_string(s, '\''))
            } else {
                format!("\"{}\"", escape_string(s, '"'))
            }
        },
        Expr::Color([r, g, b, 255]) => format!("#{r:02x}{g:02x}{b:02x}"),
        Expr::Color([r, g, b, a]) => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
        Expr::Bool(true) => "true".into(),
        Expr::Bool(false) => "false".into(),
        Expr::Null => "null".into(),
        Expr::Duration(seconds) => format_duration(*seconds),
        Expr::Unit => "()".into(),
        Expr::Ident(s) => s.clone(),
        Expr::Path(segs) => segs.join("."),
        Expr::QualifiedPath(segs) => segs.join("::"),
        Expr::Field(receiver, field) => {
            format!("{}.{}", format_postfix_operand(receiver, indent_size), field)
        },
        Expr::Index(base, idx) => {
            format!(
                "{}[{}]",
                format_postfix_operand(base, indent_size),
                format_expr_with_indent(idx, indent_size)
            )
        },
        Expr::List(items) => {
            let inner = items
                .iter()
                .map(|item| format_expr_with_indent(item, indent_size))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{{}}}", inner)
        },
        Expr::Tuple(items) => {
            if items.len() == 1 {
                format_expr_with_indent(&items[0], indent_size)
            } else {
                let inner = items
                    .iter()
                    .map(|item| format_expr_with_indent(item, indent_size))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({})", inner)
            }
        },
        Expr::Binary(lhs, op, rhs) => {
            let lhs_str = format_expr_with_indent(lhs, indent_size);
            let rhs_str = format_expr_with_indent(rhs, indent_size);
            let lhs_out = if binary_operand_needs_parens(lhs, op) {
                format!("({})", lhs_str)
            } else {
                lhs_str
            };
            let rhs_out = if binary_operand_needs_parens(rhs, op) {
                format!("({})", rhs_str)
            } else {
                rhs_str
            };
            format!("{} {} {}", lhs_out, op.as_str(), rhs_out)
        },
        Expr::Unary(op, expr) => {
            let inner = format_expr_with_indent(expr, indent_size);
            // `if`, `match`, closures, and `let` chains are full expressions
            // in the grammar, not atoms: `!if c { a } else { b }` does not
            // parse, so the operand has to stay parenthesized.
            let inner_out = match expr.as_ref() {
                Expr::Binary(..)
                | Expr::Conditional(..)
                | Expr::Closure(..)
                | Expr::Match(..)
                | Expr::LetChain(..) => format!("({})", inner),
                _ => inner,
            };
            format!("{}{}", op.as_str(), inner_out)
        },
        Expr::Call(callee, args) => {
            let inner = args
                .iter()
                .map(|arg| format_call_argument(arg, indent_size))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{}({})", format_postfix_operand(callee, indent_size), inner)
        },
        Expr::Closure(params, body) => {
            let params_str = params.join(", ");
            format!("({}) => {}", params_str, format_expr_with_indent(body, indent_size))
        },
        Expr::LetChain(bindings, tail) => {
            let mut parts: Vec<String> = Vec::with_capacity(bindings.len() + 1);
            for (name, value) in bindings {
                parts.push(format!(
                    "let {} = {}",
                    name,
                    format_expr_with_indent(value, indent_size)
                ));
            }
            parts.push(format_expr_with_indent(tail, indent_size));
            if parts.len() == 1 && !parts[0].contains('\n') {
                format!("{{ {} }}", parts[0])
            } else {
                let body = parts
                    .iter()
                    .map(|part| indent(part, 1, indent_size))
                    .collect::<Vec<_>>()
                    .join("\n");
                format!("{{\n{body}\n}}")
            }
        },
        Expr::Conditional(cond, then_expr, else_expr) => {
            if matches!(else_expr.as_ref(), Expr::Conditional(..)) {
                format!(
                    "if {} {{ {} }} else {}",
                    format_expr_with_indent(cond, indent_size),
                    format_expr_with_indent(then_expr, indent_size),
                    format_expr_with_indent(else_expr, indent_size)
                )
            } else {
                format!(
                    "if {} {{ {} }} else {{ {} }}",
                    format_expr_with_indent(cond, indent_size),
                    format_expr_with_indent(then_expr, indent_size),
                    format_expr_with_indent(else_expr, indent_size)
                )
            }
        },
        Expr::Match(scrutinee, arms) => {
            let arms_str = arms
                .iter()
                .map(|(pat, expr)| {
                    format!(
                        "{} => {}",
                        format_match_pat(pat),
                        format_expr_with_indent(expr, indent_size)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("match {} {{ {} }}", format_expr_with_indent(scrutinee, indent_size), arms_str)
        },
        Expr::Construct(name, props) => {
            let inner = props
                .iter()
                .map(|prop| format_property_with_indent(prop, indent_size))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{} {{ {} }}", name, inner)
        },
        Expr::Timeline(plan) => format_plan_expr("#", &plan.statements, indent_size),
        Expr::Sequence(plan) => format_plan_expr("sequence ", &plan.statements, indent_size),
        Expr::Stagger { modifiers, plan } => {
            let modifiers = format_modifiers(modifiers, None, indent_size);
            format_plan_expr(&format!("stagger{modifiers} "), &plan.statements, indent_size)
        },
    }
}

fn format_plan_expr(prefix: &str, stmts: &[Stmt], indent_size: usize) -> String {
    if stmts.is_empty() {
        return format!("{prefix}{{}}");
    }
    if stmts.len() == 1 {
        let single = format_stmts_raw(stmts, 0, indent_size);
        if !single.contains('\n') {
            return format!("{prefix}{{ {single} }}");
        }
    }
    let body = format_stmts_raw(stmts, 1, indent_size);
    format!("{prefix}{{\n{body}\n}}")
}

/// Encode an AST string as a quoted source literal using `quote` (`"` or `'`).
fn escape_string(value: &str, quote: char) -> String {
    let mut escaped = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            c if c == quote => {
                escaped.push('\\');
                escaped.push(quote);
            },
            '\\' if matches!(chars.peek(), None | Some('\\' | 'n' | 'r' | 't'))
                || chars.peek() == Some(&quote) =>
            {
                escaped.push_str("\\\\");
            },
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            _ => escaped.push(character),
        }
    }
    escaped
}

fn format_call_argument(argument: &CallArgument, indent_size: usize) -> String {
    let value = format_expr_with_indent(&argument.value, indent_size);
    match &argument.name {
        Some(name) => format!("{name}: {value}"),
        None => value,
    }
}

fn format_duration(seconds: f64) -> String {
    format!("{seconds}s")
}

/// Format a match pattern for display.
pub fn format_match_pat(pat: &MatchPattern) -> String {
    match pat {
        MatchPattern::Wildcard => "_".to_string(),
        MatchPattern::Num(n) => n.to_string(),
        MatchPattern::Str(s) => format!("{:?}", s),
        MatchPattern::Bool(b) => format!("{}", b),
        MatchPattern::Range(lo, hi) => {
            format!("{}..={}", format_match_pat(lo), format_match_pat(hi))
        },
        MatchPattern::Or(pats) => pats.iter().map(format_match_pat).collect::<Vec<_>>().join(" | "),
        MatchPattern::Tuple(pats) => {
            let inner = pats.iter().map(format_match_pat).collect::<Vec<_>>().join(", ");
            format!("({})", inner)
        },
    }
}
