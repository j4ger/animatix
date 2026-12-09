use super::super::test_support::circle_decl;
use super::*;

use crate::ast::{Expr, Property, Stmt, Time};
use crate::timeline::PlacementMode;

fn motion_action(verb: &str, modifier: &str, target: &str, value: Expr) -> Stmt {
    crate::timeline::actions::test_support::invocation_stmt(
        BuiltinInvocation {
            verb: verb.to_string(),
            targets: vec![target.to_string()],
            args: vec![],
            modifiers: vec![
                Modifier {
                    name: Some(modifier.to_string()),
                    value,
                },
                Modifier {
                    name: None,
                    value: Expr::Ident("1s".to_string()),
                },
            ],
            byte_span: None,
            target_index: vec![],
            target_index_position: vec![],
        },
        None,
    )
}

fn shift_action(target: &str, by: Expr) -> Stmt {
    motion_action("shift", "by", target, by)
}

fn move_action(target: &str, to: Expr) -> Stmt {
    motion_action("move", "to", target, to)
}

fn rotate_action(target: &str, by: Expr) -> Stmt {
    motion_action("rotate", "by", target, by)
}

fn scale_action(target: &str, by: Expr) -> Stmt {
    motion_action("scale", "by", target, by)
}

#[test]
fn move_animates_motion_offset_to_target_value() {
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![
            circle_decl("badge"),
            move_action("badge", Expr::Tuple(vec![Expr::Num(120.0), Expr::Num(-30.0)])),
        ],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let badge_id = report.output.world.get_id("badge").expect("badge id");
    let geometry = report.output.world.geometry(badge_id);

    assert_eq!(geometry.motion_offset.get(0, [0.0, 0.0]), [0.0, 0.0]);
    assert_eq!(geometry.motion_offset.get(1000, [0.0, 0.0]), [120.0, -30.0]);
    assert!(report.diagnostics.is_empty());
}

#[test]
fn rotate_animates_rotation_track_over_duration() {
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![
            circle_decl("badge"),
            rotate_action("badge", Expr::Num(std::f64::consts::FRAC_PI_2)),
        ],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let badge_id = report.output.world.get_id("badge").expect("badge id");
    let geometry = report.output.world.geometry(badge_id);

    assert!((geometry.rotation.get(0, 0.0) - 0.0).abs() < f32::EPSILON);
    assert!((geometry.rotation.get(1000, 0.0) - std::f32::consts::FRAC_PI_2).abs() < 0.0001);
    assert!(report.diagnostics.is_empty());
}

#[test]
fn scale_animates_scale_track_over_duration() {
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![circle_decl("badge"), scale_action("badge", Expr::Num(1.5))],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let badge_id = report.output.world.get_id("badge").expect("badge id");
    let geometry = report.output.world.geometry(badge_id);

    assert!((geometry.scale.get(0, 1.0) - 1.0).abs() < f32::EPSILON);
    assert!((geometry.scale.get(1000, 1.0) - 1.5).abs() < 0.0001);
    assert!(report.diagnostics.is_empty());
}

#[test]
fn shift_animates_motion_offset_over_duration() {
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![
            circle_decl("badge"),
            shift_action("badge", Expr::Tuple(vec![Expr::Num(40.0), Expr::Num(-24.0)])),
        ],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let badge_id = report.output.world.get_id("badge").expect("badge id");
    let geometry = report.output.world.geometry(badge_id);

    assert_eq!(geometry.motion_offset.get(0, [0.0, 0.0]), [0.0, 0.0]);
    assert_eq!(geometry.motion_offset.get(1000, [0.0, 0.0]), [40.0, -24.0]);
    assert!(report.diagnostics.is_empty());
}

#[test]
fn motion_actions_reject_invalid_modifier_values() {
    type ModifierCase = (&'static str, &'static str, fn(&str, Expr) -> Stmt, Expr);
    let cases: [ModifierCase; 4] = [
        ("Move", "to", move_action, Expr::Num(10.0)),
        ("Rotate", "by", rotate_action, Expr::Tuple(vec![Expr::Num(1.0), Expr::Num(2.0)])),
        ("Scale", "by", scale_action, Expr::Num(0.0)),
        ("Shift", "by", shift_action, Expr::Num(10.0)),
    ];

    for (verb, modifier, action, invalid_value) in cases {
        let ast = vec![Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            modifiers: vec![],
            body: vec![circle_decl("badge"), action("badge", invalid_value)],
            span: None,
        }];
        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
        assert!(
            report.diagnostics.iter().any(|diagnostic| {
                (diagnostic.code == DiagnosticCode::InvalidModifierValue || diagnostic.is_error())
                    && diagnostic.message.contains(modifier)
                    && diagnostic.message.to_lowercase().contains(&verb.to_lowercase())
            }),
            "{verb} with invalid `{modifier}` must be rejected by its callable contract or track writer: {:?}",
            report.diagnostics
        );
    }
}

