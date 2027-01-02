use super::registry::{BuiltinAction, CallableDescriptor};
use crate::diagnostics::Diagnostic;
use crate::easing::Easing;
use crate::timeline::Timeline;
use crate::timeline::actions::BuiltinInvocation;
use crate::timeline::property_track::TrackAccessor;

/// Apply the common fade-out opacity keyframes used by `fade_out` and `remove`.
pub(super) fn apply_fade_out_opacity(
    timeline: &mut Timeline,
    id: crate::timeline::EntityId,
    timing: &super::ActionTiming,
    seed_start: bool,
) {
    let style = std::sync::Arc::make_mut(&mut timeline.world).style_mut(id);
    let start_opacity = style.opacity.get(timing.t_start_ms, 1.0);
    if seed_start {
        style
            .opacity
            .ensure(1.0)
            .add_keyframe(timing.t_start_ms, start_opacity, Easing::Linear);
    } else if timing.delay_ms > 0.0 && timing.t_start_ms > 0 {
        let guard_time = timing.t_start_ms.saturating_sub(1);
        super::ensure_guard_keyframe(&mut style.opacity, guard_time, 1.0);
    }
    style.opacity.ensure(1.0).add_keyframe(timing.t_end_ms, 0.0, timing.easing);
}

/// Fades out the target by animating its overall opacity to 0.
pub struct FadeOut;

impl BuiltinAction for FadeOut {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::FadeOut.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        super::for_each_action_target(
            action,
            time_ms,
            timeline,
            diagnostics,
            |timeline, target, id, timing, diagnostics| {
                if !super::ensure_target_exists(timeline, target, &action.verb, diagnostics, None) {
                    return;
                }
                apply_fade_out_opacity(timeline, id, timing, timing.duration_ms > 0.0);
            },
        );
    }
}

/// Animates an actor out using its inherited `default_exit` choreography (falling back to `fade_out`).
pub struct Exit;

impl BuiltinAction for Exit {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::Exit.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let targets = action.targets.clone();
        for target in &targets {
            if !super::ensure_target_exists(timeline, target, &action.verb, diagnostics, None) {
                continue;
            }
            let Some(resolved) = super::resolve_action_target(timeline, target) else {
                continue;
            };
            let Some(id) = timeline.world.get_id(&resolved) else {
                continue;
            };
            let (verb, default_dur, default_ease) =
                timeline.world.default_exit(id).unwrap_or(("fade_out", 260.0, Easing::EaseIn));
            let mut mods = action.modifiers.clone();
            let has_dur = mods.iter().any(|m| {
                m.name.as_deref() == Some("duration")
                    || (m.name.is_none()
                        && crate::timeline::timing::duration_expr_to_ms(&m.value).is_some())
            });
            if !has_dur {
                mods.push(crate::ast::Modifier {
                    name: Some("duration".to_string()),
                    value: crate::ast::Expr::Duration(default_dur / 1000.0),
                });
            }
            let has_ease = mods.iter().any(|m| {
                m.name.as_deref() == Some("ease")
                    || (m.name.is_none() && crate::easing::parse_easing_expr(&m.value).is_some())
            });
            if !has_ease {
                mods.push(crate::ast::Modifier {
                    name: Some("ease".to_string()),
                    value: crate::timeline::timing::easing_to_expr(default_ease),
                });
            }
            let delegated = BuiltinInvocation {
                verb: verb.to_string(),
                targets: vec![resolved.clone()],
                target_index: vec![None],
                target_index_position: vec![None],
                args: vec![],
                modifiers: mods,
                byte_span: action.byte_span,
            };
            if let Some(kind) = animatix_core::builtins::callable::TimelineBuiltin::from_name(verb)
            {
                kind.execute(&delegated, time_ms, timeline, diagnostics);
            }
        }
    }
}

/// Animates all direct children of a container out using their inherited exit transitions.
pub struct Clear;

