use super::*;
use crate::ast::{CallArgument, Expr, LoopPattern, Modifier, Stmt};

fn input_modifier(name: &str) -> Modifier {
    Modifier {
        name: Some("duration".to_string()),
        value: Expr::Ident(name.to_string()),
    }
}

#[test]
fn runtime_inputs_in_time_scopes_and_timing_modifiers_are_rejected() {
    let input_names = [
        "speed",
        "clip",
        "action_duration",
        "loop_step",
        "stagger_gap",
    ];
    let statements = vec![
        Stmt::Expr {
            expr: Expr::Call(
                Box::new(Expr::Ident("stretch".into())),
                vec![
                    CallArgument::named(
                        "animation",
                        Expr::Timeline(crate::ast::PlanBody::new(Vec::new())),
                    ),
                    CallArgument::named("factor", Expr::Ident("speed".into())),
                ],
            ),
            modifiers: Vec::new(),
            span: None,
        },
        Stmt::Expr {
            expr: Expr::Call(
                Box::new(Expr::Ident("fit_duration".into())),
                vec![
                    CallArgument::named(
                        "animation",
                        Expr::Timeline(crate::ast::PlanBody::new(Vec::new())),
                    ),
                    CallArgument::named("duration", Expr::Ident("clip".into())),
                ],
            ),
            modifiers: Vec::new(),
            span: None,
        },
        Stmt::Expr {
            expr: Expr::Call(
                Box::new(Expr::Ident("move".into())),
                vec![
                    CallArgument::named("target", Expr::Ident("box".into())),
                    CallArgument::named("duration", Expr::Ident("action_duration".into())),
                ],
            ),
            modifiers: Vec::new(),
            span: None,
        },
        Stmt::ForLoop {
            var: LoopPattern::Single("item".to_string()),
            index_var: None,
            iterable: Expr::List(Vec::new()),
            body: Vec::new(),
            modifiers: vec![input_modifier("loop_step")],
            span: None,
        },
        Stmt::Stagger {
            modifiers: vec![input_modifier("stagger_gap")],
            body: Vec::new(),
            span: None,
        },
    ];

    let mut timeline = crate::timeline::Timeline::new();
    timeline.runtime_input_names = input_names.iter().map(|name| (*name).to_string()).collect();
    let mut diagnostics = Vec::new();

    validate_runtime_input_uses(&statements, &mut timeline, &mut diagnostics);

    assert!(timeline.runtime_input_names.is_empty());
    assert_eq!(diagnostics.len(), input_names.len());
    for name in input_names {
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.location.subject.as_deref() == Some(name)
                    && diagnostic.message.contains("fixed at build time")
            }),
            "expected a build-time diagnostic for runtime input `{name}`"
        );
    }
}
