use super::support::build;

#[test]
fn test_colorscheme_primitive_declaration() {
    let timeline = build(
        r#"
let test_scheme = Colorscheme {
    scene.background: hex_color("000000"),
    text.primary: (0.9, 0.95, 1.0),
}
config { colorscheme: "test_scheme" }
"#,
    )
    .output;

    assert_eq!(timeline.colorscheme.name, "test_scheme");
    assert_eq!(timeline.colorscheme.color("scene.background"), Some([0.0, 0.0, 0.0, 1.0]));
    assert_eq!(timeline.colorscheme.color("text.primary"), Some([0.9, 0.95, 1.0, 1.0]));
}

#[test]
fn test_colorscheme_let_declaration() {
    let timeline = build(
        r#"
let test_scheme_let = Colorscheme {
    scene.background: (0.15, 0.25, 0.35),
    text.primary: (0.85, 0.9, 0.95),
}
config { colorscheme: "test_scheme_let" }
"#,
    )
    .output;

    assert_eq!(timeline.colorscheme.name, "test_scheme_let");
    assert_eq!(timeline.colorscheme.color("scene.background"), Some([0.15, 0.25, 0.35, 1.0]));
    assert_eq!(timeline.colorscheme.color("text.primary"), Some([0.85, 0.9, 0.95, 1.0]));
}

#[test]
fn test_colorscheme_inheritance() {
    let timeline = build(
        r#"
let child = Colorscheme {
    extends: "default-dark",
    scene.background: (0.5, 0.5, 0.5),
}
config { colorscheme: "child" }
"#,
    )
    .output;

    assert_eq!(timeline.colorscheme.name, "child");
    assert_eq!(timeline.colorscheme.color("scene.background"), Some([0.5, 0.5, 0.5, 1.0]));
    assert_eq!(timeline.colorscheme.color("text.primary"), Some([1.0, 1.0, 1.0, 1.0]));
}

#[test]
fn test_colorscheme_auto_cycle() {
    let mut timeline = build(
        r#"
let auto_test = Colorscheme {
    auto: ((1.0, 0.0, 0.0), (0.0, 1.0, 0.0)),
}
config { colorscheme: "auto_test" }
a: Ellipse, color: auto
b: Ellipse, color: auto
"#,
    )
    .output;

    let color_a = timeline.auto_color_for_label("a");
    let color_b = timeline.auto_color_for_label("b");

    assert_eq!(color_a, Some([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(color_b, Some([0.0, 1.0, 0.0, 1.0]));
}


#[test]
fn test_builtin_colorschemes_provide_atmosphere_tokens() {
    use crate::timeline::colorscheme::BuiltInColorscheme;

    let schemes = [
        BuiltInColorscheme::DefaultDark,
        BuiltInColorscheme::DefaultLight,
        BuiltInColorscheme::EditorialDark,
        BuiltInColorscheme::Vivid,
        BuiltInColorscheme::Paper,
        BuiltInColorscheme::NeonNight,
    ];
    let required = [
        "surface.elevated",
        "surface.glass",
        "border.subtle",
        "border.strong",
        "shadow.ambient",
        "glow.accent",
    ];
    for scheme in schemes {
        let resolved = scheme.resolved();
        for token in required {
            assert!(
                resolved.color(token).is_some(),
                "built-in scheme {scheme:?} missing atmosphere token `{token}`"
            );
        }
    }

    let timeline = build(
        r#"
config { colorscheme: "editorial-dark" }
card: Rect, size: (240, 120), color: surface.glass, stroke: border.subtle
halo: Ellipse, radius: 60, color: glow.accent
"#,
    )
    .output;
    let card = timeline.world.tracks.get_id("card").expect("card entity");
    let halo = timeline.world.tracks.get_id("halo").expect("halo entity");
    assert_eq!(
        timeline.world.style(card).color.as_ref().map(|t| t.evaluate(0)),
        Some([0.11, 0.16, 0.24, 0.66])
    );
    assert_eq!(
        timeline.world.style(card).stroke_color.as_ref().map(|t| t.evaluate(0)),
        Some([0.85, 0.92, 1.0, 0.13])
    );
    assert_eq!(
        timeline.world.style(halo).color.as_ref().map(|t| t.evaluate(0)),
        Some([0.38, 0.78, 1.0, 0.34])
    );
}