#[test]
fn shift_preserves_layout_managed_targets() {
    let ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![
            Stmt::ActorDecl {
                is_pub: false,
                is_anonymous: false,
                label: "row".to_string(),
                array_index: None,
                ty: "Row".to_string(),
                positional_args: vec![],
                props: vec![Property {
                    name: "gap".to_string(),
                    value: Expr::Num(20.0),
                    value_span: None,
                    trailing_comment: None,
                }],
                modifiers: vec![],
                children: vec![crate::ast::InlineItem::Labeled {
                    span: None,
                    label: "child".to_string(),
                    array_index: None,
                    ty: "Ellipse".to_string(),
                    positional_args: vec![],
                    props: vec![Property {
                        name: "size".to_string(),
                        value: Expr::Tuple(vec![Expr::Num(40.0), Expr::Num(40.0)]),
                        value_span: None,
                        trailing_comment: None,
                    }],
                    modifiers: vec![],
                    children: vec![],
                }],
                span: None,
            },
            shift_action("child", Expr::Tuple(vec![Expr::Num(25.0), Expr::Num(0.0)])),
        ],
        span: None,
    }];

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let child_id = report.output.world.get_id("child").expect("child id");
    let geometry = report.output.world.geometry(child_id);

    assert_eq!(
        geometry.placement_mode.get(0, PlacementMode::LayoutManaged),
        PlacementMode::LayoutManaged
    );
    assert_eq!(geometry.motion_offset.get(1000, [0.0, 0.0]), [25.0, 0.0]);
}

#[test]
fn test_motion_interruption_velocity_continuity() {
    let source = r#"
#0s
b: Rect, at: (0, 0), size: (20, 20), color: (1, 1, 1, 1)

#1s
move(target: b, to: (200, 100), duration: 1s, ease: spring(15, 20))

#1.5s
move(target: b, to: (400, 200), duration: 1s, ease: spring(15, 20))
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    let non_lints: Vec<_> =
        crate::timeline::tests::without_content_lints(&report.diagnostics).collect();
    assert!(non_lints.is_empty(), "unexpected diagnostics: {non_lints:?}");

    let timeline = report.output;
    let track = timeline.world.tracks.get_id("b").expect("actor track b");
    let geometry = timeline.world.geometry(track);

    // Sample positions before and after the 1.5s interruption
    let pos_1490 = geometry.position.get(1490, [0.0, 0.0]);
    let pos_1500 = geometry.position.get(1500, [0.0, 0.0]);
    let pos_1510 = geometry.position.get(1510, [0.0, 0.0]);

    // Positional continuity: no teleportation at 1500ms
    let step_before = [pos_1500[0] - pos_1490[0], pos_1500[1] - pos_1490[1]];
    let step_after = [pos_1510[0] - pos_1500[0], pos_1510[1] - pos_1500[1]];

    // The velocity vector must not abruptly flip sign or jump discontinuously
    assert!(
        (step_before[0] - step_after[0]).abs() < 5.0,
        "X velocity discontinuity: {step_before:?} vs {step_after:?}"
    );
    assert!(
        (step_before[1] - step_after[1]).abs() < 5.0,
        "Y velocity discontinuity: {step_before:?} vs {step_after:?}"
    );
}

#[test]
fn adjacent_motion_calls_keep_the_incoming_easing_at_their_shared_endpoint() {
    let source = r#"
#0s
turn: Rect
grow: Rect
moveable: Rect
shiftable: Rect
rotate(target: turn, by: deg(60), duration: 1s, ease: spring(2, 9))
scale(target: grow, by: 2, duration: 1s, ease: spring(2, 9))
move(target: moveable, to: (100, 0), duration: 1s, ease: spring(2, 9))
shift(target: shiftable, by: (100, 0), duration: 1s, ease: spring(2, 9))
#1s
rotate(target: turn, by: deg(60), duration: 1s)
scale(target: grow, by: 2, duration: 1s)
move(target: moveable, to: (200, 0), duration: 1s)
shift(target: shiftable, by: (100, 0), duration: 1s)
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let timeline = Timeline::build(&ast.unwrap());
    let geo = |name| timeline.world().geometry(timeline.get_entity_id(name).unwrap());
    let rotation = geo("turn").rotation.as_ref().unwrap();
    assert_eq!(rotation.evaluate(350), std::f32::consts::FRAC_PI_3);
    assert_eq!(rotation.evaluate(1000), std::f32::consts::FRAC_PI_3);
    assert_eq!(rotation.evaluate(2000), 2.0 * std::f32::consts::FRAC_PI_3);
    let scale = geo("grow").scale.as_ref().unwrap();
    assert_eq!(scale.evaluate(350), 2.0);
    assert_eq!(scale.evaluate(1500), 3.0);
    for name in ["moveable", "shiftable"] {
        let motion = geo(name).motion_offset.as_ref().unwrap();
        assert_eq!(motion.evaluate(350), [100.0, 0.0], "{name}");
        assert_eq!(motion.evaluate(1000), [100.0, 0.0], "{name}");
        assert_eq!(motion.evaluate(1500), [150.0, 0.0], "{name}");
        assert_eq!(motion.evaluate(2000), [200.0, 0.0], "{name}");
    }
}

#[test]
fn translation_starts_from_its_sampled_overlap_or_authored_anticipation() {
    let source = r#"
#0s
overlap: Rect
lean: Rect
move(target: overlap, to: (100, 0), duration: 1s, ease: linear)
shift(target: lean, by: (100, 0), duration: 1s)
#0.5s
move(target: overlap, to: (150, 0), duration: 1s, ease: linear)
#1s
shift(target: lean, by: (100, 0), duration: 1s, anticipate: 100ms)
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let timeline = Timeline::build(&ast.unwrap());
    let track = |name| {
        timeline
            .world()
            .geometry(timeline.get_entity_id(name).unwrap())
            .motion_offset
            .as_ref()
            .unwrap()
    };
    assert_eq!(track("overlap").evaluate(500), [50.0, 0.0]);
    assert_eq!(track("overlap").evaluate(750), [75.0, 0.0]);
    assert_eq!(track("lean").evaluate(1000), [88.0, 0.0]);
    assert_eq!(track("lean").evaluate(2000), [200.0, 0.0]);
}