impl BuiltinAction for Clear {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::Clear.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let stagger_ms = action
            .modifiers
            .iter()
            .find_map(|m| {
                if matches!(m.name.as_deref(), Some("stagger" | "each")) {
                    crate::timeline::timing::duration_expr_to_ms(&m.value)
                } else {
                    None
                }
            })
            .unwrap_or(0.0);
        let base_mods: Vec<crate::ast::Modifier> = action
            .modifiers
            .iter()
            .filter(|m| !matches!(m.name.as_deref(), Some("stagger" | "each")))
            .cloned()
            .collect();
        let containers = action.targets.clone();
        for container in &containers {
            if !super::ensure_target_exists(timeline, container, &action.verb, diagnostics, None) {
                continue;
            }
            let Some(resolved) = super::resolve_action_target(timeline, container) else {
                continue;
            };
            let children: Vec<String> =
                timeline.child_labels(&resolved).map(str::to_string).collect();
            for (idx, child) in children.into_iter().enumerate() {
                let child_time = time_ms + stagger_ms * (idx as f64);
                let delegated = BuiltinInvocation {
                    verb: "exit".to_string(),
                    targets: vec![child],
                    target_index: vec![None],
                    target_index_position: vec![None],
                    args: vec![],
                    modifiers: base_mods.clone(),
                    byte_span: action.byte_span,
                };
                Exit.execute(&delegated, child_time, timeline, diagnostics);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::text_decl_with;
    use super::*;
    use crate::ast::{Expr, Modifier, Stmt, Time};

    #[test]
    fn fade_out_animates_opacity_to_zero() {
        let ast = vec![Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            modifiers: vec![],
            body: vec![
                text_decl_with("headline", "Bye"),
                crate::timeline::actions::test_support::invocation_stmt(
                    BuiltinInvocation {
                        verb: "fade_out".to_string(),
                        targets: vec!["headline".to_string()],
                        args: vec![],
                        modifiers: vec![Modifier {
                            name: None,
                            value: Expr::Ident("1s".to_string()),
                        }],
                        byte_span: None,
                        target_index: vec![],
                        target_index_position: vec![],
                    },
                    None,
                ),
            ],
            span: None,
        }];

        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
        let headline_id = report.output.world.get_id("headline").expect("headline id");
        let style = report.output.world.style(headline_id);

        assert_eq!(style.opacity.get(0, 1.0), 1.0);
        assert!(style.opacity.get(500, 1.0) < 1.0);
        assert!(style.opacity.get(500, 1.0) > 0.0);
        assert_eq!(style.opacity.get(1000, 1.0), 0.0);
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn fade_out_targets_backdrop_container_without_ghosting_or_double_fade() {
        let source = concat!(
            "#0s\n",
            "stage: Group {\n",
            "  card: Col, backdrop: true {\n",
            "    title: Text(\"Hello\")\n",
            "  }\n",
            "}\n",
            "#0s\n",
            "fade_out(stage) [1s, linear]\n",
        );
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "parse errors: {errors:?}");
        let timeline = Timeline::build(&ast.expect("ast"));
        let card_id = timeline.world.get_id("card").expect("card");
        let title_id = timeline.world.get_id("title").expect("title");

        let card_mid = timeline.world.style(card_id).opacity.get(500, 1.0);
        let card_end = timeline.world.style(card_id).opacity.get(1000, 1.0);
        let title_mid = timeline.world.style(title_id).opacity.get(500, 1.0);

        assert!(
            (card_mid - 0.5).abs() < 1e-4,
            "expected card opacity 0.5 at 500ms, got {card_mid}"
        );
        assert!(card_end.abs() < 1e-4, "expected card opacity 0.0 at 1000ms, got {card_end}");
        assert!(
            (title_mid - 1.0).abs() < 1e-4,
            "expected child local opacity to remain 1.0 (avoiding double-fade), got {title_mid}"
        );
    }
}
