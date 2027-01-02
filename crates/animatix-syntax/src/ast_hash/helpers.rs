//! Sub-node canonical hashing helpers split out of [`super`].

use crate::ast::{
    AssignOp, BinaryOp, ComponentDef, CueGroup, CueHeader, Expr, InlineItem, InstanceScope,
    IntegrateStmt, LoopPattern, MatchPattern, Modifier, ParamDef, PlanBody, PositionalArg,
    Property, Stmt, TargetSegment, Time, Transition, UnaryOp,
};
use crate::easing::Easing;
use crate::module::FnTemplate;

use super::{
    CanonicalHasher, hash_easing, hash_expr, hash_modifier, hash_opt_type_annotation,
    hash_param_def, hash_stmts,
};

pub(super) fn hash_keyframe_tail<H: CanonicalHasher + ?Sized>(
    h: &mut H,
    modifiers: &[Modifier],
    cue_group: Option<&CueGroup>,
    body: &[Stmt],
) {
    hash_modifiers(h, modifiers);
    hash_opt(h, cue_group, hash_cue_group);
    hash_stmts(h, body);
}

pub(super) fn hash_opt<H: CanonicalHasher + ?Sized, T: ?Sized>(
    h: &mut H,
    opt: Option<&T>,
    f: impl FnOnce(&mut H, &T),
) {
    match opt {
        Some(v) => {
            h.tag(1);
            f(h, v);
        },
        None => h.tag(0),
    }
}

pub(super) fn hash_opt_str<H: CanonicalHasher + ?Sized>(h: &mut H, s: Option<&str>) {
    hash_opt(h, s, |h, v| h.str(v));
}

pub(super) fn hash_strings<H: CanonicalHasher + ?Sized>(h: &mut H, items: &[String]) {
    h.usize(items.len());
    for s in items {
        h.str(s);
    }
}

pub(super) fn hash_exprs<H: CanonicalHasher + ?Sized>(h: &mut H, exprs: &[Expr]) {
    h.usize(exprs.len());
    for expr in exprs {
        hash_expr(h, expr);
    }
}

pub(super) fn hash_modifiers<H: CanonicalHasher + ?Sized>(h: &mut H, modifiers: &[Modifier]) {
    h.usize(modifiers.len());
    for m in modifiers {
        hash_modifier(h, m);
    }
}

pub(super) fn hash_param_defs<H: CanonicalHasher + ?Sized>(h: &mut H, params: &[ParamDef]) {
    h.usize(params.len());
    for p in params {
        hash_param_def(h, p);
    }
}

pub(super) fn hash_positional_args<H: CanonicalHasher + ?Sized>(h: &mut H, args: &[PositionalArg]) {
    h.usize(args.len());
    for PositionalArg { value, span: _ } in args {
        hash_expr(h, value);
    }
}

pub(super) fn hash_properties<H: CanonicalHasher + ?Sized>(h: &mut H, props: &[Property]) {
    h.usize(props.len());
    for Property {
        name,
        value,
        value_span: _,
        trailing_comment: _,
    } in props
    {
        h.str(name);
        hash_expr(h, value);
    }
}

pub(super) fn hash_target_segments<H: CanonicalHasher + ?Sized>(
    h: &mut H,
    target: &[TargetSegment],
) {
    h.usize(target.len());
    for seg in target {
        hash_target_segment(h, seg);
    }
}

pub(super) fn hash_target_segment<H: CanonicalHasher + ?Sized>(h: &mut H, seg: &TargetSegment) {
    match seg {
        TargetSegment::Static(s) => {
            h.tag(0);
            h.str(s);
        },
        TargetSegment::Indexed { base, index } => {
            h.tag(1);
            h.str(base);
            hash_expr(h, index);
        },
        TargetSegment::Wildcard { base } => {
            h.tag(2);
            h.str(base);
        },
        TargetSegment::Slice { base, start, end } => {
            h.tag(3);
            h.str(base);
            hash_expr(h, start);
            hash_expr(h, end);
        },
    }
}

pub(super) fn hash_assign_op<H: CanonicalHasher + ?Sized>(h: &mut H, op: AssignOp) {
    h.tag(match op {
        AssignOp::Set => 0,
        AssignOp::AddAssign => 1,
        AssignOp::SubAssign => 2,
        AssignOp::MulAssign => 3,
    });
}

pub(super) fn hash_binary_op<H: CanonicalHasher + ?Sized>(h: &mut H, op: &BinaryOp) {
    h.tag(match op {
        BinaryOp::Add => 0,
        BinaryOp::Sub => 1,
        BinaryOp::Mul => 2,
        BinaryOp::Div => 3,
        BinaryOp::Mod => 4,
        BinaryOp::Pow => 5,
        BinaryOp::Eq => 6,
        BinaryOp::Neq => 7,
        BinaryOp::Lt => 8,
        BinaryOp::Gt => 9,
        BinaryOp::Lte => 10,
        BinaryOp::Gte => 11,
        BinaryOp::And => 12,
        BinaryOp::Or => 13,
    });
}

