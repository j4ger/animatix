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

#[test]
fn validate_canvas_occlusion_warns_only_on_permanent_opaque_full_canvas_floors_after_foreground() {
    let build = |src: &str| -> Vec<Diagnostic> {
        let (ast, errs) = animatix_syntax::parser::parse_source(src);
        assert!(errs.is_empty(), "parse errors: {errs:?}");
        crate::timeline::Timeline::build_with_diagnostics(
            ast.as_ref().unwrap(),
            &std::collections::HashMap::new(),
        )
        .diagnostics
    };

    // 1. Pre-#0s delayed actor buried by a #0s full-canvas opaque floor -> warns OccludedByBackdrop.
    let buried = build(
        r#"
config { canvas: (1280, 720) }
hero: Rect((320, 160)), at: (50%, 50%), color: (0.9, 0.3, 0.2, 1)
#0s
floor: Rect((w, h)), at: (50%, 50%), color: (0.05, 0.06, 0.08, 1)
#1s
fade_in(hero) [0.4s]
"#,
    );
    assert!(
        buried.iter().any(|d| d.code == DiagnosticCode::OccludedByBackdrop
            && d.location.subject.as_deref() == Some("floor")
            && d.message.contains("`hero`")),
        "expected OccludedByBackdrop warning naming `floor` and `hero`, got: {buried:?}"
    );

    // 2. Floor declared FIRST (before pre-#0s actor) -> clean.
    let proper_order = build(
        r#"
config { canvas: (1280, 720) }
floor: Rect((w, h)), at: (50%, 50%), color: (0.05, 0.06, 0.08, 1), opacity: 1
hero: Rect((320, 160)), at: (50%, 50%), color: (0.9, 0.3, 0.2, 1)
#1s
fade_in(hero) [0.4s]
"#,
    );
    assert!(
        proper_order.iter().all(|d| d.code != DiagnosticCode::OccludedByBackdrop),
        "floor at top must not warn: {proper_order:?}"
    );

    // 3. Floor given negative z_index -> clean.
    let neg_z = build(
        r#"
config { canvas: (1280, 720) }
hero: Rect((320, 160)), at: (50%, 50%), color: (0.9, 0.3, 0.2, 1)
#0s
floor: Rect((w, h)), at: (50%, 50%), color: (0.05, 0.06, 0.08, 1), z_index: -1
#1s
fade_in(hero) [0.4s]
"#,
    );
    assert!(
        neg_z.iter().all(|d| d.code != DiagnosticCode::OccludedByBackdrop),
        "negative z_index floor must not warn: {neg_z:?}"
    );

    // 4. Translucent overlay, fade-to-black scrim, opening curtain that fades out,
    //    or later-#2s chapter card must NEVER false-positive.
    for (name, benign_src) in [
        (
            "translucent_scrim",
            r#"
config { canvas: (1280, 720) }
#0s
hero: Text("Visible through scrim"), at: (50%, 50%)
scrim: Rect((w, h)), at: (50%, 50%), color: (0, 0, 0, 0.45)
"#,
        ),
        (
            "fade_to_black_at_end",
            r#"
config { canvas: (1280, 720) }
#0s
hero: Text("Visible before fade"), at: (50%, 50%)
curtain: Rect((w, h)), at: (50%, 50%), color: (0, 0, 0, 1), opacity: 0
#2s
fade_in(curtain) [0.5s]
"#,
        ),
        (
            "opening_curtain_fades_out",
            r#"
config { canvas: (1280, 720) }
#0s
hero: Text("Revealed under curtain"), at: (50%, 50%)
curtain: Rect((w, h)), at: (50%, 50%), color: (0, 0, 0, 1)
#0.5s
fade_out(curtain) [0.5s]
"#,
        ),
        (
            "later_keyframe_cut_card",
            r#"
config { canvas: (1280, 720) }
#0s
hero: Text("Visible for 2 seconds"), at: (50%, 50%)
#2s
card2: Rect((w, h)), at: (50%, 50%), color: (0.1, 0.1, 0.12, 1)
"#,
        ),
    ] {
        let diags = build(benign_src);
        assert!(
            diags.iter().all(|d| d.code != DiagnosticCode::OccludedByBackdrop),
            "benign case `{name}` must not emit OccludedByBackdrop, got: {diags:?}"
        );
    }
}
