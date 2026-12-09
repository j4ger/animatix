use super::parsing::*;
use super::stagger::*;
use super::*;

#[test]
fn default_easing_follows_the_statements_role() {
    // Arrivals decelerate, departures accelerate, repositioning does both.
    assert_eq!(default_easing_for(ModifierHost::Action, Some("fade_in")), Easing::ExpoOut);
    assert_eq!(default_easing_for(ModifierHost::Action, Some("settle_in")), Easing::ExpoOut);
    assert_eq!(default_easing_for(ModifierHost::Action, Some("pop_in")), Easing::ExpoOut);
    assert_eq!(default_easing_for(ModifierHost::Action, Some("grow_in")), Easing::ExpoOut);
    assert_eq!(default_easing_for(ModifierHost::Action, Some("fade_out")), Easing::EaseIn);
    assert_eq!(default_easing_for(ModifierHost::Action, Some("shrink_out")), Easing::EaseIn);
    assert_eq!(default_easing_for(ModifierHost::Action, Some("remove")), Easing::EaseIn);
    assert_eq!(default_easing_for(ModifierHost::Action, Some("move")), Easing::EaseInOut);
    assert_eq!(
        default_easing_for(ModifierHost::Assignment, Some("x.y")),
        Easing::Linear,
        "assignments keep the old default: an action that expands into them \
             already carries its own timing"
    );
    // Oscillating effects are continuous loops; easing them softens the
    // effect itself.
    assert_eq!(default_easing_for(ModifierHost::Action, Some("shake")), Easing::Linear);
    assert_eq!(default_easing_for(ModifierHost::Action, Some("bounce")), Easing::Linear);
}

#[test]
fn an_explicit_ease_always_wins_over_the_role_default() {
    let ease = |mods: &[Modifier], host, subject| {
        let mut diagnostics = Vec::new();
        let parsed = parse_timing_modifiers(mods, host, subject, &mut diagnostics);
        assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
        parsed
    };
    // A duration is what makes a statement timed; an uneased instant write
    // has no segment to ease.
    let timed = |name: Option<&str>, value: Expr| Modifier {
        name: name.map(str::to_string),
        value,
    };
    let parsed = ease(
        &[timed(None, Expr::Ident("500ms".to_string()))],
        ModifierHost::Action,
        Some("fade_in"),
    );
    assert_eq!(parsed.easing, Easing::ExpoOut, "uneased entrance takes the default");
    assert!(!parsed.ease_authored);
    assert_eq!(
        ease(&[], ModifierHost::Action, Some("fade_in")).easing,
        Easing::Linear,
        "an undated write has no segment to ease"
    );

    let linear = ease(
        &[
            timed(None, Expr::Ident("500ms".to_string())),
            timed(Some("ease"), Expr::Ident("linear".to_string())),
        ],
        ModifierHost::Action,
        Some("fade_in"),
    );
    assert_eq!(linear.easing, Easing::Linear, "`ease: linear` must still mean linear");
    assert!(linear.ease_authored, "the author's intent must be visible to presets");

    let expo = ease(
        &[
            timed(None, Expr::Ident("500ms".to_string())),
            timed(Some("ease"), Expr::Ident("expo_in_out".to_string())),
        ],
        ModifierHost::Assignment,
        Some("box.at"),
    );
    assert_eq!(expo.easing, Easing::ExpoInOut, "an authored curve always wins");
}

#[test]
fn an_uneased_entrance_lands_the_eased_curve_on_its_keyframe() {
    // The default is only real if it reaches the track, not just the parser.
    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }

box: Rect, size: (100, 100), at: (200, 180), color: accent.primary
#0s
fade_in(target: box, duration: 500ms)
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "Parse errors: {errors:?}");
    let report = crate::timeline::Timeline::build_with_diagnostics(
        ast.as_ref().unwrap(),
        &std::collections::HashMap::new(),
    );
    let timeline = report.output;
    let track = timeline.world.tracks.get_id("box").expect("box track");
    let easing =
        timeline
            .world
            .property_keyframe_easing(track, crate::timeline::ActorField::Opacity, 500);
    assert_eq!(easing, Some(Easing::ExpoOut), "the entrance keyframe must carry the default");
}

