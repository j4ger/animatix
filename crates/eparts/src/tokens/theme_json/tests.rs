use std::path::Path;

use crate::tokens::theme::Theme;

use super::*;

/// The macro guard: `full_from` must populate every field, and applying the
/// result back over a *default* theme must reproduce the original exactly.
/// If `partial_group!` ever drops a field (or forgets to bridge a leaf type),
/// the defaulted base shows through and this fails.
fn assert_full_round_trip(original: Theme) {
    let partial = PartialTheme::full_from(original);
    // Every field is present (not the all-empty `PartialTheme::default()`).
    assert_ne!(partial, PartialTheme::default(), "full_from produced no fields");
    let restored = partial.apply_to(Theme::default());
    assert_eq!(restored, original, "full_from -> apply_to(default) changed the theme");
}

#[test]
fn full_from_round_trips_dark_theme() {
    assert_full_round_trip(Theme::dark());
}

#[test]
fn full_from_round_trips_light_theme() {
    assert_full_round_trip(Theme::light());
}

/// `apply_to` with an empty partial must be an identity merge over any base.
#[test]
fn empty_partial_is_identity() {
    assert_eq!(PartialTheme::default().apply_to(Theme::dark()), Theme::dark());
    assert_eq!(PartialTheme::default().apply_to(Theme::light()), Theme::light());
}

#[test]
fn partial_override_keeps_unset_dark_tokens() {
    let json = r##"{
        "name": "Custom",
        "dark": { "surface": { "base": "#112233" } }
    }"##;
    let file = ThemeFile::from_json(json).expect("parse");
    let theme = file.dark_theme();
    assert_eq!(theme.palette.surface.base, egui::Color32::from_rgb(0x11, 0x22, 0x33));
    assert_eq!(theme.palette.surface.panel, Theme::dark().palette.surface.panel);
    assert_eq!(theme.palette.text.primary, Theme::dark().palette.text.primary);
    assert_eq!(
        theme.components.button.primary.normal.bg,
        Theme::dark().components.button.primary.normal.bg
    );
    assert_eq!(theme.elevation.raised, Theme::dark().elevation.raised);
}

#[test]
fn nested_slots_and_shadows_roundtrip() {
    let json = r##"{
        "dark": {
            "button": { "primary": { "hover": { "bg": "#ff0000" } } },
            "elevation": { "raised": { "offset": [0, 4], "blur": 8, "spread": 1, "color": "#000000aa" } }
        }
    }"##;
    let file = ThemeFile::from_json(json).expect("parse");
    let theme = file.dark_theme();
    assert_eq!(theme.components.button.primary.hover.bg, egui::Color32::from_rgb(0xff, 0, 0));
    assert_eq!(theme.elevation.raised.offset, [0, 4]);
    assert_eq!(theme.elevation.raised.blur, 8);
    assert_eq!(theme.elevation.raised.spread, 1);
    assert_eq!(
        theme.elevation.raised.color,
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 0xaa)
    );
}

#[test]
fn unknown_fields_are_rejected() {
    let json = r##"{ "dark": { "unknown_token": "#ff0000" } }"##;
    assert!(ThemeFile::from_json(json).is_err());
}

