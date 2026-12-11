//! AST serialization for [`crate::formatter`] and [`crate::to_source`].

use crate::ast::*;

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
fn format_postfix_operand(expr: &Expr) -> String {
    let formatted = format_expr(expr);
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

/// Serialize an expression to source text.
///
/// Expressions are always inline (no depth/indent needed).
pub fn format_expr(expr: &Expr) -> String {
    match expr {
        Expr::Num(n) => n.to_string(),
        Expr::Percent(n) => format!("{}%", n),
        Expr::Str(s) => {
            if crate::parser::interpolation::would_transform_double_quoted(s) {
                format!("'{}'", escape_string(s, '\''))
            } else {
                format!("\"{}\"", escape_string(s, '"'))
            }
        },
        Expr::Color([r, g, b, 255]) => format!("hex_color(\"{r:02x}{g:02x}{b:02x}\")"),
        Expr::Color([r, g, b, a]) => format!("hex_color(\"{r:02x}{g:02x}{b:02x}{a:02x}\")"),
        Expr::Bool(true) => "true".into(),
        Expr::Bool(false) => "false".into(),
        Expr::Null => "null".into(),
        Expr::Duration(seconds) => format_duration(*seconds),
        Expr::Unit => "()".into(),
        Expr::Ident(s) => s.clone(),
        Expr::Path(segs) => segs.join("."),
        Expr::QualifiedPath(segs) => segs.join("::"),
        Expr::Field(receiver, field) => {
            format!("{}.{}", format_postfix_operand(receiver), field)
        },
        Expr::Index(base, idx) => {
            format!("{}[{}]", format_postfix_operand(base), format_expr(idx))
        },
        Expr::List(items) => {
            let inner = items.iter().map(format_expr).collect::<Vec<_>>().join(", ");
            format!("{{{}}}", inner)
        },
        Expr::Tuple(items) => {
            if items.len() == 1 {
                format_expr(&items[0])
            } else {
                let inner = items.iter().map(format_expr).collect::<Vec<_>>().join(", ");
                format!("({})", inner)
            }
        },
        Expr::Binary(lhs, op, rhs) => {
            let lhs_str = format_expr(lhs);
            let rhs_str = format_expr(rhs);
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
            let inner = format_expr(expr);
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
            let inner = args.iter().map(format_call_argument).collect::<Vec<_>>().join(", ");
            format!("{}({})", format_postfix_operand(callee), inner)
        },
        Expr::Closure(params, body) => {
            let params_str = params.join(", ");
            format!("({}) => {}", params_str, format_expr(body))
        },
        Expr::LetChain(bindings, tail) => {
            // Serialize as a single line with newlines between bindings —
            // the language has no `;` token, so newline separation is the
            // only re-parseable form. The embedded newlines are indented
            // enough to stay readable wherever the expression appears.
            let mut parts: Vec<String> = Vec::with_capacity(bindings.len() + 1);
            for (name, value) in bindings {
                parts.push(format!("let {} = {}", name, format_expr(value)));
            }
            parts.push(format_expr(tail));
            format!("{{ {} }}", parts.join("\n  "))
        },
        Expr::Conditional(cond, then_expr, else_expr) => {
            format!(
                "if {} {{ {} }} else {{ {} }}",
                format_expr(cond),
                format_expr(then_expr),
                format_expr(else_expr)
            )
        },
        Expr::Match(scrutinee, arms) => {
            let arms_str = arms
                .iter()
                .map(|(pat, expr)| format!("{} => {}", format_match_pat(pat), format_expr(expr)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("match {} {{ {} }}", format_expr(scrutinee), arms_str)
        },
        Expr::Construct(name, props) => {
            let inner = props.iter().map(format_property).collect::<Vec<_>>().join(", ");
            format!("{} {{ {} }}", name, inner)
        },
        Expr::Timeline(plan) => {
            format!("#{{ {} }}", format_stmts_raw(&plan.statements, 0, 2))
        },
        Expr::Sequence(plan) => {
            format!("sequence {{ {} }}", format_stmts_raw(&plan.statements, 0, 2))
        },
        Expr::Stagger { modifiers, plan } => {
            let modifiers = format_modifiers(modifiers, None);
            format!("stagger{} {{ {} }}", modifiers, format_stmts_raw(&plan.statements, 0, 2))
        },
    }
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

fn format_call_argument(argument: &CallArgument) -> String {
    let value = format_expr(&argument.value);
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

/// Serialize an actor-like declaration (shared by `Stmt::ActorDecl` and `InlineItem`).
#[allow(clippy::too_many_arguments)]
pub fn format_actor_like(
    label: Option<&str>,
    array_index: Option<&Expr>,
    is_anonymous: bool,
    ty: &str,
    positional_args: &[PositionalArg],
    props: &[Property],
    modifiers: &[Modifier],
    children: &[InlineItem],
    depth: usize,
    indent_size: usize,
) -> String {
    let mut actor = if let Some(label) = label.filter(|_| !is_anonymous) {
        match array_index {
            Some(index) => format!("{label}[{}]: {ty}", format_expr(index)),
            None => format!("{label}: {ty}"),
        }
    } else {
        ty.to_string()
    };
    if !positional_args.is_empty() {
        let args = positional_args
            .iter()
            .map(|arg| format_expr(&arg.value))
            .collect::<Vec<_>>()
            .join(", ");
        actor.push_str(&format!("({args})"));
    }
    for prop in props {
        actor.push_str(", ");
        actor.push_str(&format_property(prop));
    }
    actor.push_str(&format_modifiers(modifiers, None));
    if !children.is_empty() {
        actor.push(' ');
        actor.push_str(&format_inline_block(children, "\n", depth, indent_size));
    }
    actor
}

fn format_inline_block(
    items: &[InlineItem],
    separator: &str,
    depth: usize,
    indent_size: usize,
) -> String {
    let body = items
        .iter()
        .map(|item| format_inline_item(item, depth + 1, indent_size))
        .collect::<Vec<_>>()
        .join(separator);
    let pad = " ".repeat(depth * indent_size);
    format!("{{\n{body}\n{pad}}}")
}

/// Serialize an inline item (child of a container).
pub fn format_inline_item(item: &InlineItem, depth: usize, indent_size: usize) -> String {
    let body = match item {
        InlineItem::Anonymous {
            ty,
            positional_args,
            props,
            modifiers,
            children,
        } => format_actor_like(
            None,
            None,
            true,
            ty,
            positional_args,
            props,
            modifiers,
            children,
            depth,
            indent_size,
        ),
        InlineItem::Labeled {
            label,
            array_index,
            ty,
            positional_args,
            props,
            modifiers,
            children,
            ..
        } => format_actor_like(
            Some(label),
            array_index.as_ref(),
            false,
            ty,
            positional_args,
            props,
            modifiers,
            children,
            depth,
            indent_size,
        ),
        InlineItem::ForLoop {
            var,
            index_var,
            iterable,
            body,
        } => {
            let header = format_loop_header(var, index_var.as_deref(), iterable);
            let block = format_inline_block(body, ",\n", depth, indent_size);
            format!("{header} {block}")
        },
        InlineItem::ComponentBody(_) => String::new(), // Internal; never produced by source parsing.
        InlineItem::SlotMarker => "@slot".into(),
        InlineItem::Expr(expr, _) => format_expr(expr),
        InlineItem::SlotFill { slot, items } => {
            format!("@{slot} {}", format_inline_block(items, "\n", depth, indent_size))
        },
    };
    format!("{}{body}", " ".repeat(depth * indent_size))
}

/// Serialize a component definition.
pub fn format_component_def(def: &ComponentDef, depth: usize, indent_size: usize) -> String {
    let pub_kw = if def.is_pub { "pub " } else { "" };
    let params = def.params.iter().map(format_param_def).collect::<Vec<_>>().join(", ");
    let header = format!("{pub_kw}component {}({params})", def.name);
    format_body_block(&header, &def.body, depth, indent_size)
}

/// Serialize a list of statements at the given depth.
///
/// Each statement is formatted raw (no leading indent); the caller applies
/// indentation to each line.
pub fn format_stmts_raw(stmts: &[Stmt], depth: usize, indent_size: usize) -> String {
    stmts
        .iter()
        .map(|s| format_stmt_raw(s, 0, indent_size))
        .filter(|raw| !raw.is_empty())
        .map(|raw| indent(&raw, depth, indent_size))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Serialize a statement at the given depth. Produces raw text — the caller
/// applies leading indentation. Children blocks are indented at `depth + 1`.
pub fn format_stmt_raw(stmt: &Stmt, depth: usize, indent_size: usize) -> String {
    match stmt {
        Stmt::LetDecl {
            is_pub,
            name,
            value,
            ..
        } => {
            let pub_kw = if *is_pub { "pub " } else { "" };
            format!("{}let {} = {}", pub_kw, name, format_expr(value))
        },
        Stmt::TypeAlias {
            is_pub,
            name,
            annotation,
            ..
        } => {
            let pub_kw = if *is_pub { "pub " } else { "" };
            format!("{}type {} = {}", pub_kw, name, annotation)
        },
        Stmt::ActorDecl {
            is_pub,
            is_anonymous,
            label,
            array_index,
            ty,
            positional_args,
            props,
            modifiers,
            children,
            ..
        } => format_actor_decl(
            *is_pub,
            *is_anonymous,
            label,
            array_index.as_ref(),
            ty,
            positional_args,
            props,
            modifiers,
            children,
            depth,
            indent_size,
        ),
        Stmt::Import { path, alias, .. } => match alias {
            Some(a) => format!(r#"import "{}" as {}"#, path, a),
            None => format!(r#"import "{}""#, path),
        },
        Stmt::Keyframe {
            time,
            modifiers,
            cue_group,
            body,
            ..
        } => format_keyframe(
            CueHeaderRef::Absolute { time, modifiers },
            cue_group.as_deref(),
            body,
            depth,
            indent_size,
        ),
        Stmt::RelativeKeyframe {
            offset,
            modifiers,
            cue_group,
            body,
            ..
        } => format_keyframe(
            CueHeaderRef::Relative { offset, modifiers },
            cue_group.as_deref(),
            body,
            depth,
            indent_size,
        ),
        Stmt::RelativeEndKeyframe {
            offset,
            negative,
            modifiers,
            cue_group,
            body,
            ..
        } => format_keyframe(
            CueHeaderRef::RelativeEnd {
                offset: offset.as_ref(),
                negative: *negative,
                modifiers,
            },
            cue_group.as_deref(),
            body,
            depth,
            indent_size,
        ),
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            modifiers,
            easing,
            ..
        } => format_assignment(target, property, *op, value, modifiers, easing.as_ref()),
        Stmt::Sequence { body, .. } => format_body_block("sequence", body, depth, indent_size),
        Stmt::Stagger {
            modifiers, body, ..
        } => {
            let header = format!("stagger{}", format_modifiers(modifiers, None));
            format_body_block(&header, body, depth, indent_size)
        },
        Stmt::Match {
            scrutinee, arms, ..
        } => format_match(scrutinee, arms, depth, indent_size),
        Stmt::Always { body, .. } => format_body_block("always", body, depth, indent_size),
        Stmt::ReactiveBinding {
            target,
            property,
            value,
            ..
        } => format_reactive_binding(target, property, value),
        Stmt::PublicProp {
            is_default,
            target,
            property,
            alias,
            ..
        } => {
            let base = if target.is_empty() {
                property.clone()
            } else {
                format!("{}.{}", format_target_segments(target, format_expr), property)
            };
            let default_kw = if *is_default { "default " } else { "" };
            match alias {
                Some(alias) => format!("pub {default_kw}{base} as {alias}"),
                None => format!("pub {default_kw}{base}"),
            }
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => format_conditional(condition, then_branch, else_branch.as_deref(), depth, indent_size),
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            modifiers,
            ..
        } => {
            let mut header = format_loop_header(var, index_var.as_deref(), iterable);
            header.push_str(&format_modifiers(modifiers, None));
            format_body_block(&header, body, depth, indent_size)
        },
        Stmt::ComponentDef(def, ..) => format_component_def(def, depth, indent_size),
        Stmt::FnDecl {
            is_pub,
            name,
            params,
            return_type,
            body,
            ..
        } => format_fn_decl(*is_pub, name, params, return_type.as_ref(), body, depth, indent_size),
        Stmt::Block { body, .. } => format_body_block("", body, depth, indent_size),
        Stmt::Return { value, .. } => match value {
            Some(expr) => format!("return {}", format_expr(expr)),
            None => "return".to_string(),
        },
        Stmt::Expr {
            expr, modifiers, ..
        } => format!("{}{}", format_expr(expr), format_modifiers(modifiers, None)),
        Stmt::Config { settings, .. } => {
            let inner = settings.iter().map(format_property).collect::<Vec<_>>().join(", ");
            format!("config {{ {} }}", inner)
        },
        Stmt::Scene {
            name, config, body, ..
        } => format_scene(name, config, body, depth, indent_size),
        Stmt::Play {
            scene_name,
            transition,
            ..
        } => format_play(scene_name, transition.as_ref()),
        Stmt::Step { index, .. } => {
            if let Some(i) = index {
                format!("#step {i}")
            } else {
                "#step".to_string()
            }
        },
        Stmt::Comment(text, ..) => format!("//{}", text),
    }
}

#[allow(clippy::too_many_arguments)]
fn format_actor_decl(
    is_pub: bool,
    is_anonymous: bool,
    label: &str,
    array_index: Option<&Expr>,
    ty: &str,
    positional_args: &[PositionalArg],
    props: &[Property],
    modifiers: &[Modifier],
    children: &[InlineItem],
    depth: usize,
    indent_size: usize,
) -> String {
    let s = format_actor_like(
        Some(label),
        array_index,
        is_anonymous,
        ty,
        positional_args,
        props,
        modifiers,
        children,
        depth,
        indent_size,
    );
    if is_pub { format!("pub {}", s) } else { s }
}

enum CueHeaderRef<'a> {
    Absolute {
        time: &'a Time,
        modifiers: &'a [Modifier],
    },
    Relative {
        offset: &'a Time,
        modifiers: &'a [Modifier],
    },
    RelativeEnd {
        offset: Option<&'a Time>,
        negative: bool,
        modifiers: &'a [Modifier],
    },
}

impl<'a> From<&'a CueHeader> for CueHeaderRef<'a> {
    fn from(header: &'a CueHeader) -> Self {
        match header {
            CueHeader::Absolute { time, modifiers } => Self::Absolute { time, modifiers },
            CueHeader::Relative { offset, modifiers } => Self::Relative { offset, modifiers },
            CueHeader::RelativeEnd {
                offset,
                negative,
                modifiers,
            } => Self::RelativeEnd {
                offset: offset.as_ref(),
                negative: *negative,
                modifiers,
            },
        }
    }
}

fn write_cue_header(output: &mut String, header: CueHeaderRef<'_>) {
    match header {
        CueHeaderRef::Absolute { time, modifiers } => {
            output.push('#');
            output.push_str(&format_time(time));
            output.push_str(&format_modifiers(modifiers, None));
        },
        CueHeaderRef::Relative { offset, modifiers } => {
            output.push_str("#+");
            output.push_str(&format_time(offset));
            output.push_str(&format_modifiers(modifiers, None));
        },
        CueHeaderRef::RelativeEnd {
            offset,
            negative,
            modifiers,
        } => {
            output.push_str("#>");
            if negative {
                output.push('-');
            }
            if let Some(time) = offset {
                output.push_str(&format_time(time));
            }
            output.push_str(&format_modifiers(modifiers, None));
        },
    }
}

fn format_keyframe(
    primary: CueHeaderRef<'_>,
    cue_group: Option<&CueGroup>,
    body: &[Stmt],
    depth: usize,
    indent_size: usize,
) -> String {
    if let CueHeaderRef::Absolute {
        time: Time::SpeechMarker { marker, .. },
        modifiers,
    } = primary
        && modifiers.is_empty()
        && crate::narration::is_implicit_anchor(marker)
    {
        let statements = format_stmts_raw(body, depth, indent_size);
        return match crate::narration::implicit_anchor_text(marker) {
            Some(text) if statements.is_empty() => format!("/// {text}\n\n"),
            Some(text) => format!("/// {text}\n{statements}"),
            None => statements,
        };
    }
    let mut output = String::new();
    let headers = cue_group
        .into_iter()
        .flat_map(|group| group.preceding.iter().map(CueHeaderRef::from));
    for header in headers.chain(std::iter::once(primary)) {
        write_cue_header(&mut output, header);
        output.push('\n');
    }
    if let Some(group) = cue_group {
        for name in &group.names {
            output.push_str("#cue:");
            output.push_str(name);
            output.push('\n');
        }
    }
    output.push_str(&format_stmts_raw(body, depth + 1, indent_size));
    output
}

fn format_assignment(
    target: &[TargetSegment],
    property: &str,
    op: crate::ast::AssignOp,
    value: &Expr,
    modifiers: &[Modifier],
    easing: Option<&crate::easing::Easing>,
) -> String {
    let lhs = if target.is_empty() {
        property.to_owned()
    } else if property.is_empty() {
        format_target_segments(target, format_expr)
    } else {
        format!("{}.{property}", format_target_segments(target, format_expr))
    };
    format!(
        "{lhs} {} {}{}",
        op.as_str(),
        format_expr(value),
        format_modifiers(modifiers, easing)
    )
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

fn format_body_block(header: &str, body: &[Stmt], depth: usize, indent_size: usize) -> String {
    let body_str = format_stmts_raw(body, depth + 1, indent_size);
    let indent = " ".repeat(indent_size * depth);
    let separator = if header.is_empty() { "" } else { " " };
    format!("{header}{separator}{{\n{body_str}\n{indent}}}")
}

fn format_match(
    scrutinee: &Expr,
    arms: &[(MatchPattern, Vec<Stmt>)],
    depth: usize,
    indent_size: usize,
) -> String {
    let arms_str = arms
        .iter()
        .map(|(pat, stmts)| {
            let body_str = format_stmts_raw(stmts, depth + 1, indent_size);
            format!(
                "{} => {{\n{}\n{}}}",
                format_match_pat(pat),
                body_str,
                " ".repeat(indent_size * (depth + 1))
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "match {} {{\n{}\n{}}}",
        format_expr(scrutinee),
        arms_str,
        " ".repeat(indent_size * depth)
    )
}

fn format_reactive_binding(target: &[TargetSegment], property: &str, value: &Expr) -> String {
    format!(
        "{}.{} := {}",
        format_target_segments(target, format_expr),
        property,
        format_expr(value)
    )
}

fn format_conditional(
    condition: &Expr,
    then_branch: &[Stmt],
    else_branch: Option<&[Stmt]>,
    depth: usize,
    indent_size: usize,
) -> String {
    let header = format!("if {}", format_expr(condition));
    let mut result = format_body_block(&header, then_branch, depth, indent_size);
    if let Some(body) = else_branch {
        result.push(' ');
        result.push_str(&format_body_block("else", body, depth, indent_size));
    }
    result
}

fn format_loop_header(var: &LoopPattern, index_var: Option<&str>, iterable: &Expr) -> String {
    let index = index_var.map(|name| format!(", {name}")).unwrap_or_default();
    format!("for {var}{index} in {}", format_expr(iterable))
}

fn format_fn_decl(
    is_pub: bool,
    name: &str,
    params: &[ParamDef],
    return_type: Option<&TypeAnnotation>,
    body: &[Stmt],
    depth: usize,
    indent_size: usize,
) -> String {
    let is_pub = if is_pub { "pub " } else { "" };
    let params_str = params.iter().map(format_param_def).collect::<Vec<_>>().join(", ");
    let ret = match return_type {
        Some(ty) => format!(" -> {}", ty),
        None => String::new(),
    };
    let header = format!("{is_pub}fn {name}({params_str}){ret}");
    format_body_block(&header, body, depth, indent_size)
}

fn format_scene(
    name: &str,
    config: &[Property],
    body: &[Stmt],
    depth: usize,
    indent_size: usize,
) -> String {
    let mut parts = vec![format!("# {}", name)];
    if !config.is_empty() {
        let inner = config.iter().map(format_property).collect::<Vec<_>>().join(", ");
        parts.push(format!("config {{ {} }}", inner));
    }
    if !body.is_empty() {
        let body_str = format_stmts_raw(body, depth, indent_size);
        parts.push(body_str);
    }
    parts.join("\n")
}

fn format_play(scene_name: &str, transition: Option<&Transition>) -> String {
    let mut s = format!("play {}", scene_name);
    if let Some(t) = transition {
        s.push_str(&format!(" [{}]", format_transition(t)));
    }
    s
}
