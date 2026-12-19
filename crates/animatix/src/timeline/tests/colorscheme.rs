use super::support::build;
use crate::timeline::colorscheme::{Appearance, BuiltInTheme};

#[test]
fn test_theme_and_appearance_config_selects_palette() {
    let timeline = build(
        r#"
config { theme: "paper", appearance: "light" }
"#,
    )
    .output;

    assert_eq!(timeline.colorscheme.name, "paper-light");
    let expected = BuiltInTheme::Paper.resolved(Appearance::Light);
    assert_eq!(timeline.colorscheme.color("theme.color.bg"), expected.color("theme.color.bg"));
    assert_eq!(timeline.colorscheme.color("theme.color.ink"), expected.color("theme.color.ink"));
    assert_eq!(timeline.background_color.evaluate(0), expected.color("theme.color.bg").unwrap());
}

#[test]
fn test_default_theme_is_studio_dark() {
    let timeline = build("a: Rect, size: (100, 100)\n").output;
    let expected = BuiltInTheme::Studio.resolved(Appearance::Dark);

    assert_eq!(timeline.colorscheme.name, "studio-dark");
    assert_eq!(timeline.colorscheme.color("theme.color.bg"), expected.color("theme.color.bg"));
    assert_eq!(timeline.colorscheme.color("theme.color.ink"), expected.color("theme.color.ink"));
}

#[test]
fn test_theme_auto_cycle() {
    let mut timeline = build(
        r#"
config { theme: "studio", appearance: "dark" }
a: Ellipse, color: auto
b: Ellipse, color: auto
"#,
    )
    .output;

    let expected = BuiltInTheme::Studio.resolved(Appearance::Dark);
    let color_a = timeline.auto_color_for_label("a");
    let color_b = timeline.auto_color_for_label("b");

    assert_eq!(color_a, Some(expected.auto_cycle[0]));
    assert_eq!(color_b, Some(expected.auto_cycle[1]));
}

#[test]
fn test_builtin_themes_provide_all_semantic_tokens() {
    let themes = [
        BuiltInTheme::Studio,
        BuiltInTheme::Paper,
        BuiltInTheme::Chalk,
        BuiltInTheme::Blueprint,
    ];
    let polarities = [Appearance::Dark, Appearance::Light];
    let required = [
        "theme.color.bg",
        "theme.color.surface",
        "theme.color.surface_raised",
        "theme.color.surface_glass",
        "theme.color.scrim",
        "theme.color.ink",
        "theme.color.ink_secondary",
        "theme.color.ink_muted",
        "theme.color.line",
        "theme.color.line_subtle",
        "theme.color.accent",
        "theme.color.accent_2",
        "theme.color.info",
        "theme.color.ok",
        "theme.color.warn",
        "theme.color.danger",
    ];
    for theme in themes {
        for polarity in polarities {
            let resolved = theme.resolved(polarity);
            assert_eq!(resolved.colors.len(), required.len());
            for token in required {
                assert!(
                    resolved.color(token).is_some(),
                    "built-in theme {theme:?}/{polarity:?} missing token `{token}`"
                );
            }
        }
    }

    let timeline = build(
        r#"
config { theme: "studio", appearance: "dark" }
card: Rect, size: (240, 120), color: theme.color.surface_glass, stroke: theme.color.line_subtle
halo: Ellipse, radius: 60, color: with_alpha(theme.color.accent, 0.36)
"#,
    )
    .output;
    let studio = BuiltInTheme::Studio.resolved(Appearance::Dark);
    let card = timeline.world.tracks.get_id("card").expect("card entity");
    let halo = timeline.world.tracks.get_id("halo").expect("halo entity");
    assert_eq!(
        timeline.world.style(card).color.as_ref().map(|t| t.evaluate(0)),
        studio.color("theme.color.surface_glass")
    );
    assert_eq!(
        timeline.world.style(card).stroke_color.as_ref().map(|t| t.evaluate(0)),
        studio.color("theme.color.line_subtle")
    );
    let accent = studio.color("theme.color.accent").unwrap();
    let halo_color = timeline.world.style(halo).color.as_ref().map(|t| t.evaluate(0)).unwrap();
    assert!((halo_color[0] - accent[0]).abs() < 1e-4);
    assert!((halo_color[1] - accent[1]).abs() < 1e-4);
    assert!((halo_color[2] - accent[2]).abs() < 1e-4);
    assert!((halo_color[3] - 0.36).abs() < 1e-4);
}