#[test]
fn bare_easing_and_short_aliases_parse_without_ease_prefix() {
    let timed = |name: Option<&str>, value: Expr| Modifier {
        name: name.map(str::to_string),
        value,
    };
    for (ident, expected) in [
        ("in_out", Easing::EaseInOut),
        ("out", Easing::EaseOut),
        ("in", Easing::EaseIn),
        ("linear", Easing::Linear),
        ("expo_out", Easing::ExpoOut),
    ] {
        let mut diagnostics = Vec::new();
        let parsed = parse_timing_modifiers(
            &[
                timed(None, Expr::Duration(1.5)),
                timed(None, Expr::Ident(ident.to_string())),
            ],
            ModifierHost::Assignment,
            Some("box.at"),
            &mut diagnostics,
        );
        assert!(diagnostics.is_empty(), "bare `{ident}` emitted diagnostics: {diagnostics:?}");
        assert_eq!(parsed.duration_ms, 1500.0);
        assert_eq!(parsed.easing, expected, "bare `{ident}` mapped to wrong curve");
        assert!(parsed.ease_authored);
    }

    // Named `ease: in_out` also works with short aliases.
    let mut diagnostics = Vec::new();
    let named = parse_timing_modifiers(
        &[
            timed(None, Expr::Duration(1.0)),
            timed(Some("ease"), Expr::Ident("in_out".to_string())),
        ],
        ModifierHost::Assignment,
        Some("box.at"),
        &mut diagnostics,
    );
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
    assert_eq!(named.easing, Easing::EaseInOut);
    assert!(named.ease_authored);

    // Conflicting bare easing + named `ease:` emits a duplicate modifier warning.
    let mut conflict_diags = Vec::new();
    let conflicted = parse_timing_modifiers(
        &[
            timed(None, Expr::Duration(1.0)),
            timed(None, Expr::Ident("in_out".to_string())),
            timed(Some("ease"), Expr::Ident("linear".to_string())),
        ],
        ModifierHost::Assignment,
        Some("box.at"),
        &mut conflict_diags,
    );
    assert_eq!(conflicted.easing, Easing::Linear);
    assert!(
        conflict_diags
            .iter()
            .any(|d| d.code == crate::diagnostics::DiagnosticCode::ConflictingModifierKey),
        "expected conflicting modifier warning, got: {conflict_diags:?}"
    );
}

#[test]
fn block_timing_defaults_and_config_ease_follow_precedence_chain() {
    let timed = |name: Option<&str>, value: Expr| Modifier {
        name: name.map(str::to_string),
        value,
    };
    let mut diagnostics = Vec::new();
    let block = parse_block_timing_modifiers(
        &[
            timed(None, Expr::Duration(1.75)),
            timed(None, Expr::Ident("in_out".to_string())),
        ],
        &mut diagnostics,
    );
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
    assert_eq!(block.duration_ms, Some(1750.0));
    assert_eq!(block.easing, Some(Easing::EaseInOut));

    // Statement with no modifiers inherits block duration and block easing.
    let inherited = resolve_timing_with_defaults(
        &[],
        ModifierHost::Assignment,
        Some("box.at"),
        None,
        Some(block),
        Some(Easing::EaseOut),
        &mut diagnostics,
    );
    assert_eq!(inherited.duration_ms, 1750.0);
    assert_eq!(inherited.easing, Easing::EaseInOut);

    // Explicit `[0s]` overrides block duration to instant (0ms).
    let instant = resolve_timing_with_defaults(
        &[timed(None, Expr::Duration(0.0))],
        ModifierHost::Assignment,
        Some("box.at"),
        None,
        Some(block),
        Some(Easing::EaseOut),
        &mut diagnostics,
    );
    assert_eq!(instant.duration_ms, 0.0);

    // Explicit `[out]` keeps block duration while overriding block easing.
    let overridden_ease = resolve_timing_with_defaults(
        &[timed(None, Expr::Ident("out".to_string()))],
        ModifierHost::Assignment,
        Some("box.at"),
        None,
        Some(block),
        Some(Easing::EaseIn),
        &mut diagnostics,
    );
    assert_eq!(overridden_ease.duration_ms, 1750.0);
    assert_eq!(overridden_ease.easing, Easing::EaseOut);

    // Without block defaults, timed assignment inherits config easing.
    let from_config = resolve_timing_with_defaults(
        &[timed(None, Expr::Duration(0.8))],
        ModifierHost::Assignment,
        Some("box.at"),
        None,
        None,
        Some(Easing::EaseInOut),
        &mut diagnostics,
    );
    assert_eq!(from_config.duration_ms, 800.0);
    assert_eq!(from_config.easing, Easing::EaseInOut);

    // Actor declarations never inherit block duration.
    let actor_decl = resolve_timing_with_defaults(
        &[],
        ModifierHost::ActorDeclaration,
        Some("box"),
        None,
        Some(block),
        Some(Easing::EaseInOut),
        &mut diagnostics,
    );
    assert_eq!(actor_decl.duration_ms, 0.0);
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
}
