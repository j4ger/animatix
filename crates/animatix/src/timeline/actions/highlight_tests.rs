use super::*;
use crate::ast::{Expr, Modifier, Property, Stmt, Time};
use crate::timeline::Timeline;

/// Helper: create a minimal `Math` actor with named terms.
fn make_math_actor() -> Vec<Stmt> {
    vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![Stmt::ActorDecl {
            is_pub: false,
            is_anonymous: false,
            label: "eq".to_string(),
            array_index: None,
            ty: "Math".to_string(),
            positional_args: vec![],
            props: vec![Property::new(
                "text",
                Expr::Str("@f1{x^2} + @f2{y} + @f3{z}".to_string()),
            )],
            modifiers: vec![],
            children: vec![],
            span: None,
        }],
        span: None,
    }]
}

/// Helper: create two `Math` actors, each with its own named terms.
fn make_two_math_actors() -> Vec<Stmt> {
    vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![
            Stmt::ActorDecl {
                is_pub: false,
                is_anonymous: false,
                label: "eqA".to_string(),
                array_index: None,
                ty: "Math".to_string(),
                positional_args: vec![],
                props: vec![Property::new(
                    "text",
                    Expr::Str("@fA1{a1} + @fA2{a2}".to_string()),
                )],
                modifiers: vec![],
                children: vec![],
                span: None,
            },
            Stmt::ActorDecl {
                is_pub: false,
                is_anonymous: false,
                label: "eqB".to_string(),
                array_index: None,
                ty: "Math".to_string(),
                positional_args: vec![],
                props: vec![Property::new(
                    "text",
                    Expr::Str("@fB1{b1} + @fB2{b2}".to_string()),
                )],
                modifiers: vec![],
                children: vec![],
                span: None,
            },
        ],
        span: None,
    }]
}

/// Helper: count whole-actor highlight opacity keyframes for a track by label.
fn opacity_keyframe_count(
    report: &crate::diagnostics::BuildReport<Timeline>,
    label: &str,
) -> usize {
    report
        .output
        .world
        .get_id(label)
        .map(|id| report.output.world.highlight_or_default(id).highlight_opacity.as_ref())
        .and_then(|v| v)
        .map(|t| t.keyframes.len())
        .unwrap_or(0)
}

/// Build a `highlight`/`unhighlight` action with one duration modifier and optional `term`.
fn highlight_action(verb: &str, targets: &[&str], duration: &str, term: Option<&str>) -> Stmt {
    let mut modifiers = vec![Modifier {
        name: None,
        value: Expr::Ident(duration.to_string()),
    }];
    if let Some(term) = term {
        modifiers.push(Modifier {
            name: Some("term".to_string()),
            value: Expr::Str(term.to_string()),
        });
    }
    crate::timeline::actions::test_support::invocation_stmt(
        BuiltinInvocation {
            verb: verb.to_string(),
            targets: targets.iter().map(|s| s.to_string()).collect(),
            args: vec![],
            modifiers,
            byte_span: None,
            target_index: vec![],
            target_index_position: vec![],
        },
        None,
    )
}

#[test]
fn highlight_adds_opacity_keyframes() {
    let mut ast = make_math_actor();
    if let Stmt::Keyframe { body, .. } = &mut ast[0] {
        body.push(highlight_action("highlight", &["eq"], "800ms", None));
    }

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let eq_id = report.output.world.get_id("eq").expect("`eq` track");
    assert!(
        report
            .output
            .world
            .highlight_or_default(eq_id)
            .highlight_opacity
            .as_ref()
            .map(|t| !t.keyframes.is_empty())
            .unwrap_or(false),
        "highlight_opacity should have keyframes"
    );
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| d.severity != crate::diagnostics::DiagnosticSeverity::Error),
        "unexpected errors: {:?}",
        report.diagnostics
    );
}