/// The macro must preserve the hand-written wire representation exactly:
/// absent fields are omitted (not emitted as `null`), present nested groups
/// use the same key names, and colors serialize as hex strings.
#[test]
fn partial_serde_representation_matches_hand_written_shape() {
    // An all-`None` partial serializes to an empty object (omit-when-None).
    assert_eq!(serde_json::to_string(&PartialTheme::default()).unwrap(), "{}");
    assert_eq!(serde_json::to_string(&PartialSlot::default()).unwrap(), "{}");

    // A populated partial emits the original key names and hex colors.
    let partial = PartialTheme::full_from(Theme::dark());
    let value: serde_json::Value = serde_json::to_value(partial).unwrap();
    let obj = value.as_object().expect("theme object");
    for key in [
        "surface",
        "text",
        "accent",
        "status",
        "border",
        "overlay",
        "lines",
        "button",
        "list",
        "tab",
        "menu_item",
        "input",
        "scrollbar",
        "toggle",
        "progress",
        "badge",
        "tag",
        "kbd",
        "tooltip",
        "alert",
        "toast",
        "skeleton",
        "color_picker",
        "easing_curve",
        "elevation",
    ] {
        assert!(obj.contains_key(key), "missing group {key:?}");
    }
    assert_eq!(value["surface"]["base"], Theme::dark().palette.surface.base.to_hex());
    // A nested slot keeps `bg`/`fg`/`border`, and a nested shadow keeps its
    // object shape (`offset`/`blur`/`spread`/`color`).
    assert!(value["button"]["primary"]["normal"]["bg"].is_string());
    assert!(value["elevation"]["raised"]["offset"].is_array());
}

#[test]
fn invalid_color_is_rejected() {
    let json = r##"{ "dark": { "surface": { "base": "not-a-color" } } }"##;
    assert!(ThemeFile::from_json(json).is_err());
}

/// Serde-compat guard: the checked-in example theme file (which predates the
/// macro refactor and the new component groups) must keep loading and
/// merging over the built-in bases.
#[test]
fn existing_example_theme_file_still_loads() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/gallery.theme.json");
    let file = ThemeFile::load(Path::new(path)).expect("load gallery.theme.json");
    assert_eq!(file.name.as_deref(), Some("Gallery JSON Theme"));
    let theme = file.dark_theme();
    // The override applies and missing groups inherit the built-in dark base.
    assert_eq!(theme.palette.surface.base, egui::Color32::from_rgb(0x19, 0x1a, 0x1e));
    assert_eq!(
        theme.components.button.primary.normal.bg,
        Theme::dark().components.button.primary.normal.bg
    );
    assert_eq!(theme.components.toggle.checked.bg, Theme::dark().components.toggle.checked.bg);
    assert_eq!(theme.components.toast.error.accent, Theme::dark().components.toast.error.accent);
}

#[test]
fn serialized_theme_json_stays_flat_after_grouping() {
    // The runtime `Theme` gained `palette`/`components` groups, but the
    // on-disk DTO must keep the historical flat shape so existing
    // `theme.json` files stay valid.
    let file = ThemeFile {
        dark: Some(PartialTheme::full_from(Theme::dark())),
        ..ThemeFile::default()
    };
    let json = serde_json::to_string_pretty(&file).expect("serialize");
    let value: serde_json::Value = serde_json::from_str(&json).expect("parse");
    let dark = value["dark"].as_object().expect("dark object");
    for key in [
        "surface", "text", "accent", "status", "border", "overlay", "lines", "button",
    ] {
        assert!(dark.contains_key(key), "missing flat top-level key {key:?}");
    }
    assert!(!dark.contains_key("palette"), "JSON must not nest under `palette`");
    assert!(!dark.contains_key("components"), "JSON must not nest under `components`");
    assert!(dark["surface"]["base"].is_string());
}

#[test]
fn rgb_and_rgba_colors_parse_and_round_alpha() {
    let json = r##"{
        "dark": {
            "surface": { "base": "rgb(9, 11, 15)", "panel": " rgba(13, 17, 24, 1.0) " },
            "border": {
                "subtle": "rgba(255, 255, 255, 0.09)",
                "default": "rgba(255, 255, 255, 0.5)",
                "strong": "rgba(255, 255, 255, 0.0)"
            },
            "elevation": {
                "raised": { "offset": [0, 2], "blur": 4, "spread": 0, "color": "rgba(0, 0, 0, 0.2)" }
            }
        }
    }"##;
    let file = ThemeFile::from_json(json).expect("parse rgb/rgba");
    let theme = file.dark_theme();
    assert_eq!(theme.palette.surface.base, egui::Color32::from_rgb(9, 11, 15));
    assert_eq!(theme.palette.surface.panel, egui::Color32::from_rgb(13, 17, 24));
    assert_eq!(
        theme.palette.border.subtle,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 23)
    );
    assert_eq!(
        theme.palette.border.default,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 128)
    );
    assert_eq!(theme.palette.border.strong, egui::Color32::TRANSPARENT);
    assert_eq!(theme.elevation.raised.color, egui::Color32::from_rgba_unmultiplied(0, 0, 0, 51));
}

