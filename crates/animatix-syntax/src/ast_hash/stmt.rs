//! Statement hashing helpers split out of [`super`] for maintainability.

use crate::ast::{IntegratorKind, Stmt};

use super::helpers::*;
use super::{
    CanonicalHasher, hash_expr, hash_opt_type_annotation, hash_stmts, hash_type_annotation,
};

pub(super) fn hash_eval_stmt<H: CanonicalHasher + ?Sized>(h: &mut H, stmt: &Stmt) {
    match stmt {
        Stmt::StateDecl {
            is_pub,
            name,
            value,
            span: _,
        } => {
            h.tag(0x10);
            h.bool(*is_pub);
            h.str(name);
            hash_expr(h, value);
        },
        Stmt::LetDecl {
            is_pub,
            name,
            value,
            span: _,
        } => {
            h.tag(0x11);
            h.bool(*is_pub);
            h.str(name);
            hash_expr(h, value);
        },
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            modifiers,
            easing,
            value_span: _,
            span: _,
        } => {
            h.tag(0x12);
            hash_target_segments(h, target);
            h.str(property);
            hash_assign_op(h, *op);
            hash_expr(h, value);
            hash_modifiers(h, modifiers);
            hash_opt_easing(h, easing.as_ref());
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            span: _,
        } => {
            h.tag(0x13);
            hash_expr(h, condition);
            hash_stmts(h, then_branch);
            hash_opt(h, else_branch.as_deref(), hash_stmts);
        },
        Stmt::Block {
            body,
            instance_scope,
            span: _,
        } => {
            h.tag(0x14);
            hash_stmts(h, body);
            hash_opt(h, instance_scope.as_ref(), hash_instance_scope);
        },
        Stmt::Return { value, span: _ } => {
            h.tag(0x15);
            hash_opt(h, value.as_ref(), hash_expr);
        },
        Stmt::Expr {
            expr,
            modifiers,
            span: _,
        } => {
            h.tag(0x16);
            hash_expr(h, expr);
            hash_modifiers(h, modifiers);
        },
        Stmt::Match {
            scrutinee,
            arms,
            span: _,
        } => {
            h.tag(0x17);
            hash_expr(h, scrutinee);
            h.usize(arms.len());
            for (pat, body) in arms {
                hash_match_pattern(h, pat);
                hash_stmts(h, body);
            }
        },
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            modifiers,
            span: _,
        } => {
            h.tag(0x18);
            hash_loop_pattern(h, var);
            hash_opt_str(h, index_var.as_deref());
            hash_expr(h, iterable);
            hash_modifiers(h, modifiers);
            hash_stmts(h, body);
        },
        Stmt::Evolve {
            modifiers,
            body,
            span: _,
        } => {
            h.tag(0x19);
            hash_modifiers(h, modifiers);
            hash_stmts(h, body);
        },
        Stmt::PoseDecl {
            name,
            initial,
            variants,
            span: _,
        } => {
            h.tag(0x1b);
            h.str(name);
            h.str(initial);
            h.usize(variants.len());
            for v in variants {
                h.str(&v.name);
                hash_stmts(h, &v.body);
            }
        },
        Stmt::OnEvent {
            event,
            target,
            body,
            span: _,
        } => {
            h.tag(0x1c);
            h.str(event.as_str());
            hash_target_segments(h, target);
            hash_stmts(h, body);
        },
        Stmt::Integrate {
            kind,
            pairs,
            body,
            span: _,
        } => {
            h.tag(0x1a);
            h.tag(match kind {
                IntegratorKind::Rk4 => 0x01,
                IntegratorKind::Verlet => 0x02,
            });
            h.usize(pairs.len());
            for pair in pairs {
                h.str(&pair.position);
                h.str(&pair.velocity);
            }
            hash_integrate_stmts(h, body);
        },
        _ => unreachable!("dispatched from exhaustive hash_stmt"),
    }
}

