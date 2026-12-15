use super::*;

/// The highlight palette's roles are resolved from the scheme's named
/// colours — the same `color(key)` path every other primitive uses for its
/// `color` property.
#[test]
fn highlight_palette_maps_roles_to_scheme_tokens() {
    let scheme = BuiltInColorscheme::DefaultDark.resolved();
    let palette = scheme.highlight_palette();
    assert_eq!(palette.keyword, scheme.color("accent.danger").unwrap());
    assert_eq!(palette.function, scheme.color("accent.primary").unwrap());
    assert_eq!(palette.string, scheme.color("accent.success").unwrap());
    assert_eq!(palette.number, scheme.color("accent.secondary").unwrap());
    assert_eq!(palette.comment, scheme.color("text.muted").unwrap());
}

/// A scheme missing the accent tokens still yields a valid palette via the
/// fallbacks (never a dropped/black token).
#[test]
fn highlight_palette_falls_back_when_tokens_missing() {
    let scheme = ResolvedColorscheme {
        name: "sparse".to_string(),
        colors: std::collections::BTreeMap::from([(
            "text.primary".to_string(),
            [0.1, 0.2, 0.3, 1.0],
        )]),
        auto_cycle: Vec::new(),
    };
    let palette = scheme.highlight_palette();
    // accent.* are absent → every role falls back to text.primary.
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
    let themes = [
        BuiltInTheme::Studio,
        BuiltInTheme::Paper,
        BuiltInTheme::Chalk,
        BuiltInTheme::Blueprint,
    ];
    let polarities = [Appearance::Dark, Appearance::Light];

    for theme in themes {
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

    // Legacy built-in colorschemes also seed unified theme.color.* tokens.
    for scheme in [
        BuiltInColorscheme::DefaultDark,
        BuiltInColorscheme::DefaultLight,
        BuiltInColorscheme::EditorialDark,
        BuiltInColorscheme::Vivid,
        BuiltInColorscheme::Paper,
        BuiltInColorscheme::NeonNight,
    ] {
        let resolved = scheme.resolved();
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
