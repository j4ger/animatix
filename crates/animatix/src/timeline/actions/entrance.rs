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
            let world = std::sync::Arc::make_mut(&mut timeline.world);
            let style = world.style.get_mut(id);

            if !is_text && delay_ms > 0.0 && duration_ms == 0.0 && t_start_ms > 0 {
                let guard_time = t_start_ms.saturating_sub(1);
                super::ensure_guard_keyframe(&mut style.stroke_progress, guard_time, 1.0);
                super::ensure_guard_keyframe(&mut style.fill_opacity, guard_time, 1.0);
            }

            // Lift seeded opacity: the vector wipe animates progress and fill, not node opacity.
            let meta = world.meta.get_mut(id);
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
                let text = std::sync::Arc::make_mut(&mut timeline.world).ensure_text(id);
                super::reveal::set_text_wipe_direction(text, &action.modifiers, t_start_ms);
                super::reveal::set_text_reveal(text, &timing, true, true);
                continue;
            }

            // Keep the authored fill endpoint; a stroke-only Path must stay unfilled.
            let authored_fill = style.fill_opacity.get(t_start_ms, 1.0);
            super::reveal::seed_pre_entrance_value(&mut style.stroke_progress, t_start_ms, 0.0);
            super::reveal::seed_pre_entrance_value(&mut style.fill_opacity, t_start_ms, 0.0);

            style.stroke_progress.ensure(1.0).add_keyframe(t_start_ms, 0.0, Easing::Linear);
            style.fill_opacity.ensure(1.0).add_keyframe(t_start_ms, 0.0, Easing::Linear);

            style.stroke_progress.ensure(1.0).add_keyframe(t_end_ms, 1.0, easing);
            style.fill_opacity.ensure(1.0).add_keyframe(t_end_ms, authored_fill, easing);
        }
    }
}