pub(super) fn hash_timeline_stmt<H: CanonicalHasher + ?Sized>(h: &mut H, stmt: &Stmt) {
    match stmt {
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
            span: _,
        } => {
            h.tag(0x1A);
            h.bool(*is_pub);
            h.bool(*is_anonymous);
            h.str(label);
            hash_opt(h, array_index.as_ref(), hash_expr);
            h.str(ty);
            hash_positional_args(h, positional_args);
            hash_properties(h, props);
            hash_modifiers(h, modifiers);
            hash_inline_items(h, children);
        },
        Stmt::TypeAlias {
            is_pub,
            name,
            annotation,
            span: _,
        } => {
            h.tag(0x1B);
            h.bool(*is_pub);
            h.str(name);
            hash_type_annotation(h, annotation);
        },
        Stmt::Import {
            path,
            alias,
            span: _,
        } => {
            h.tag(0x1C);
            h.str(path);
            hash_opt_str(h, alias.as_deref());
        },
        Stmt::Keyframe {
            time,
            modifiers,
            cue_group,
            body,
            span: _,
        } => {
            h.tag(0x1D);
            hash_time(h, time);
            hash_keyframe_tail(h, modifiers, cue_group.as_deref(), body);
        },
        Stmt::RelativeKeyframe {
            offset,
            modifiers,
            cue_group,
            body,
            span: _,
        } => {
            h.tag(0x1E);
            hash_time(h, offset);
            hash_keyframe_tail(h, modifiers, cue_group.as_deref(), body);
        },
        Stmt::RelativeEndKeyframe {
            offset,
            negative,
            modifiers,
            cue_group,
            body,
            span: _,
        } => {
            h.tag(0x1F);
            hash_opt(h, offset.as_ref(), hash_time);
            h.bool(*negative);
            hash_keyframe_tail(h, modifiers, cue_group.as_deref(), body);
        },
        Stmt::Sequence { body, span: _ } => {
            h.tag(0x40);
            hash_stmts(h, body);
        },
        Stmt::Stagger {
            modifiers,
            body,
            span: _,
        } => {
            h.tag(0x41);
            hash_modifiers(h, modifiers);
            hash_stmts(h, body);
        },
        Stmt::Always { body, span: _ } => {
            h.tag(0x42);
            hash_stmts(h, body);
        },
        _ => unreachable!("dispatched from exhaustive hash_stmt"),
    }
}

pub(super) fn hash_decl_and_scene_stmt<H: CanonicalHasher + ?Sized>(h: &mut H, stmt: &Stmt) {
    match stmt {
        Stmt::ReactiveBinding {
            target,
            property,
            value,
            value_span: _,
            span: _,
        } => {
            h.tag(0x43);
            hash_target_segments(h, target);
            h.str(property);
            hash_expr(h, value);
        },
        Stmt::PublicProp {
            is_default,
            target,
            property,
            alias,
            owner,
            span: _,
        } => {
            h.tag(0x44);
            h.bool(*is_default);
            hash_target_segments(h, target);
            h.str(property);
            hash_opt_str(h, alias.as_deref());
            hash_target_segments(h, owner);
        },
        Stmt::ComponentDef(def, _) => {
            h.tag(0x45);
            hash_component_def(h, def);
        },
        Stmt::FnDecl {
            is_pub,
            name,
            params,
            return_type,
            body,
            span: _,
        } => {
            h.tag(0x46);
            h.bool(*is_pub);
            h.str(name);
            hash_param_defs(h, params);
            hash_opt_type_annotation(h, return_type.as_ref());
            hash_stmts(h, body);
        },
        Stmt::Config { settings, span: _ } => {
            h.tag(0x47);
            hash_properties(h, settings);
        },
        Stmt::Scene {
            name,
            config,
            body,
            span: _,
        } => {
            h.tag(0x48);
            h.str(name);
            hash_properties(h, config);
            hash_stmts(h, body);
        },
        Stmt::Play {
            scene_name,
            transition,
            span: _,
        } => {
            h.tag(0x49);
            h.str(scene_name);
            hash_opt(h, transition.as_ref(), hash_transition);
        },
        Stmt::Step { index, span: _ } => {
            h.tag(0x4A);
            hash_opt(h, index.as_ref(), |h, idx| h.u64(*idx));
        },
        _ => unreachable!("dispatched from exhaustive hash_stmt"),
    }
}