#[test]
fn unhighlight_adds_opacity_keyframes() {
    let mut ast = make_math_actor();
    if let Stmt::Keyframe { body, .. } = &mut ast[0] {
        body.push(highlight_action("unhighlight", &["eq"], "600ms", None));
    }

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let eq_id = report.output.world.get_id("eq").expect("`eq` track");
    assert!(
        report
            .output
            .world
            .highlight_or_default(eq_id)
            .highlight_opacity
            .as_ref()
            .map(|t| !t.keyframes.is_empty())
            .unwrap_or(false),
        "highlight_opacity should have keyframes for unhighlight"
    );
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| d.severity != crate::diagnostics::DiagnosticSeverity::Error),
        "unexpected errors: {:?}",
        report.diagnostics
    );
}

#[test]
fn highlight_term_writes_only_addressed_term() {
    let mut ast = make_math_actor();
    if let Stmt::Keyframe { body, .. } = &mut ast[0] {
        body.push(highlight_action("highlight", &["eq"], "800ms", Some("f2")));
    }

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    let eq_id = report.output.world.get_id("eq").expect("`eq` track");
    let highlight = report.output.world.highlight_or_default(eq_id);
    let term = highlight.terms.get("f2").expect("f2 term highlight");
    assert_eq!(term.cue_times().count(), 2);
    assert!((term.opacity_at(0) - 0.0).abs() < 1e-6);
    assert!((term.opacity_at(800) - 1.0).abs() < 1e-6);
    assert!(!highlight.terms.contains_key("f1"));
    assert!(!highlight.terms.contains_key("f3"));
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| d.severity != crate::diagnostics::DiagnosticSeverity::Error),
        "unexpected errors: {:?}",
        report.diagnostics
    );
}

#[test]
fn highlight_term_rejects_non_math_actor() {
    let mut ast = vec![Stmt::Keyframe {
        cue_group: None,
        time: Time::Seconds(0.0),
        modifiers: vec![],
        body: vec![Stmt::ActorDecl {
            is_pub: false,
            is_anonymous: false,
            label: "box".to_string(),
            array_index: None,
            ty: "Rect".to_string(),
            positional_args: vec![],
            props: vec![],
            modifiers: vec![],
            children: vec![],
            span: None,
        }],
        span: None,
    }];
    if let Stmt::Keyframe { body, .. } = &mut ast[0] {
        body.push(highlight_action("highlight", &["box"], "400ms", Some("x")));
    }

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.message.contains("term selects a named term on a Math actor")),
        "expected Math target diagnostic, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn different_math_actors_are_independent() {
    let mut ast = make_two_math_actors();
    if let Stmt::Keyframe { body, .. } = &mut ast[0] {
        body.push(highlight_action("highlight", &["eqA"], "800ms", None));
    }

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    assert_eq!(opacity_keyframe_count(&report, "eqA"), 2);
    assert_eq!(opacity_keyframe_count(&report, "eqB"), 0);
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| d.severity != crate::diagnostics::DiagnosticSeverity::Error),
        "unexpected errors: {:?}",
        report.diagnostics
    );
}

#[test]
fn highlight_with_color_and_blend_no_unsupported_modifier_warning() {
    // `color` and `blend` are action-effect modifiers declared in highlight's signature;
    // parse_timing_modifiers must not emit UnsupportedModifierKey for them.
    let mut ast = make_math_actor();
    if let Stmt::Keyframe { body, .. } = &mut ast[0] {
        body.push(crate::timeline::actions::test_support::invocation_stmt(
            BuiltinInvocation {
                verb: "highlight".to_string(),
                targets: vec!["eq".to_string()],
                args: vec![],
                modifiers: vec![
                    Modifier {
                        name: None,
                        value: Expr::Ident("800ms".to_string()),
                    },
                    Modifier {
                        name: Some("color".to_string()),
                        value: Expr::Ident("RED".to_string()),
                    },
                    Modifier {
                        name: Some("blend".to_string()),
                        value: Expr::Ident("difference".to_string()),
                    },
                ],
                byte_span: None,
                target_index: vec![],
                target_index_position: vec![],
            },
            None,
        ));
    }

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());

    let unsupported_key_warnings = report
        .diagnostics
        .iter()
        .filter(|d| {
            d.code == animatix_syntax::diagnostics::DiagnosticCode::UnsupportedModifierKey
                && d.severity == crate::diagnostics::DiagnosticSeverity::Warning
        })
        .count();
    assert_eq!(
        unsupported_key_warnings, 0,
        "highlight with color/blend should not produce UnsupportedModifierKey warnings; got: {:?}",
        report.diagnostics
    );
}

