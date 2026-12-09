use super::registry::{BuiltinAction, CallableDescriptor};
use crate::diagnostics::Diagnostic;
use crate::easing::Easing;
use crate::timeline::Timeline;
use crate::timeline::actions::BuiltinInvocation;
use crate::timeline::property_track::TrackAccessor;

/// Wipes in vector targets by animating stroke progress and fill opacity together.
pub struct WipeIn;

impl BuiltinAction for WipeIn {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::WipeIn.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let timing =
            super::ActionTiming::parse_excluding(action, &["direction"], time_ms, diagnostics);
        let duration_ms = timing.duration_ms;
        let delay_ms = timing.delay_ms;
        let easing = timing.easing;
        let t_start_ms = timing.t_start_ms;
        let t_end_ms = timing.t_end_ms;

        for target in &action.targets {
            if !super::ensure_vector_reveal_target(
                timeline,
                target,
                &action.verb,
                diagnostics,
                None,
            ) {
                continue;
            }

            let Some(id) = timeline.world.get_id(target) else {
                continue;
            };
            let is_text = super::reveal::is_text_like(timeline, id);
            let style = timeline.world.style.get_mut(id);

            if !is_text && delay_ms > 0.0 && duration_ms == 0.0 && t_start_ms > 0 {
                let guard_time = t_start_ms.saturating_sub(1);
                super::ensure_guard_keyframe(&mut style.stroke_progress, guard_time, 1.0);
                super::ensure_guard_keyframe(&mut style.fill_opacity, guard_time, 1.0);
            }

            // Lift seeded opacity: the vector wipe animates progress and fill, not node opacity.
            let meta = timeline
                .world
                .meta
                .get_or_insert_with(id, crate::timeline::world::EntityMeta::default);
            let was_hidden = meta.hidden_by_default;
            // A text wipe reveals by geometry at the settled opacity.
            let opacity_end = if is_text {
                if t_start_ms > 0 && (was_hidden || style.opacity.get(t_start_ms, 1.0) == 0.0) {
                    super::ensure_guard_keyframe(&mut style.opacity, t_start_ms - 1, 1.0);
                }
                t_start_ms
            } else {
                t_end_ms
            };
            super::lift_hidden_by_default(style, meta, t_start_ms, opacity_end, easing);
            if !was_hidden {
                // Explicit zero is also a reveal seed, even without hidden-by-default.
                super::reveal_authored_zero_opacity(style, t_start_ms, opacity_end, easing);
            }

            if is_text {
                let text = timeline.world.ensure_text(id);
                super::reveal::set_text_wipe_direction(text, &action.modifiers, t_start_ms);
                super::reveal::set_text_reveal(text, &timing, true, true);
                continue;
            }

            // Keep the authored fill endpoint; a stroke-only Path must stay unfilled.
            let authored_fill = style.fill_opacity.get(t_start_ms, 1.0);

            style.stroke_progress.ensure(1.0).add_keyframe(t_start_ms, 0.0, Easing::Linear);
            style.fill_opacity.ensure(1.0).add_keyframe(t_start_ms, 0.0, Easing::Linear);

            style.stroke_progress.ensure(1.0).add_keyframe(t_end_ms, 1.0, easing);
            style.fill_opacity.ensure(1.0).add_keyframe(t_end_ms, authored_fill, easing);
        }
    }
}

/// Fade from zero to the authored opacity (or full opacity for a zero seed).
pub struct FadeIn;

impl BuiltinAction for FadeIn {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::FadeIn.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let timing = super::ActionTiming::parse(action, time_ms, diagnostics);
        let duration_ms = timing.duration_ms;
        let delay_ms = timing.delay_ms;
        let easing = timing.easing;
        let t_start_ms = timing.t_start_ms;
        let t_end_ms = timing.t_end_ms;

