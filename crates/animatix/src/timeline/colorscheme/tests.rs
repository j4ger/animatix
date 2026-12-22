use super::*;

/// The highlight palette's roles are resolved from the scheme's named
/// colours — the same `color(key)` path every other primitive uses for its
/// `color` property.
#[test]
fn highlight_palette_maps_roles_to_scheme_tokens() {
    let scheme = BuiltInTheme::Studio.resolved(Appearance::Dark);
    let palette = scheme.highlight_palette();
    assert_eq!(palette.keyword, scheme.color("theme.color.danger").unwrap());
    assert_eq!(palette.function, scheme.color("theme.color.accent").unwrap());
    assert_eq!(palette.string, scheme.color("theme.color.ok").unwrap());
    assert_eq!(palette.number, scheme.color("theme.color.accent_2").unwrap());
    assert_eq!(palette.comment, scheme.color("theme.color.ink_muted").unwrap());
    assert_eq!(palette.interpolation, scheme.color("theme.color.info").unwrap());
    assert_eq!(palette.annotation, scheme.color("theme.color.ink_secondary").unwrap());
}

/// A scheme missing the accent tokens still yields a valid palette via the
/// fallbacks (never a dropped/black token).
#[test]
fn highlight_palette_falls_back_when_tokens_missing() {
    let scheme = ResolvedColorscheme {
        name: "sparse".to_string(),
        colors: std::collections::BTreeMap::from([(
            "theme.color.ink".to_string(),
            [0.1, 0.2, 0.3, 1.0],
        )]),
        auto_cycle: Vec::new(),
    };
    let palette = scheme.highlight_palette();
    // accent tokens are absent → every role falls back to theme.color.ink.
    assert_eq!(palette.keyword, [0.1, 0.2, 0.3, 1.0]);
    assert_eq!(palette.function, [0.1, 0.2, 0.3, 1.0]);
}

fn relative_luminance(rgba: [f32; 4]) -> f64 {
    fn channel(c: f32) -> f64 {
        let c = f64::from(c);
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(rgba[0]) + 0.7152 * channel(rgba[1]) + 0.0722 * channel(rgba[2])
}

fn contrast_ratio(a: [f32; 4], b: [f32; 4]) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn builtin_themes_meet_wcag_contrast_in_both_polarities() {
    let polarities = [Appearance::Dark, Appearance::Light];

    for &theme in BuiltInTheme::ALL {
        for polarity in polarities {
            let resolved = theme.resolved(polarity);
            let bg = resolved.color("theme.color.bg").expect("theme.color.bg");
            let surface = resolved.color("theme.color.surface").expect("theme.color.surface");
            let ink = resolved.color("theme.color.ink").expect("theme.color.ink");
            let accent = resolved.color("theme.color.accent").expect("theme.color.accent");

            let ink_bg = contrast_ratio(ink, bg);
            let ink_surface = contrast_ratio(ink, surface);
            let accent_bg = contrast_ratio(accent, bg);

            assert!(ink_bg >= 4.5, "{} ink/bg contrast {ink_bg:.2} < 4.5", resolved.name);
            assert!(
                ink_surface >= 4.5,
                "{} ink/surface contrast {ink_surface:.2} < 4.5",
                resolved.name
            );
            assert!(accent_bg >= 3.0, "{} accent/bg contrast {accent_bg:.2} < 3.0", resolved.name);
            assert_eq!(resolved.auto_cycle.len(), 6, "{} auto_cycle length", resolved.name);
            assert_eq!(
                resolved.colors.len(),
                animatix_syntax::builtins::THEME_COLOR_TOKENS.len(),
                "{} should emit only canonical theme.color.* tokens",
                resolved.name
            );

            for token in animatix_syntax::builtins::THEME_COLOR_TOKENS {
                let key = format!("theme.color.{token}");
                assert!(
                    resolved.color(&key).is_some(),
                    "{} missing unified token {key}",
                    resolved.name
                );
            }
        }
    }
}

#[test]
fn print_neutral_has_white_light_bg_solid_rules_and_stepped_cycle() {
    assert_eq!(BuiltInTheme::ALL.len(), 5);
    assert!(BuiltInTheme::ALL.contains(&BuiltInTheme::PrintNeutral));
    assert_eq!(BuiltInTheme::from_name("print-neutral"), Some(BuiltInTheme::PrintNeutral));
    assert_eq!(BuiltInTheme::PrintNeutral.default_appearance(), Appearance::Light);

    let light = BuiltInTheme::PrintNeutral.resolved(Appearance::Auto);
    assert_eq!(light.color("theme.color.bg"), Some([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(light.color("theme.color.line").unwrap()[3], 1.0);
    assert_eq!(light.color("theme.color.line_subtle").unwrap()[3], 1.0);

    // Luminance-stepped cycle in light mode goes dark -> light monotonically.
    let lums: Vec<f64> = light.auto_cycle.iter().map(|&c| relative_luminance(c)).collect();
    for pair in lums.windows(2) {
        assert!(
            pair[1] > pair[0],
            "expected strictly increasing luminance in light auto_cycle: {lums:?}"
        );
    }

    let dark = BuiltInTheme::PrintNeutral.resolved(Appearance::Dark);
    assert!(dark.color("theme.color.bg").unwrap()[0] < 0.15);
    assert_eq!(dark.color("theme.color.line").unwrap()[3], 1.0);
    assert_eq!(dark.color("theme.color.line_subtle").unwrap()[3], 1.0);
}