#[test]
fn highlight_with_opacity_sets_target_opacity_for_term_and_whole_actor() {
    use crate::timeline::property_track::TrackAccessor;

    let mut ast = make_two_math_actors();
    if let Stmt::Keyframe { body, .. } = &mut ast[0] {
        body.push(crate::timeline::actions::test_support::invocation_stmt(
            BuiltinInvocation {
                verb: "highlight".to_string(),
                targets: vec!["eqA".to_string()],
                args: vec![],
                modifiers: vec![
                    Modifier {
                        name: None,
                        value: Expr::Ident("800ms".to_string()),
                    },
                    Modifier {
                        name: Some("term".to_string()),
                        value: Expr::Str("fA1".to_string()),
                    },
                    Modifier {
                        name: Some("opacity".to_string()),
                        value: Expr::Num(0.28),
                    },
                ],
                byte_span: None,
                target_index: vec![],
                target_index_position: vec![],
            },
            None,
        ));
        body.push(crate::timeline::actions::test_support::invocation_stmt(
            BuiltinInvocation {
                verb: "highlight".to_string(),
                targets: vec!["eqB".to_string()],
                args: vec![],
                modifiers: vec![
                    Modifier {
                        name: None,
                        value: Expr::Ident("800ms".to_string()),
                    },
                    Modifier {
                        name: Some("opacity".to_string()),
                        value: Expr::Num(0.35),
                    },
                ],
                byte_span: None,
                target_index: vec![],
                target_index_position: vec![],
            },
            None,
        ));
    }

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    assert!(
        report.diagnostics.is_empty(),
        "highlight with opacity should not produce diagnostics; got: {:?}",
        report.diagnostics
    );

    let eq_a = report.output.world.get_id("eqA").expect("eqA");
    let term_x = report
        .output
        .world
        .highlight_or_default(eq_a)
        .terms
        .get("fA1")
        .expect("term fA1");
    assert!((term_x.opacity_at(0) - 0.0).abs() < 1e-6);
    assert!((term_x.opacity_at(800) - 0.28).abs() < 1e-6);

    let eq_b = report.output.world.get_id("eqB").expect("eqB");
    let whole_opacity =
        report.output.world.highlight_or_default(eq_b).highlight_opacity.get(800, 0.0);
    assert!((whole_opacity - 0.35).abs() < 1e-6);
}

#[test]
fn highlight_with_out_of_range_opacity_emits_error() {
    let mut ast = make_math_actor();
    if let Stmt::Keyframe { body, .. } = &mut ast[0] {
        body.push(crate::timeline::actions::test_support::invocation_stmt(
            BuiltinInvocation {
                verb: "highlight".to_string(),
                targets: vec!["eq".to_string()],
                args: vec![],
                modifiers: vec![
                    Modifier {
                        name: None,
                        value: Expr::Ident("400ms".to_string()),
                    },
                    Modifier {
                        name: Some("opacity".to_string()),
                        value: Expr::Num(1.5),
                    },
                ],
                byte_span: None,
                target_index: vec![],
                target_index_position: vec![],
            },
            None,
        ));
    }

    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    assert!(
        report.diagnostics.iter().any(|d| {
            d.severity == crate::diagnostics::DiagnosticSeverity::Error
                && d.code == animatix_syntax::diagnostics::DiagnosticCode::InvalidModifierValue
        }),
        "expected InvalidModifierValue error for out-of-range opacity; got: {:?}",
        report.diagnostics
    );
}