#[test]
fn invalid_rgb_and_rgba_colors_are_rejected() {
    let bad_colors = [
        "rgba(256, 0, 0, 0.5)",
        "rgba(-1, 0, 0, 0.5)",
        "rgba(+10, 0, 0, 0.5)",
        "rgba(255, 255, 255, 1.5)",
        "rgba(255, 255, 255, -0.1)",
        "rgba(255, 255, 255, NaN)",
        "rgba(255, 255, 255)",
        "rgba(255, 255, 255, 0.5, 1)",
        "rgba(255, 255, 255, 0.5) trailing",
        "rgba(255, 255, 255, 0.5",
        "rgb(255, 255)",
        "rgb(255, 255, 255, 0.5)",
        "rgb(255, 255, 255) extra",
        "rgb(999, 0, 0)",
    ];
    for raw in bad_colors {
        let json = serde_json::json!({
            "dark": { "surface": { "base": raw } }
        })
        .to_string();
        assert!(ThemeFile::from_json(&json).is_err(), "expected {raw:?} to be rejected");
    }
}

#[test]
fn editorial_palette_sections_parse_and_match_builtin_themes() {
    let json = r##"{
        "name": "Animatix Editorial",
        "dark": {
            "surface": {
                "base": "#090b0f",
                "panel": "#0d1118",
                "surface": "#11151d",
                "widget": "#161b26",
                "hover": "#1e2534",
                "active": "#283145"
            },
            "text": {
                "primary": "#f5f2eb",
                "secondary": "#98a2b3",
                "muted": "#98a2b3",
                "on_accent": "#090b0f"
            },
            "border": {
                "subtle": "rgba(255, 255, 255, 0.09)",
                "default": "rgba(255, 255, 255, 0.16)",
                "strong": "rgba(255, 255, 255, 0.26)",
                "focus": "#ffad08"
            },
            "accent": {
                "primary": "#ffad08",
                "cyan": "#00cdd6",
                "primary_hover": "#ffc03d",
                "primary_active": "#e09600",
                "faint": "rgba(255, 173, 8, 0.14)",
                "selection": "rgba(255, 173, 8, 0.22)"
            },
            "status": {
                "error": "#ffb6a6",
                "error_faint": "#361d1c",
                "warning": "#f0bf68",
                "info": "#00cdd6"
            }
        },
        "light": {
            "surface": {
                "base": "#f8f6f0",
                "panel": "#fcfbf7",
                "surface": "#efece3",
                "widget": "#f4f1e8",
                "hover": "#e6e2d6",
                "active": "#dad4c5"
            },
            "text": {
                "primary": "#141820",
                "secondary": "#525d6e",
                "muted": "#525d6e",
                "on_accent": "#ffffff"
            },
            "border": {
                "subtle": "rgba(20, 24, 32, 0.12)",
                "default": "rgba(20, 24, 32, 0.22)",
                "strong": "rgba(20, 24, 32, 0.34)",
                "focus": "#b86b00"
            },
            "accent": {
                "primary": "#b86b00",
                "cyan": "#007c85",
                "primary_hover": "#9e5b00",
                "primary_active": "#824a00",
                "faint": "rgba(184, 107, 0, 0.12)",
                "selection": "rgba(184, 107, 0, 0.18)"
            },
            "status": {
                "error": "#a62c1c",
                "error_faint": "#f9e5e2",
                "warning": "#88600f",
                "info": "#007c85"
            }
        }
    }"##;
    let file = ThemeFile::from_json(json).expect("editorial palette JSON parses");
    assert_eq!(file.dark_theme(), Theme::dark());
    assert_eq!(file.light_theme(), Theme::light());
}
