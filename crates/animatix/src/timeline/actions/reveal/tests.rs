//! Tests for reveal actions (draw/wipe/typewriter).

use super::super::test_support::text_decl;
use super::{DrawIn, RevealIn};
use std::collections::HashMap;
use std::sync::Arc;

use animatix_core::caps::ActorCategory;

use crate::ast::{Expr, Modifier, Property, Stmt, Time};
use crate::diagnostics::{Diagnostic, DiagnosticCode};
use crate::primitives::{BuildCtx, Primitive};
use crate::timeline::Timeline;
use crate::timeline::actions::BuiltinInvocation;
use crate::timeline::actions::process_action;
use crate::timeline::actions::registry::BuiltinAction;
use crate::timeline::property_track::TrackAccessor;

struct TextExt;

impl Primitive for TextExt {
    fn type_name(&self) -> &str {
        "TextExt"
    }

    fn build(
        &self,
        ctx: &mut BuildCtx,
        label: &str,
        _props: &[crate::ast::Property],
        _modifiers: &[crate::ast::Modifier],
        _children: &[crate::ast::InlineItem],
    ) -> Result<(), Vec<Diagnostic>> {
        std::sync::Arc::make_mut(&mut ctx.timeline.world).spawn(label, "Rect");
        Ok(())
    }
}

fn circle_decl(label: &str) -> Stmt {
    Stmt::ActorDecl {
        is_pub: false,
        is_anonymous: false,
        label: label.to_string(),
        array_index: None,
        ty: "Ellipse".to_string(),
        positional_args: vec![],
        props: vec![
            Property::new(
                "size",
                crate::ast::Expr::Tuple(vec![
                    crate::ast::Expr::Num(80.0),
                    crate::ast::Expr::Num(80.0),
                ]),
            ),
            Property::new(
                "at",
                crate::ast::Expr::Tuple(vec![
                    crate::ast::Expr::Num(320.0),
                    crate::ast::Expr::Num(240.0),
                ]),
            ),
        ],
        modifiers: vec![],
        children: vec![],
        span: None,
    }
}

fn image_decl(label: &str) -> Stmt {
    Stmt::ActorDecl {
        is_pub: false,
        is_anonymous: false,
        label: label.to_string(),
        array_index: None,
        ty: "Image".to_string(),
        positional_args: vec![],
        props: vec![
            Property::new("url", Expr::Str("../../examples/checker.png".to_string())),
            Property::new("at", Expr::Tuple(vec![Expr::Num(320.0), Expr::Num(240.0)])),
            Property::new("size", Expr::Tuple(vec![Expr::Num(120.0), Expr::Num(120.0)])),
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
                value: crate::ast::Expr::Ident(format!("{duration_s}s")),
            }],
            byte_span: None,
            target_index: vec![],
            target_index_position: vec![],
        },
        None,
    )
}

#[test]
fn draw_in_sets_stroke_progress_and_delays_fill_until_end() {
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![circle_decl("shape"), action_stmt("draw_in", "shape", 1.0)],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let shape_id = report.output.world.get_id("shape").expect("shape id");
    let style = report.output.world.style(shape_id);

    assert_eq!(style.stroke_progress.get(0, 1.0), 0.0);
    assert_eq!(style.stroke_progress.get(1000, 1.0), 1.0);
    assert_eq!(style.fill_opacity.get(500, 1.0), 0.0);
    assert_eq!(style.fill_opacity.get(1000, 1.0), 1.0);
    assert!(report.diagnostics.is_empty());
}

#[test]
fn vector_reveal_lifts_hidden_by_default_opacity() {
    for verb in ["draw_in", "reveal_in"] {
        let ast = vec![
            circle_decl("shape"),
            Stmt::Keyframe {
                cue_group: None,
                time: Time::Seconds(0.5),
                modifiers: vec![],
                body: vec![action_stmt(verb, "shape", 0.7)],
                span: None,
            },
        ];

        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
        let shape_id = report.output.world.get_id("shape").expect("shape id");
        let style = report.output.world.style(shape_id);

        if verb == "draw_in" {
            // The regression this test pins: draw_in must lift the seeded
            // opacity from t=0 and ramp it during the draw, not only end at 1.
            assert_eq!(style.opacity.get(0, 1.0), 0.0, "draw_in hidden at t=0");
            assert!(style.opacity.get(900, 1.0) > 0.0, "draw_in opacity must rise during the draw");
        }
        assert_eq!(style.opacity.get(400, 1.0), 0.0, "{verb} hidden before");
        assert_eq!(style.opacity.get(1200, 1.0), 1.0, "{verb} visible after");
        assert!(!report.output.world.meta(shape_id).hidden_by_default, "{verb} flag consumed");
        assert!(report.diagnostics.is_empty(), "{verb} diagnostics empty");
    }
}

