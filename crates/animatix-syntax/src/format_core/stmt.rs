use crate::ast::*;

use super::expr::format_expr_with_indent;
use super::{
    format_expr, format_match_pat, format_modifiers, format_param_def, format_property_with_indent,
    format_target_segments, format_time, format_transition, indent, indent_continuation,
};

/// Serialize an actor-like declaration (shared by `Stmt::ActorDecl` and `InlineItem`).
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
    let mut actor = if is_anonymous {
        if label.is_some() {
            format!("_: {ty}")
        } else {
            ty.to_string()
        }
    } else if let Some(label) = label {
        match array_index {
            Some(index) => {
                format!("{label}[{}]: {ty}", format_expr_with_indent(index, indent_size))
            },
            None => format!("{label}: {ty}"),
        }
    } else {
        ty.to_string()
    };
    if !positional_args.is_empty() {
        let args = positional_args
            .iter()
            .map(|arg| format_expr_with_indent(&arg.value, indent_size))
            .collect::<Vec<_>>()
            .join(", ");
        actor.push_str(&format!("({args})"));
    }
    for prop in props {
        actor.push_str(", ");
        actor.push_str(&format_property_with_indent(prop, indent_size));
    }
    actor.push_str(&format_modifiers(modifiers, None, indent_size));
    if !children.is_empty() {
        actor.push(' ');
        actor.push_str(&format_inline_block(children, "\n", 0, indent_size));
    }
    indent_continuation(&actor, depth, indent_size)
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
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(separator);
    if body.is_empty() {
        return "{}".to_string();
    }
    let pad = " ".repeat(depth * indent_size);
    format!("{{\n{body}\n{pad}}}")
}