fn parse_fade_in_to(
    action: &BuiltinInvocation,
    timeline: &Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Option<f32>, ()> {
    let Some(m) = action.modifiers.iter().find(|m| m.name.as_deref() == Some("to")) else {
        return Ok(None);
    };
    match crate::timeline::evaluate_expr(&m.value, &timeline.env) {
        Ok(crate::timeline::Value::Num(n)) if n.is_finite() && (0.0..=1.0).contains(&n) => {
            Ok(Some(n as f32))
        },
        _ => {
            diagnostics.push(Diagnostic::error(
                crate::diagnostics::DiagnosticCode::InvalidModifierValue,
                crate::diagnostics::DiagnosticPhase::Build,
                "fade_in `to` opacity must be a number between 0 and 1",
            ));
            Err(())
        },
    }
}

/// Fade from zero to the authored opacity (or full opacity for a zero seed, or explicit `to:`).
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
        let Ok(to_opacity) = parse_fade_in_to(action, timeline, diagnostics) else {
            return;
        };
        let easing = timing.easing;
        let t_start_ms = timing.t_start_ms;
        let t_end_ms = timing.t_end_ms;

        for target in &action.targets {
            if !super::ensure_target_exists(timeline, target, &action.verb, diagnostics, None) {
                continue;
            }
            let Some(resolved) = super::resolve_action_target(timeline, target) else {
                continue;
            };
            let Some(target_id) = timeline.world.get_id(&resolved) else {
                continue;
            };

            // Use the lift to clear hidden-by-default for later actions/diagnostics,
            // including hidden descendants such as Graph-hosted PlotCurves (probe 010).
            let was_hidden = timeline.world.meta(target_id).hidden_by_default;
            let root_target_opacity = to_opacity.unwrap_or(1.0);
            if timeline.world.geometry(target_id).projection.is_some()
                || super::container_has_own_backdrop(timeline, target_id)
            {
                // A projected actor, Space3D, or `backdrop: true` layout container
                // supplies one opacity ramp for its composed contents. Reveal seeded
                // descendants at the start so their local opacity does not multiply that ramp.
                let children: Vec<_> =
                    timeline.child_labels(&resolved).map(str::to_owned).collect();
                for child in children {
                    super::lift_hidden_by_default_subtree(
                        timeline,
                        &child,
                        t_start_ms,
                        t_start_ms,
                        Easing::Linear,
                    );
                }
                let world = std::sync::Arc::make_mut(&mut timeline.world);
                let style = world.style.get_mut(target_id);
                let meta = world.meta.get_mut(target_id);
                super::lift_hidden_by_default_to(
                    style,
                    meta,
                    t_start_ms,
                    t_end_ms,
                    easing,
                    root_target_opacity,
                );
            } else {
                let children: Vec<_> =
                    timeline.child_labels(&resolved).map(str::to_owned).collect();
                {
                    let world = std::sync::Arc::make_mut(&mut timeline.world);
                    let style = world.style.get_mut(target_id);
                    let meta = world.meta.get_mut(target_id);
                    super::lift_hidden_by_default_to(
                        style,
                        meta,
                        t_start_ms,
                        t_end_ms,
                        easing,
                        root_target_opacity,
                    );
                }
                for child in children {
                    super::lift_hidden_by_default_subtree(
                        timeline, &child, t_start_ms, t_end_ms, easing,
                    );
                }
            }
            if !was_hidden {
                let style = std::sync::Arc::make_mut(&mut timeline.world).style_mut(target_id);
                super::apply_fade_in_opacity_to(style, t_start_ms, t_end_ms, easing, to_opacity);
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

    fn build_clean(source: &str) -> Timeline {
        let report = crate::test_support::build(source);
        assert!(
            report.diagnostics.iter().all(|d| !d.is_error()),
            "unexpected diagnostics: {:?}",
            report.diagnostics
        );
        report.output
    }

    fn render_paths(timeline: &Timeline, time_s: f64) -> Vec<crate::timeline::VelloPath> {
        let mut filter_backend = None;
        let program = timeline.evaluate_program_with_debug(
            time_s,
            crate::timeline::SceneDimensions {
                width: 640,
                height: 360,
            },
            crate::timeline::DebugRenderOptions::default(),
            &mut filter_backend,
        );
        let mut paths = Vec::new();
        for item in &program.items {
            for command in &item.commands {
                if let crate::primitives::RenderCommand::Paths { paths: found } = command {
                    paths.extend(found.iter().cloned());
                }
            }
        }
        paths
    }

    #[test]
    fn fade_in_is_orthogonal_to_stroke_progress_always_binding() {
        let source = r##"
#0s
trace: Path,
  commands: {move_to(0, 0), line_to(200, 0)},
  stroke: #ffffff,
  stroke_width: 3,
  stroke_progress: 0.0
fade_in(target: trace, duration: 1s)
always {
  trace.stroke_progress = clamp(t / 1.0, 0.0, 1.0)
}
"##;
        let timeline = build_clean(source);
        let id = timeline.world().get_id("trace").expect("trace id");
        let style = timeline.world().style(id);

        assert_eq!(style.opacity.get(0, 1.0), 0.0);
        assert!(style.opacity.get(500, 1.0) > 0.0 && style.opacity.get(500, 1.0) < 1.0);
        assert_eq!(style.opacity.get(1000, 1.0), 1.0);
        // fade_in must not inject conflicting stroke_progress or fill_opacity keyframes.
        assert_eq!(
            style.stroke_progress.as_ref().map(|t| t.keyframes.len()).unwrap_or(0),
            1,
            "fade_in must not touch stroke_progress track"
        );
        assert!(
            style.fill_opacity.is_none()
                || style.fill_opacity.as_ref().is_some_and(|t| t.keyframes.len() <= 1),
            "fade_in must not animate fill_opacity"
        );

        let paths_mid = render_paths(&timeline, 0.5);
        assert!(
            !paths_mid.is_empty(),
            "reactive stroke_progress with fade_in must render cleanly"
        );
    }

    #[test]
    fn fade_in_holds_zero_before_delayed_entrance_and_preserves_authored_opacity() {
        let source = r#"
#0s
card: Rect, size: (120, 60), opacity: 0.4, at: (300, 180)
fade_in(target: card, delay: 500ms, duration: 500ms)
"#;
        let timeline = build_clean(source);
        let id = timeline.world().get_id("card").expect("card id");
        let style = timeline.world().style(id);

        assert_eq!(style.opacity.get(0, 1.0), 0.0);
        assert_eq!(style.opacity.get(499, 1.0), 0.0);
        assert_eq!(style.opacity.get(500, 1.0), 0.0);
        assert!(style.opacity.get(750, 1.0) > 0.0 && style.opacity.get(750, 1.0) < 0.4);
        assert!((style.opacity.get(1000, 1.0) - 0.4).abs() < 1e-5);
    }

    #[test]
    fn fade_in_instant_duration_at_positive_time_guards_pre_start_and_lifts_hidden() {
        let source = r#"
badge: Rect, size: (80, 40), at: (200, 120)
#1s
fade_in(target: badge, duration: 0ms)
"#;
        let timeline = build_clean(source);
        let id = timeline.world().get_id("badge").expect("badge id");
        let style = timeline.world().style(id);

        assert!(!timeline.world().meta(id).hidden_by_default);
        assert_eq!(style.opacity.get(0, 1.0), 0.0);
        assert_eq!(style.opacity.get(999, 1.0), 0.0);
        assert_eq!(style.opacity.get(1000, 1.0), 1.0);
    }

    #[test]
    fn fade_in_preserves_prior_multi_keyframe_opacity_animation() {
        let source = r#"
#0s
box: Rect, size: (100, 100), opacity: 0.2, at: (200, 150)
box.opacity = 0.8 [1s, ease: linear]
#2s
fade_in(target: box, duration: 500ms)
"#;
        let timeline = build_clean(source);
        let id = timeline.world().get_id("box").expect("box id");
        let style = timeline.world().style(id);

        assert!((style.opacity.get(0, 1.0) - 0.2).abs() < 1e-4);
        assert!((style.opacity.get(500, 1.0) - 0.5).abs() < 1e-4);
        assert!((style.opacity.get(1000, 1.0) - 0.8).abs() < 1e-4);
        assert!((style.opacity.get(1999, 1.0) - 0.8).abs() < 1e-4);
        assert_eq!(style.opacity.get(2000, 1.0), 0.0);
        assert!((style.opacity.get(2500, 1.0) - 0.8).abs() < 1e-4);
    }

    #[test]
    fn fade_in_resolves_dotted_container_child_target() {
        let source = r#"
#0s
panel: Row, at: (320, 180) {
    title: Text, text: "Hi", font_size: 24
}
#1s
fade_in(target: panel.title, duration: 500ms)
"#;
        let timeline = build_clean(source);
        let id = timeline.world().get_id("title").expect("resolved container child id");
        let style = timeline.world().style(id);

        assert_eq!(style.opacity.get(0, 1.0), 0.0);
        assert_eq!(style.opacity.get(999, 1.0), 0.0);
        assert_eq!(style.opacity.get(1000, 1.0), 0.0);
        assert!(style.opacity.get(1250, 1.0) > 0.0);
        assert_eq!(style.opacity.get(1500, 1.0), 1.0);
    }

    #[test]
    fn fade_in_respects_explicit_to_opacity_for_hidden_and_visible_actors() {
        let source = r#"
card: Rect((200, 100))
#0s
badge: Rect((80, 40)), opacity: 0
#1s
fade_in(card, to: 0.6) [500ms, out]
fade_in(badge, to: 0.45) [500ms, out]
"#;
        let timeline = build_clean(source);
        let card_id = timeline.world().get_id("card").expect("card id");
        let badge_id = timeline.world().get_id("badge").expect("badge id");
        assert_eq!(timeline.world().style(card_id).opacity.get(0, 1.0), 0.0);
        assert!((timeline.world().style(card_id).opacity.get(1500, 1.0) - 0.6).abs() < 1e-4);
        assert_eq!(timeline.world().style(badge_id).opacity.get(0, 1.0), 0.0);
        assert!((timeline.world().style(badge_id).opacity.get(1500, 1.0) - 0.45).abs() < 1e-4);
    }

    #[test]
    fn wipe_in_seeds_pre_entrance_stroke_and_fill_before_delayed_reveal() {
        let source = r#"
#0s
box: Rect((160, 80)), stroke: #ffffff, color: #38bdf8
#1s
wipe_in(box) [500ms, out]
"#;
        let timeline = build_clean(source);
        let id = timeline.world().get_id("box").expect("box id");
        let style = timeline.world().style(id);
        assert_eq!(style.stroke_progress.get(0, 1.0), 0.0);
        assert_eq!(style.fill_opacity.get(0, 1.0), 0.0);
        assert_eq!(style.stroke_progress.get(1500, 1.0), 1.0);
        assert_eq!(style.fill_opacity.get(1500, 1.0), 1.0);
    }
}