        for target in &action.targets {
            if !super::ensure_target_exists(timeline, target, &action.verb, diagnostics, None) {
                continue;
            }

            if delay_ms > 0.0 && duration_ms == 0.0 && t_start_ms > 0 {
                let guard_time = t_start_ms.saturating_sub(1);
                if let Some(id) = timeline.world.get_id(target) {
                    let style = timeline.world.style_mut(id);
                    super::ensure_guard_keyframe(&mut style.opacity, guard_time, 1.0);
                }
            }

            // Use the lift to clear hidden-by-default for later actions/diagnostics,
            // including hidden descendants such as Graph-hosted PlotCurves (probe 010).
            let target_id = timeline.world.get_id(target).expect("validated action target");
            let was_hidden =
                timeline.world.meta.get(target_id).is_some_and(|m| m.hidden_by_default);
            if timeline.world.geometry(target_id).projection.is_some() {
                // A projected actor or Space3D supplies one opacity ramp for
                // its composed contents. Reveal seeded descendants at the
                // start so their local opacity does not multiply that ramp.
                let children: Vec<_> = timeline.child_labels(target).map(str::to_owned).collect();
                for child in children {
                    super::lift_hidden_by_default_subtree(
                        timeline,
                        &child,
                        t_start_ms,
                        t_start_ms,
                        Easing::Linear,
                    );
                }
                let style = timeline.world.style.get_mut(target_id);
                let meta = timeline
                    .world
                    .meta
                    .get_or_insert_with(target_id, crate::timeline::world::EntityMeta::default);
                super::lift_hidden_by_default(style, meta, t_start_ms, t_end_ms, easing);
            } else {
                super::lift_hidden_by_default_subtree(
                    timeline, target, t_start_ms, t_end_ms, easing,
                );
            }
            if !was_hidden {
                let style = timeline.world.style_mut(target_id);
                // Only explicit zero is a reveal seed; otherwise settle on authored opacity.
                let end_opacity = super::entrance_opacity_target(style, t_start_ms);
                style.opacity.ensure(1.0).add_keyframe(t_start_ms, 0.0, Easing::Linear);

                style.opacity.ensure(1.0).add_keyframe(t_end_ms, end_opacity, easing);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::text_decl;
    use super::*;
    use crate::ast::{Expr, Modifier, Property, Stmt, Time};
    use crate::diagnostics::DiagnosticCode;

    fn rect_decl(label: &str) -> Stmt {
        Stmt::ActorDecl {
            is_pub: false,
            is_anonymous: false,
            label: label.to_string(),
            array_index: None,
            ty: "Rect".to_string(),
            positional_args: vec![],
            props: vec![
                Property {
                    name: "size".to_string(),
                    value: Expr::Tuple(vec![Expr::Num(160.0), Expr::Num(80.0)]),
                    value_span: None,
                    trailing_comment: None,
                },
                Property {
                    name: "at".to_string(),
                    value: Expr::Tuple(vec![Expr::Num(320.0), Expr::Num(240.0)]),
                    value_span: None,
                    trailing_comment: None,
                },
            ],
            modifiers: vec![],
            children: vec![],
            span: None,
        }
    }

    fn action_stmt(verb: &str, target: &str, duration_s: f64) -> Stmt {
        crate::timeline::actions::test_support::invocation_stmt(
            BuiltinInvocation {
                verb: verb.to_string(),
                targets: vec![target.to_string()],
                args: vec![],
                modifiers: vec![Modifier {
                    name: None,
                    value: Expr::Ident(format!("{duration_s}s")),
                }],
                byte_span: None,
                target_index: vec![],
                target_index_position: vec![],
            },
            None,
        )
    }

    #[test]
    fn fade_in_animates_text_opacity() {
        let ast = vec![Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            modifiers: vec![],
            body: vec![
                Stmt::ActorDecl {
                    is_pub: false,
                    is_anonymous: false,
                    label: "headline".to_string(),
                    array_index: None,
                    ty: "Text".to_string(),
                    positional_args: vec![],
                    props: vec![
                        Property {
                            name: "text".to_string(),
                            value: Expr::Str("Hello".to_string()),
                            value_span: None,
                            trailing_comment: None,
                        },
                        Property {
                            name: "font_size".to_string(),
                            value: Expr::Num(32.0),
                            value_span: None,
                            trailing_comment: None,
                        },
                        Property {
                            name: "at".to_string(),
                            value: Expr::Tuple(vec![Expr::Num(320.0), Expr::Num(180.0)]),
                            value_span: None,
                            trailing_comment: None,
                        },
                    ],
                    modifiers: vec![],
                    children: vec![],
                    span: None,
                },
                crate::timeline::actions::test_support::invocation_stmt(
                    BuiltinInvocation {
                        verb: "fade_in".to_string(),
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

        assert_eq!(style.opacity.get(0, 1.0), 0.0);
        assert!(style.opacity.get(500, 1.0) > 0.0);
        assert_eq!(style.opacity.get(1000, 1.0), 1.0);
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn wipe_in_animates_stroke_and_fill_together() {
        let ast = vec![Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            modifiers: vec![],
            body: vec![rect_decl("panel"), action_stmt("wipe_in", "panel", 1.0)],
            span: None,
        }];

        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
        let panel_id = report.output.world.get_id("panel").expect("panel id");
        let style = report.output.world.style(panel_id);

        assert_eq!(style.stroke_progress.get(0, 1.0), 0.0);
        assert_eq!(style.fill_opacity.get(0, 1.0), 0.0);
        assert!(style.stroke_progress.get(500, 1.0) > 0.0);
        assert!(style.fill_opacity.get(500, 1.0) > 0.0);
        assert_eq!(style.stroke_progress.get(1000, 1.0), 1.0);
        assert_eq!(style.fill_opacity.get(1000, 1.0), 1.0);
        assert!(report.diagnostics.is_empty());
    }

    /// A rect declared inside a keyframe, so its opacity is not hidden-by-default.
    fn rect_decl_with_opacity(label: &str, opacity: f64) -> Stmt {
        let mut decl = rect_decl(label);
        if let Stmt::ActorDecl { props, .. } = &mut decl {
            props.push(Property {
                name: "opacity".to_string(),
                value: Expr::Num(opacity),
                value_span: None,
                trailing_comment: None,
            });
        }
        decl
    }

    // Pin the shared entrance contract: preserve authored resting opacity,
    // but reveal a target seeded at zero.

    #[test]
    fn fade_in_settles_on_the_authored_opacity() {
        let ast = vec![Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            modifiers: vec![],
            body: vec![
                rect_decl_with_opacity("panel", 0.25),
                action_stmt("fade_in", "panel", 1.0),
            ],
            span: None,
        }];

        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
        let panel_id = report.output.world.get_id("panel").expect("panel id");
        let style = report.output.world.style(panel_id);

        assert_eq!(style.opacity.get(0, 1.0), 0.0);
        assert_eq!(
            style.opacity.get(1000, 1.0),
            0.25,
            "fade_in must settle on the authored opacity, not 1.0"
        );
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn entrance_actions_treat_an_authored_zero_as_a_seed() {
        for verb in ["fade_in", "wipe_in", "draw_in", "reveal_in"] {
            let ast = vec![Stmt::Keyframe {
                cue_group: None,
                time: Time::Seconds(0.0),
                modifiers: vec![],
                body: vec![
                    rect_decl_with_opacity("panel", 0.0),
                    action_stmt(verb, "panel", 1.0),
                ],
                span: None,
            }];

            let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
            let panel_id = report.output.world.get_id("panel").expect("panel id");
            let style = report.output.world.style(panel_id);

            assert_eq!(
                style.opacity.get(1000, 1.0),
                1.0,
                "`{verb}` must reveal an explicitly authored `opacity: 0`, not leave it invisible"
            );
        }
    }

    #[test]
    fn reveal_actions_leave_a_partial_authored_opacity_alone() {
        // A nonzero authored alpha stays constant throughout the wipe.
        let ast = vec![Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            modifiers: vec![],
            body: vec![
                rect_decl_with_opacity("panel", 0.25),
                action_stmt("wipe_in", "panel", 1.0),
            ],
            span: None,
        }];

        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
        let panel_id = report.output.world.get_id("panel").expect("panel id");
        let style = report.output.world.style(panel_id);

        assert_eq!(style.opacity.get(1000, 1.0), 0.25);
    }

    #[test]
    fn wipe_in_on_text_proceeds_without_diagnostics() {
        // Text targets are now allowed through vector reveal actions.
        let ast = vec![Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            modifiers: vec![],
            body: vec![
                text_decl("headline"),
                action_stmt("wipe_in", "headline", 1.0),
            ],
            span: None,
        }];

        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());

        assert!(
            !report
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == DiagnosticCode::UnsupportedActionTarget),
            "wipe_in on text should not report unsupported target"
        );
    }

    #[test]
    fn wipe_in_lifts_hidden_by_default_opacity() {
        // Regression: a fill/progress-only wipe used to leave pre-keyframe targets at zero alpha.
        let ast = vec![
            rect_decl("panel"),
            Stmt::Keyframe {
                cue_group: None,
                time: Time::Seconds(0.5),
                modifiers: vec![],
                body: vec![action_stmt("wipe_in", "panel", 0.7)],
                span: None,
            },
        ];

        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
        let panel_id = report.output.world.get_id("panel").expect("panel id");
        let style = report.output.world.style(panel_id);

        assert_eq!(style.opacity.get(0, 1.0), 0.0);
        assert_eq!(style.opacity.get(400, 1.0), 0.0, "still hidden before the wipe");
        assert!(style.opacity.get(900, 1.0) > 0.0, "opacity must rise during the wipe");
        assert_eq!(style.opacity.get(1200, 1.0), 1.0, "fully visible after the wipe");
        assert!(
            !report.output.world.meta(panel_id).hidden_by_default,
            "flag must be consumed by the lift"
        );
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn wipe_in_does_not_stomp_explicit_opacity() {
        let mut declared = rect_decl("panel");
        if let Stmt::ActorDecl { props, .. } = &mut declared {
            props.push(Property {
                name: "opacity".to_string(),
                value: Expr::Num(0.3),
                value_span: None,
                trailing_comment: None,
            });
        }
        let ast = vec![
            declared,
            Stmt::Keyframe {
                cue_group: None,
                time: Time::Seconds(0.5),
                modifiers: vec![],
                body: vec![action_stmt("wipe_in", "panel", 0.7)],
                span: None,
            },
        ];

        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
        let panel_id = report.output.world.get_id("panel").expect("panel id");
        let style = report.output.world.style(panel_id);

        assert!(!report.output.world.meta(panel_id).hidden_by_default);
        assert_eq!(style.opacity.get(1200, 1.0), 0.3, "explicit opacity is preserved");
    }
}