pub(super) fn hash_unary_op<H: CanonicalHasher + ?Sized>(h: &mut H, op: &UnaryOp) {
    h.tag(match op {
        UnaryOp::Neg => 0,
        UnaryOp::Not => 1,
        UnaryOp::Ref => 2,
    });
}

pub(super) fn hash_opt_easing<H: CanonicalHasher + ?Sized>(h: &mut H, easing: Option<&Easing>) {
    hash_opt(h, easing, hash_easing);
}

pub(super) fn hash_loop_pattern<H: CanonicalHasher + ?Sized>(h: &mut H, pat: &LoopPattern) {
    match pat {
        LoopPattern::Single(name) => {
            h.tag(0);
            h.str(name);
        },
        LoopPattern::Tuple(names) => {
            h.tag(1);
            hash_strings(h, names);
        },
    }
}

pub(super) fn hash_match_pattern<H: CanonicalHasher + ?Sized>(h: &mut H, pat: &MatchPattern) {
    match pat {
        MatchPattern::Wildcard => h.tag(0),
        MatchPattern::Num(n) => {
            h.tag(1);
            h.f64(*n);
        },
        MatchPattern::Str(s) => {
            h.tag(2);
            h.str(s);
        },
        MatchPattern::Bool(b) => {
            h.tag(3);
            h.bool(*b);
        },
        MatchPattern::Range(a, b) => {
            h.tag(4);
            hash_match_pattern(h, a);
            hash_match_pattern(h, b);
        },
        MatchPattern::Or(pats) => {
            h.tag(5);
            h.usize(pats.len());
            for p in pats {
                hash_match_pattern(h, p);
            }
        },
        MatchPattern::Tuple(pats) => {
            h.tag(6);
            h.usize(pats.len());
            for p in pats {
                hash_match_pattern(h, p);
            }
        },
    }
}

pub(super) fn hash_time<H: CanonicalHasher + ?Sized>(h: &mut H, time: &Time) {
    match time {
        Time::Seconds(s) => {
            h.tag(0);
            h.f64(*s);
        },
        Time::Milliseconds(ms) => {
            h.tag(1);
            h.u64(*ms);
        },
        Time::Beats(b) => {
            h.tag(2);
            h.f64(*b);
        },
        Time::Expression(expr) => {
            h.tag(3);
            hash_expr(h, expr);
        },
        Time::SpeechMarker {
            track,
            marker,
            offset_ms,
        } => {
            h.tag(4);
            h.str(track);
            h.str(marker);
            h.i64(*offset_ms);
        },
        Time::SpeechWord {
            track,
            word,
            occurrence,
            offset_ms,
        } => {
            h.tag(5);
            h.str(track);
            h.str(word);
            h.usize(*occurrence);
            h.i64(*offset_ms);
        },
    }
}

pub(super) fn hash_cue_header<H: CanonicalHasher + ?Sized>(h: &mut H, header: &CueHeader) {
    match header {
        CueHeader::Absolute { time, modifiers } => {
            h.tag(0);
            hash_time(h, time);
            hash_modifiers(h, modifiers);
        },
        CueHeader::Relative { offset, modifiers } => {
            h.tag(1);
            hash_time(h, offset);
            hash_modifiers(h, modifiers);
        },
        CueHeader::RelativeEnd {
            offset,
            negative,
            modifiers,
        } => {
            h.tag(2);
            hash_opt(h, offset.as_ref(), hash_time);
            h.bool(*negative);
            hash_modifiers(h, modifiers);
        },
    }
}

pub(super) fn hash_cue_group<H: CanonicalHasher + ?Sized>(h: &mut H, group: &CueGroup) {
    h.usize(group.preceding.len());
    for header in &group.preceding {
        hash_cue_header(h, header);
    }
    hash_strings(h, &group.names);
}

pub(super) fn hash_inline_items<H: CanonicalHasher + ?Sized>(h: &mut H, items: &[InlineItem]) {
    h.usize(items.len());
    for item in items {
        hash_inline_item(h, item);
    }
}