#[test]
fn draw_in_typewriter_lifts_hidden_by_default_opacity() {
    // Text draw_in animates char_progress only; the opacity hide must
    // still be lifted so the typewriter effect is visible.
    let ast = vec![
        text_decl("headline"),
        Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.5),
            modifiers: vec![],
            body: vec![action_stmt("draw_in", "headline", 0.7)],
            span: None,
        },
    ];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let headline_id = report.output.world.get_id("headline").expect("headline id");
    let style = report.output.world.style(headline_id);

    assert_eq!(style.opacity.get(400, 1.0), 0.0);
    assert_eq!(style.opacity.get(1200, 1.0), 1.0);
    assert!(report.diagnostics.is_empty());
}

#[test]
fn wipe_out_reports_unsupported_image_targets() {
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![image_decl("photo"), action_stmt("wipe_out", "photo", 1.0)],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());

    assert!(
        report
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DiagnosticCode::UnsupportedActionTarget)
    );
}

#[test]
fn reveal_out_hides_fill_then_erases_stroke() {
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![
            circle_decl("shape"),
            action_stmt("reveal_out", "shape", 1.0),
        ],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let shape_id = report.output.world.get_id("shape").expect("shape id");
    let style = report.output.world.style(shape_id);

    assert_eq!(style.fill_opacity.get(0, 1.0), 0.0);
    assert_eq!(style.stroke_progress.get(0, 1.0), 1.0);
    assert!(style.stroke_progress.get(500, 1.0) > 0.0);
    assert!(style.stroke_progress.get(500, 1.0) < 1.0);
    assert_eq!(style.stroke_progress.get(1000, 1.0), 0.0);
    assert!(report.diagnostics.is_empty());
}

#[test]
fn reveal_out_preserves_prior_state_for_delayed_instant_change() {
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![
            circle_decl("shape"),
            crate::timeline::actions::test_support::invocation_stmt(
                BuiltinInvocation {
                    verb: "reveal_out".to_string(),
                    targets: vec!["shape".to_string()],
                    args: vec![],
                    modifiers: vec![
                        Modifier {
                            name: Some("delay".to_string()),
                            value: Expr::Ident("250ms".to_string()),
                        },
                        Modifier {
                            name: None,
                            value: Expr::Ident("0s".to_string()),
                        },
                    ],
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
    let shape_id = report.output.world.get_id("shape").expect("shape id");
    let style = report.output.world.style(shape_id);

    assert_eq!(style.fill_opacity.get(249, 1.0), 1.0);
    assert_eq!(style.stroke_progress.get(249, 1.0), 1.0);
    assert_eq!(style.fill_opacity.get(250, 1.0), 0.0);
    assert_eq!(style.stroke_progress.get(250, 1.0), 0.0);
    assert!(report.diagnostics.is_empty());
}

#[test]
fn text_vector_reveal_proceeds_without_diagnostics() {
    for verb in ["wipe_out", "reveal_out", "draw_out"] {
        let ast = vec![Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            modifiers: vec![],
            body: vec![text_decl("headline"), action_stmt(verb, "headline", 1.0)],
            span: None,
        }];

        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());

        assert!(
            !report
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == DiagnosticCode::UnsupportedActionTarget),
            "{verb} on text should not report unsupported target"
        );

        let headline_id = report.output.world.get_id("headline").expect("headline id");
        let text = report.output.world.text_or_default(headline_id);
        assert_eq!(text.char_progress.get(0, 0.0), 1.0, "{verb} glyph progress start");
        assert_eq!(text.char_progress.get(1000, 1.0), 0.0, "{verb} glyph progress end");
    }
}

#[test]
fn draw_out_keeps_fill_until_the_end() {
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![circle_decl("shape"), action_stmt("draw_out", "shape", 1.0)],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let shape_id = report.output.world.get_id("shape").expect("shape id");
    let style = report.output.world.style(shape_id);

    assert_eq!(style.stroke_progress.get(0, 1.0), 1.0);
    assert_eq!(style.fill_opacity.get(0, 1.0), 1.0);
    assert!(style.stroke_progress.get(500, 1.0) > 0.0);
    assert!(style.stroke_progress.get(500, 1.0) < 1.0);
    assert_eq!(style.fill_opacity.get(500, 1.0), 1.0);
    assert_eq!(style.stroke_progress.get(1000, 1.0), 0.0);
    assert_eq!(style.fill_opacity.get(1000, 1.0), 0.0);
    assert!(report.diagnostics.is_empty());
}

#[test]
fn draw_in_on_text_animates_char_progress() {
    // draw_in on Text should animate char_progress 0→1 instead of stroke_progress.
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![
            text_decl("headline"),
            action_stmt("draw_in", "headline", 2.0),
        ],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let id = report.output.world.get_id("headline").expect("headline entity");
    let text = report.output.world.text_or_default(id);

    // char_progress should be 0 at start, 1 at end
    assert_eq!(text.char_progress.get(0, 1.0), 0.0);
    assert_eq!(text.char_progress.get(2000, 1.0), 1.0);
    // Midpoint should be ~0.5
    let mid = text.char_progress.get(1000, 1.0);
    assert!(
        mid > 0.0 && mid < 1.0,
        "char_progress at midpoint should be between 0 and 1, got {}",
        mid
    );
    // No diagnostics should be emitted
    assert!(report.diagnostics.is_empty());
}