/// Serialize an inline item (child of a container), indenting every line
/// uniformly at `depth * indent_size`.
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
            0,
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
            0,
            indent_size,
        ),
        InlineItem::ForLoop {
            var,
            index_var,
            iterable,
            body,
            span: _,
        } => {
            let header = format_loop_header(var, index_var.as_deref(), iterable, indent_size);
            let block = format_inline_block(body, "\n", 0, indent_size);
            format!("{header} {block}")
        },
        InlineItem::ComponentBody(_) => String::new(), // Internal; never produced by source parsing.
        InlineItem::SlotMarker { modifiers } => {
            let mut out = String::from("@slot");
            if !modifiers.is_empty() {
                out.push(' ');
                out.push_str(&format_modifiers(modifiers, None, indent_size));
            }
            out
        },
        InlineItem::Expr(expr, _) => format_expr_with_indent(expr, indent_size),
        InlineItem::LetDecl { name, value, .. } => {
            format!("let {name} = {}", format_expr_with_indent(value, indent_size))
        },
        InlineItem::SlotFill {
            slot,
            modifiers,
            items,
        } => {
            let mods = if modifiers.is_empty() {
                String::new()
            } else {
                format!(" {}", format_modifiers(modifiers, None, indent_size))
            };
            format!("@{slot}{mods} {}", format_inline_block(items, "\n", 0, indent_size))
        },
    };
    indent(&body, depth, indent_size)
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
            let raw =
                format!("{}let {} = {}", pub_kw, name, format_expr_with_indent(value, indent_size));
            indent_continuation(&raw, depth, indent_size)
        },
        Stmt::StateDecl {
            is_pub,
            name,
            value,
            ..
        } => {
            let pub_kw = if *is_pub { "pub " } else { "" };
            format!("{}state {} = {}", pub_kw, name, format_expr(value))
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
        Stmt::Keyframe { .. }
        | Stmt::RelativeKeyframe { .. }
        | Stmt::RelativeEndKeyframe { .. } => format_keyframe_stmt(stmt, depth, indent_size),
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            modifiers,
            easing,
            ..
        } => {
            let raw = format_assignment(
                target,
                property,
                *op,
                value,
                modifiers,
                easing.as_ref(),
                indent_size,
            );
            indent_continuation(&raw, depth, indent_size)
        },
        Stmt::Sequence { body, .. } => format_body_block("sequence", body, depth, indent_size),
        Stmt::Stagger {
            modifiers, body, ..
        } => {
            let header = format!("stagger{}", format_modifiers(modifiers, None, indent_size));
            format_body_block(&header, body, depth, indent_size)
        },
        Stmt::Match {
            scrutinee, arms, ..
        } => format_match(scrutinee, arms, depth, indent_size),
        Stmt::Always { body, .. } => format_body_block("always", body, depth, indent_size),
        Stmt::Evolve {
            modifiers, body, ..
        } => {
            let header = format!("evolve{}", format_modifiers(modifiers, None, indent_size));
            format_body_block(&header, body, depth, indent_size)
        },
        Stmt::Integrate {
            kind, pairs, body, ..
        } => format_integrate(*kind, pairs, body, depth, indent_size),
        Stmt::PoseDecl {
            name,
            initial,
            variants,
            ..
        } => {
            let indent = " ".repeat(depth * indent_size);
            let inner = " ".repeat((depth + 1) * indent_size);
            let mut out = format!("pose {name} = {initial} {{\n");
            for v in variants {
                out.push_str(&inner);
                out.push_str(&format_body_block(&v.name, &v.body, depth + 1, indent_size));
                out.push('\n');
            }
            out.push_str(&indent);
            out.push('}');
            out
        },
        Stmt::OnEvent {
            event,
            target,
            body,
            ..
        } => {
            let target_str = target.iter().map(|seg| seg.to_string()).collect::<Vec<_>>().join(".");
            let header = format!("on {}({target_str})", event.as_str());
            format_body_block(&header, body, depth, indent_size)
        },
        Stmt::ReactiveBinding {
            target,
            property,
            value,
            ..
        } => {
            let raw = format_reactive_binding(target, property, value, indent_size);
            indent_continuation(&raw, depth, indent_size)
        },
        Stmt::PublicProp {
            is_default,
            target,
            property,
            alias,
            ..
        } => format_public_prop(*is_default, target, property, alias.as_deref()),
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
            let mut header = format_loop_header(var, index_var.as_deref(), iterable, indent_size);
            header.push_str(&format_modifiers(modifiers, None, indent_size));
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
            Some(expr) => {
                let raw = format!("return {}", format_expr_with_indent(expr, indent_size));
                indent_continuation(&raw, depth, indent_size)
            },
            None => "return".to_string(),
        },
        Stmt::Expr {
            expr, modifiers, ..
        } => {
            let raw = format!(
                "{}{}",
                format_expr_with_indent(expr, indent_size),
                format_modifiers(modifiers, None, indent_size)
            );
            indent_continuation(&raw, depth, indent_size)
        },
        Stmt::Config { settings, .. } => {
            let inner = settings
                .iter()
                .map(|prop| format_property_with_indent(prop, indent_size))
                .collect::<Vec<_>>()
                .join(", ");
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

fn format_keyframe_stmt(stmt: &Stmt, depth: usize, indent_size: usize) -> String {
    match stmt {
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
        _ => unreachable!("format_keyframe_stmt called with non-keyframe statement"),
    }
}

fn format_public_prop(
    is_default: bool,
    target: &[TargetSegment],
    property: &str,
    alias: Option<&str>,
) -> String {
    let base = if target.is_empty() {
        property.to_string()
    } else {
        format!("{}.{}", format_target_segments(target, format_expr), property)
    };
    let default_kw = if is_default { "default " } else { "" };
    match alias {
        Some(alias) => format!("pub {default_kw}{base} as {alias}"),
        None => format!("pub {default_kw}{base}"),
    }
}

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
    let display_label = if is_anonymous && label.is_empty() {
        None
    } else {
        Some(label)
    };
    let s = format_actor_like(
        display_label,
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

fn write_cue_header(output: &mut String, header: CueHeaderRef<'_>, indent_size: usize) {
    match header {
        CueHeaderRef::Absolute { time, modifiers } => {
            output.push('#');
            output.push_str(&format_time(time));
            output.push_str(&format_modifiers(modifiers, None, indent_size));
        },
        CueHeaderRef::Relative { offset, modifiers } => {
            output.push_str("#+");
            output.push_str(&format_time(offset));
            output.push_str(&format_modifiers(modifiers, None, indent_size));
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
            output.push_str(&format_modifiers(modifiers, None, indent_size));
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
        write_cue_header(&mut output, header, indent_size);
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
    indent_size: usize,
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
        format_expr_with_indent(value, indent_size),
        format_modifiers(modifiers, easing, indent_size)
    )
}

fn format_body_block(header: &str, body: &[Stmt], depth: usize, indent_size: usize) -> String {
    let body_str = format_stmts_raw(body, depth + 1, indent_size);
    let indent = " ".repeat(indent_size * depth);
    let separator = if header.is_empty() { "" } else { " " };
    if body_str.is_empty() {
        format!("{header}{separator}{{}}")
    } else {
        format!("{header}{separator}{{\n{body_str}\n{indent}}}")
    }
}

fn format_match(
    scrutinee: &Expr,
    arms: &[(MatchPattern, Vec<Stmt>)],
    depth: usize,
    indent_size: usize,
) -> String {
    let arm_pad = " ".repeat(indent_size * (depth + 1));
    let arms_str = arms
        .iter()
        .map(|(pat, stmts)| {
            let body_str = format_stmts_raw(stmts, depth + 2, indent_size);
            if body_str.is_empty() {
                format!("{arm_pad}{} => {{}}", format_match_pat(pat))
            } else {
                format!("{arm_pad}{} => {{\n{body_str}\n{arm_pad}}}", format_match_pat(pat))
            }
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "match {} {{\n{}\n{}}}",
        format_expr_with_indent(scrutinee, indent_size),
        arms_str,
        " ".repeat(indent_size * depth)
    )
}

fn format_reactive_binding(
    target: &[TargetSegment],
    property: &str,
    value: &Expr,
    indent_size: usize,
) -> String {
    format!(
        "{}.{} := {}",
        format_target_segments(target, format_expr),
        property,
        format_expr_with_indent(value, indent_size)
    )
}

fn format_conditional(
    condition: &Expr,
    then_branch: &[Stmt],
    else_branch: Option<&[Stmt]>,
    depth: usize,
    indent_size: usize,
) -> String {
    let header = format!("if {}", format_expr_with_indent(condition, indent_size));
    let mut result = format_body_block(&header, then_branch, depth, indent_size);
    if let Some(body) = else_branch {
        result.push(' ');
        if let [
            Stmt::Conditional {
                condition: next_cond,
                then_branch: next_then,
                else_branch: next_else,
                ..
            },
        ] = body
        {
            result.push_str("else ");
            result.push_str(&format_conditional(
                next_cond,
                next_then,
                next_else.as_deref(),
                depth,
                indent_size,
            ));
        } else {
            result.push_str(&format_body_block("else", body, depth, indent_size));
        }
    }
    result
}

fn format_loop_header(
    var: &LoopPattern,
    index_var: Option<&str>,
    iterable: &Expr,
    indent_size: usize,
) -> String {
    let index = index_var.map(|name| format!(", {name}")).unwrap_or_default();
    format!("for {var}{index} in {}", format_expr_with_indent(iterable, indent_size))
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
        let inner = config
            .iter()
            .map(|prop| format_property_with_indent(prop, indent_size))
            .collect::<Vec<_>>()
            .join(", ");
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

fn format_integrate(
    kind: IntegratorKind,
    pairs: &[VerletPair],
    body: &[IntegrateStmt],
    depth: usize,
    indent_size: usize,
) -> String {
    let header = match kind {
        IntegratorKind::Rk4 => "rk4".to_string(),
        IntegratorKind::Verlet => {
            let pair_str = pairs
                .iter()
                .map(|p| format!("{}: {}", p.position, p.velocity))
                .collect::<Vec<_>>()
                .join(", ");
            format!("verlet ({pair_str})")
        },
    };
    if body.is_empty() {
        return format!("{header} {{}}");
    }
    let inner_indent = " ".repeat((depth + 1) * indent_size);
    let close_indent = " ".repeat(depth * indent_size);
    let mut out = format!("{header} {{\n");
    for stmt in body {
        out.push_str(&inner_indent);
        out.push_str(&format_integrate_stmt(stmt, depth + 1, indent_size));
        out.push('\n');
    }
    out.push_str(&close_indent);
    out.push('}');
    out
}

fn format_integrate_stmt(stmt: &IntegrateStmt, depth: usize, indent_size: usize) -> String {
    match stmt {
        IntegrateStmt::LetDecl { name, value, .. } => {
            format!("let {name} = {}", format_expr(value))
        },
        IntegrateStmt::DerivAssign { target, value, .. } => {
            format!("d({target}) = {}", format_expr(value))
        },
        IntegrateStmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            let cond = format_expr(condition);
            let inner_indent = " ".repeat((depth + 1) * indent_size);
            let close_indent = " ".repeat(depth * indent_size);
            let mut out = format!("if {cond} {{\n");
            for s in then_branch {
                out.push_str(&inner_indent);
                out.push_str(&format_integrate_stmt(s, depth + 1, indent_size));
                out.push('\n');
            }
            out.push_str(&close_indent);
            out.push('}');
            if let Some(eb) = else_branch {
                if eb.len() == 1 && matches!(eb[0], IntegrateStmt::Conditional { .. }) {
                    out.push_str(" else ");
                    out.push_str(&format_integrate_stmt(&eb[0], depth, indent_size));
                } else {
                    out.push_str(" else {\n");
                    for s in eb {
                        out.push_str(&inner_indent);
                        out.push_str(&format_integrate_stmt(s, depth + 1, indent_size));
                        out.push('\n');
                    }
                    out.push_str(&close_indent);
                    out.push('}');
                }
            }
            out
        },
    }
}