pub(super) fn hash_inline_item<H: CanonicalHasher + ?Sized>(h: &mut H, item: &InlineItem) {
    match item {
        InlineItem::Anonymous {
            ty,
            positional_args,
            props,
            modifiers,
            children,
        } => {
            h.tag(0);
            h.str(ty);
            hash_positional_args(h, positional_args);
            hash_properties(h, props);
            hash_modifiers(h, modifiers);
            hash_inline_items(h, children);
        },
        InlineItem::Labeled {
            label,
            span: _,
            array_index,
            ty,
            positional_args,
            props,
            modifiers,
            children,
        } => {
            h.tag(1);
            h.str(label);
            hash_opt(h, array_index.as_ref(), hash_expr);
            h.str(ty);
            hash_positional_args(h, positional_args);
            hash_properties(h, props);
            hash_modifiers(h, modifiers);
            hash_inline_items(h, children);
        },
        InlineItem::ForLoop {
            var,
            index_var,
            iterable,
            body,
            span: _,
        } => {
            h.tag(2);
            hash_loop_pattern(h, var);
            hash_opt_str(h, index_var.as_deref());
            hash_expr(h, iterable);
            hash_inline_items(h, body);
        },
        InlineItem::ComponentBody(stmts) => {
            h.tag(3);
            hash_stmts(h, stmts);
        },
        InlineItem::SlotMarker { modifiers } => {
            h.tag(4);
            hash_modifiers(h, modifiers);
        },
        InlineItem::SlotFill {
            slot,
            modifiers,
            items,
        } => {
            h.tag(5);
            h.str(slot);
            hash_modifiers(h, modifiers);
            hash_inline_items(h, items);
        },
        InlineItem::Expr(expr, _) => {
            h.tag(6);
            hash_expr(h, expr);
        },
        InlineItem::LetDecl { name, value, .. } => {
            h.tag(7);
            h.str(name);
            hash_expr(h, value);
        },
    }
}

pub(super) fn hash_component_def<H: CanonicalHasher + ?Sized>(h: &mut H, def: &ComponentDef) {
    let ComponentDef {
        is_pub,
        name,
        params,
        body,
    } = def;
    h.bool(*is_pub);
    h.str(name);
    hash_param_defs(h, params);
    hash_stmts(h, body);
}

pub(super) fn hash_instance_scope<H: CanonicalHasher + ?Sized>(h: &mut H, scope: &InstanceScope) {
    let InstanceScope {
        label,
        index,
        index_position,
        prologue_len,
    } = scope;
    h.str(label);
    hash_expr(h, index);
    h.usize(*index_position);
    h.usize(*prologue_len);
}

pub(super) fn hash_transition<H: CanonicalHasher + ?Sized>(h: &mut H, transition: &Transition) {
    let Transition {
        id,
        duration_ms,
        easing,
    } = transition;
    h.str(id);
    h.u64(*duration_ms);
    hash_easing(h, easing);
}

pub(super) fn hash_plan_body<H: CanonicalHasher + ?Sized>(h: &mut H, plan: &PlanBody) {
    let PlanBody {
        statements,
        instance_methods,
    } = plan;
    hash_stmts(h, statements);
    let mut actors: Vec<&String> = instance_methods.keys().collect();
    actors.sort();
    h.usize(actors.len());
    for actor in actors {
        h.str(actor);
        let methods = &instance_methods[actor];
        let mut fn_names: Vec<&String> = methods.keys().collect();
        fn_names.sort();
        h.usize(fn_names.len());
        for fn_name in fn_names {
            h.str(fn_name);
            hash_fn_template(h, &methods[fn_name]);
        }
    }
}

pub(super) fn hash_fn_template<H: CanonicalHasher + ?Sized>(h: &mut H, tpl: &FnTemplate) {
    let FnTemplate {
        params,
        return_type,
        body,
        is_pub,
        definition_path,
        span: _,
        instance_index,
        component_captures,
    } = tpl;
    h.bool(*is_pub);
    h.str(&definition_path.to_string_lossy());
    hash_param_defs(h, params);
    hash_opt_type_annotation(h, return_type.as_ref());
    hash_stmts(h, body);
    hash_opt(h, instance_index.as_ref(), hash_expr);
    hash_strings(h, component_captures);
}

pub(super) fn hash_integrate_stmts<H: CanonicalHasher + ?Sized>(
    h: &mut H,
    stmts: &[IntegrateStmt],
) {
    h.usize(stmts.len());
    for stmt in stmts {
        match stmt {
            IntegrateStmt::LetDecl {
                name,
                value,
                span: _,
            } => {
                h.tag(0x01);
                h.str(name);
                hash_expr(h, value);
            },
            IntegrateStmt::DerivAssign {
                target,
                value,
                span: _,
            } => {
                h.tag(0x02);
                h.str(target);
                hash_expr(h, value);
            },
            IntegrateStmt::Conditional {
                condition,
                then_branch,
                else_branch,
                span: _,
            } => {
                h.tag(0x03);
                hash_expr(h, condition);
                hash_integrate_stmts(h, then_branch);
                h.bool(else_branch.is_some());
                if let Some(eb) = else_branch {
                    hash_integrate_stmts(h, eb);
                }
            },
        }
    }
}