#[test]
fn draw_in_on_text_does_not_set_stroke_progress() {
    // draw_in on Text should NOT modify stroke_progress or fill_opacity.
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![text_decl("msg"), action_stmt("draw_in", "msg", 1.0)],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let msg_id = report.output.world.get_id("msg").expect("msg id");
    let style = report.output.world.style(msg_id);

    // stroke_progress and fill_opacity should not have been set
    assert!(
        style.stroke_progress.is_none()
            || style.stroke_progress.as_ref().map(|t| t.keyframes.is_empty()).unwrap_or(true)
    );
    assert!(
        style.fill_opacity.is_none()
            || style.fill_opacity.as_ref().map(|t| t.keyframes.is_empty()).unwrap_or(true)
    );
    // Only char_progress should be tracked
    let text = report
        .output
        .world
        .text_or_default(report.output.world.get_id("msg").expect("msg entity"));
    assert!(text.char_progress.is_some());
    assert!(!text.char_progress.as_ref().unwrap().keyframes.is_empty());
    assert!(report.diagnostics.is_empty());
}

#[test]
fn draw_in_on_regular_shape_still_animates_stroke_progress() {
    // Verify that draw_in on regular shapes still uses stroke_progress.
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![circle_decl("shape"), action_stmt("draw_in", "shape", 1.0)],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let shape_id = report.output.world.get_id("shape").expect("shape id");
    let style = report.output.world.style(shape_id);

    assert_eq!(style.stroke_progress.get(0, 1.0), 0.0);
    assert_eq!(style.stroke_progress.get(1000, 1.0), 1.0);
    assert_eq!(style.fill_opacity.get(500, 1.0), 0.0);
    assert_eq!(style.fill_opacity.get(1000, 1.0), 1.0);
    // char_progress should NOT be set for non-text targets
    let text = report
        .output
        .world
        .text_or_default(report.output.world.get_id("shape").expect("shape entity"));
    assert!(text.char_progress.is_none());
    assert!(report.diagnostics.is_empty());
}

#[test]
fn reveal_in_draws_stroke_then_pops_fill() {
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![circle_decl("shape"), action_stmt("reveal_in", "shape", 1.0)],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let shape_id = report.output.world.get_id("shape").expect("shape id");
    let style = report.output.world.style(shape_id);

    assert_eq!(style.stroke_progress.get(0, 1.0), 0.0);
    assert_eq!(style.fill_opacity.get(0, 1.0), 0.0);
    assert!(style.stroke_progress.get(500, 1.0) > 0.0);
    assert!(style.stroke_progress.get(500, 1.0) < 1.0);
    assert_eq!(style.fill_opacity.get(500, 1.0), 0.0);
    assert_eq!(style.stroke_progress.get(1000, 1.0), 1.0);
    assert_eq!(style.fill_opacity.get(1000, 1.0), 1.0);
    assert!(report.diagnostics.is_empty());
}

#[test]
fn draw_in_uses_text_capability_for_extension_primitives() {
    let (ast, errors) = animatix_syntax::parser::parse_source("p: TextExt");
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let ast = ast.expect("parsed AST");

    let mut registry = crate::primitives::PrimitiveRegistry::new();
    let mut text_ext_info =
        animatix_core::builtins::PrimitiveInfo::extension("TextExt", ActorCategory::Text);
    text_ext_info.capabilities.text_paths = true;
    text_ext_info.archetype =
        animatix_core::caps::PrimitiveArchetype::Text(animatix_core::caps::TextKind::Text);
    registry.register(Arc::new(TextExt), text_ext_info).expect("register TextExt");
    let report = Timeline::build_with_options(
        &ast,
        &HashMap::new(),
        crate::timeline::BuildOptions::default().with_primitive_registry(Arc::new(registry)),
    );
    assert!(
        report.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        report.diagnostics
    );
    let mut timeline = report.output;
    let action = BuiltinInvocation {
        verb: "draw_in".into(),
        targets: vec!["p".into()],
        args: vec![],
        modifiers: vec![Modifier {
            name: None,
            value: Expr::Duration(1.0),
        }],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    let mut diagnostics = Vec::new();
    process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {:?}", diagnostics);
    let id = timeline.world.get_id("p").expect("text extension entity");
    let style = timeline.world.style(id);
    let text = timeline.world.text_or_default(id);
    assert!(text.char_progress.is_some());
    assert!(
        style.stroke_progress.is_none()
            || style.stroke_progress.as_ref().is_some_and(|t| t.keyframes.is_empty()),
        "text capability should select the typewriter path"
    );
}

#[test]
fn draw_in_is_entrance_category() {
    let sig = DrawIn.signature();
    assert_eq!(sig.category, "Entrance");
}

#[test]
fn reveal_in_is_entrance_category() {
    let sig = RevealIn.signature();
    assert_eq!(sig.category, "Entrance");
}
