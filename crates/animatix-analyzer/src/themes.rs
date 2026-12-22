//! Cascading TOML loader for user-defined custom themes.
//!
//! Discovers and parses both inline `[themes.<name>]` sections inside
//! `animatix.toml` and standalone `themes/<name>.toml` files across global user
//! config and project directories, returning a [`ThemeCatalogRaw`] plus any
//! non-fatal [`ThemeLoadWarning`] diagnostics.

use std::path::Path;

use animatix_core::paths::discover_theme_sources;
use animatix_core::theme::{
    CustomThemeDef, ThemeCatalogRaw, ThemeLoadWarning, ThemeOrigin, ThemePaletteOverrides,
    parse_hex_color,
};

/// Discover and load all custom themes applicable to `anchor` (a scene file or
/// project directory) in low-to-high precedence order:
/// 1. `<config_dir>/themes/*.toml`
/// 2. `<config_dir>/animatix.toml` (`[themes.*]`)
/// 3. `<project_root>/themes/*.toml`
/// 4. `<project_root>/animatix.toml` (`[themes.*]`)
pub fn load_theme_catalog(anchor: Option<&Path>) -> (ThemeCatalogRaw, Vec<ThemeLoadWarning>) {
    let (sources, watched_paths) = discover_theme_sources(anchor);
    let mut catalog = ThemeCatalogRaw {
        themes: Default::default(),
        watched_paths,
    };
    let mut warnings = Vec::new();

    for source in sources {
        let Ok(content) = std::fs::read_to_string(&source.path) else {
            warnings.push(ThemeLoadWarning {
                path: Some(source.path),
                theme_name: None,
                message: "Could not read theme configuration file.".to_string(),
            });
            continue;
        };

        let origin = match (source.is_project, source.is_dir_file) {
            (false, true) => ThemeOrigin::GlobalFile,
            (false, false) => ThemeOrigin::GlobalConfig,
            (true, true) => ThemeOrigin::ProjectFile,
            (true, false) => ThemeOrigin::ProjectConfig,
        };

        if source.is_dir_file {
            let fallback_name =
                source.path.file_stem().and_then(|s| s.to_str()).unwrap_or("custom").to_string();
            if let Some(def) = parse_standalone_theme_toml(
                &content,
                &fallback_name,
                origin,
                Some(&source.path),
                &mut warnings,
            ) {
                catalog.insert(def);
            }
        } else {
            for def in
                parse_animatix_toml_themes(&content, origin, Some(&source.path), &mut warnings)
            {
                catalog.insert(def);
            }
        }
    }

    (catalog, warnings)
}

/// Parse all `[themes.<name>]` tables from an `animatix.toml` document.
pub fn parse_animatix_toml_themes(
    toml_str: &str,
    origin: ThemeOrigin,
    source_path: Option<&Path>,
    warnings: &mut Vec<ThemeLoadWarning>,
) -> Vec<CustomThemeDef> {
    let value: toml::Value = match toml::from_str(toml_str) {
        Ok(v) => v,
        Err(err) => {
            warnings.push(ThemeLoadWarning {
                path: source_path.map(Path::to_path_buf),
                theme_name: None,
                message: format!("Failed to parse TOML while loading themes: {err}"),
            });
            return Vec::new();
        },
    };

    let Some(themes_val) = value.get("themes") else {
        return Vec::new();
    };
    let Some(themes_table) = themes_val.as_table() else {
        warnings.push(ThemeLoadWarning {
            path: source_path.map(Path::to_path_buf),
            theme_name: None,
            message: "Expected `[themes]` to be a TOML table.".to_string(),
        });
        return Vec::new();
    };

    let mut out = Vec::new();
    for (name, entry) in themes_table {
        let Some(table) = entry.as_table() else {
            warnings.push(ThemeLoadWarning {
                path: source_path.map(Path::to_path_buf),
                theme_name: Some(name.clone()),
                message: format!("Expected `[themes.{name}]` to be a TOML table."),
            });
            continue;
        };
        out.push(parse_theme_table(name, table, origin, source_path, warnings));
    }
    out
}

/// Parse a standalone `themes/<name>.toml` file where theme keys sit at the
/// document root.
pub fn parse_standalone_theme_toml(
    toml_str: &str,
    fallback_name: &str,
    origin: ThemeOrigin,
    source_path: Option<&Path>,
    warnings: &mut Vec<ThemeLoadWarning>,
) -> Option<CustomThemeDef> {
    let value: toml::Value = match toml::from_str(toml_str) {
        Ok(v) => v,
        Err(err) => {
            warnings.push(ThemeLoadWarning {
                path: source_path.map(Path::to_path_buf),
                theme_name: Some(fallback_name.to_string()),
                message: format!("Failed to parse theme file: {err}"),
            });
            return None;
        },
    };
    let Some(table) = value.as_table() else {
        warnings.push(ThemeLoadWarning {
            path: source_path.map(Path::to_path_buf),
            theme_name: Some(fallback_name.to_string()),
            message: "Expected theme file root to be a TOML table.".to_string(),
        });
        return None;
    };
    let name = table
        .get("name")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name);
    Some(parse_theme_table(name, table, origin, source_path, warnings))
}

fn parse_theme_table(
    name: &str,
    table: &toml::map::Map<String, toml::Value>,
    origin: ThemeOrigin,
    source_path: Option<&Path>,
    warnings: &mut Vec<ThemeLoadWarning>,
) -> CustomThemeDef {
    let mut def = CustomThemeDef::new(name.trim().to_ascii_lowercase(), origin);
    def.source_path = source_path.map(Path::to_path_buf);

    if let Some(v) = table.get("extends") {
        if let Some(s) = v.as_str() {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                def.extends = Some(trimmed.to_ascii_lowercase());
            }
        } else {
            push_warn(warnings, source_path, name, "`extends` must be a string.");
        }
    }
    if let Some(v) = table.get("default_appearance") {
        if let Some(s) = v.as_str() {
            let lower = s.trim().to_ascii_lowercase();
            if matches!(lower.as_str(), "dark" | "light") {
                def.default_appearance = Some(lower);
            } else {
                push_warn(
                    warnings,
                    source_path,
                    name,
                    "`default_appearance` must be \"dark\" or \"light\".",
                );
            }
        } else {
            push_warn(warnings, source_path, name, "`default_appearance` must be a string.");
        }
    }
    if let Some(v) = table.get("default_easing") {
        if let Some(s) = v.as_str() {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                def.default_easing = Some(trimmed.to_string());
            }
        } else {
            push_warn(warnings, source_path, name, "`default_easing` must be a string.");
        }
    }
    if let Some(v) = table.get("default_render_style") {
        if let Some(s) = v.as_str() {
            let lower = s.trim().to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "none" | "sketch" | "risograph" | "blueprint" | "ink" | "chalk"
            ) {
                def.default_render_style = Some(lower);
            } else {
                push_warn(
                    warnings,
                    source_path,
                    name,
                    "`default_render_style` must be one of \"none\", \"sketch\", \"risograph\", \"blueprint\", \"ink\", or \"chalk\".",
                );
            }
        } else {
            push_warn(warnings, source_path, name, "`default_render_style` must be a string.");
        }
    }
    if let Some(v) = table.get("shape_stroke") {
        if let Some(n) = as_finite_f64(v).filter(|n| *n > 0.0) {
            def.shape_stroke = Some(n);
        } else {
            push_warn(warnings, source_path, name, "`shape_stroke` must be a positive number.");
        }
    }
    if let Some(v) = table.get("shape_spacing") {
        if let Some(arr) = v.as_array()
            && arr.len() == 4
            && let (Some(a), Some(b), Some(c), Some(d)) = (
                as_finite_f64(&arr[0]),
                as_finite_f64(&arr[1]),
                as_finite_f64(&arr[2]),
                as_finite_f64(&arr[3]),
            )
        {
            def.shape_spacing = Some([a, b, c, d]);
        } else {
            push_warn(
                warnings,
                source_path,
                name,
                "`shape_spacing` must be an array of 4 finite numbers.",
            );
        }
    }
    if let Some(v) = table.get("motion_beat") {
        if let Some(n) = as_finite_f64(v).filter(|n| *n > 0.0) {
            def.motion_beat = Some(n);
        } else {
            push_warn(warnings, source_path, name, "`motion_beat` must be a positive number.");
        }
    }
    if let Some(v) = table.get("motion_stagger") {
        if let Some(n) = as_finite_f64(v).filter(|n| *n >= 0.0) {
            def.motion_stagger = Some(n);
        } else {
            push_warn(
                warnings,
                source_path,
                name,
                "`motion_stagger` must be a non-negative number.",
            );
        }
    }
    if let Some(light_val) = table.get("light") {
        if let Some(sub) = light_val.as_table() {
            def.light = parse_palette_table(sub, name, "light", source_path, warnings);
        } else {
            push_warn(warnings, source_path, name, "`light` must be a TOML table.");
        }
    }
    if let Some(dark_val) = table.get("dark") {
        if let Some(sub) = dark_val.as_table() {
            def.dark = parse_palette_table(sub, name, "dark", source_path, warnings);
        } else {
            push_warn(warnings, source_path, name, "`dark` must be a TOML table.");
        }
    }
    def
}

fn parse_palette_table(
    table: &toml::map::Map<String, toml::Value>,
    theme_name: &str,
    polarity: &str,
    source_path: Option<&Path>,
    warnings: &mut Vec<ThemeLoadWarning>,
) -> ThemePaletteOverrides {
    let mut ov = ThemePaletteOverrides::default();
    let mut read_hex = |key: &str| -> Option<[f32; 4]> {
        let val = table.get(key)?;
        match val.as_str().and_then(parse_hex_color) {
            Some(c) => Some(c),
            None => {
                push_warn(
                    warnings,
                    source_path,
                    theme_name,
                    &format!(
                        "`{polarity}.{key}` expects a hex color (#RGB, #RGBA, #RRGGBB, or #RRGGBBAA)."
                    ),
                );
                None
            },
        }
    };

    ov.bg = read_hex("bg");
    ov.surface = read_hex("surface");
    ov.surface_raised = read_hex("surface_raised");
    ov.surface_glass = read_hex("surface_glass");
    ov.scrim = read_hex("scrim");
    ov.ink = read_hex("ink");
    ov.ink_secondary = read_hex("ink_secondary");
    ov.ink_muted = read_hex("ink_muted");
    ov.line_subtle = read_hex("line_subtle");
    ov.line = read_hex("line");
    ov.accent = read_hex("accent");
    ov.accent_2 = read_hex("accent_2");
    ov.info = read_hex("info");
    ov.ok = read_hex("ok");
    ov.warn = read_hex("warn");
    ov.danger = read_hex("danger");

    if let Some(val) = table.get("auto_cycle") {
        if let Some(arr) = val.as_array() {
            let mut parsed = Vec::with_capacity(arr.len());
            let mut valid = !arr.is_empty();
            for item in arr {
                if let Some(c) = item.as_str().and_then(parse_hex_color) {
                    parsed.push(c);
                } else {
                    valid = false;
                    break;
                }
            }
            if valid {
                ov.auto_cycle = Some(parsed);
            } else {
                push_warn(
                    warnings,
                    source_path,
                    theme_name,
                    &format!("`{polarity}.auto_cycle` expects a non-empty array of hex colors."),
                );
            }
        } else {
            push_warn(
                warnings,
                source_path,
                theme_name,
                &format!("`{polarity}.auto_cycle` must be an array of hex colors."),
            );
        }
    }

    ov
}

fn as_finite_f64(v: &toml::Value) -> Option<f64> {
    match v {
        toml::Value::Float(f) if f.is_finite() => Some(*f),
        toml::Value::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

fn push_warn(
    warnings: &mut Vec<ThemeLoadWarning>,
    source_path: Option<&Path>,
    theme_name: &str,
    message: &str,
) {
    warnings.push(ThemeLoadWarning {
        path: source_path.map(Path::to_path_buf),
        theme_name: Some(theme_name.to_string()),
        message: message.to_string(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_animatix_toml_and_standalone_theme_files() {
        let mut warnings = Vec::new();
        let inline = r##"
[lint]
disabled = ["duplicate-label"]

[themes.my_brand]
extends = "paper"
default_appearance = "light"
shape_stroke = 3.0
motion_beat = 0.4

[themes.my_brand.light]
bg = "#faf6ee"
ink = "#1e1b18"
accent = "#c84b28"
"##;
        let defs =
            parse_animatix_toml_themes(inline, ThemeOrigin::ProjectConfig, None, &mut warnings);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].name, "my_brand");
        assert_eq!(defs[0].extends.as_deref(), Some("paper"));
        assert_eq!(defs[0].default_appearance.as_deref(), Some("light"));
        assert!(defs[0].light.bg.is_some());
        assert!(defs[0].light.accent.is_some());

        let standalone = r##"
extends = "chalk"
[dark]
bg = "#0d1b16"
accent = "#6ee7b7"
"##;
        let def = parse_standalone_theme_toml(
            standalone,
            "nordic_pine",
            ThemeOrigin::ProjectFile,
            None,
            &mut warnings,
        )
        .expect("standalone theme");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(def.name, "nordic_pine");
        assert_eq!(def.extends.as_deref(), Some("chalk"));
        assert!(def.dark.bg.is_some());
    }

    #[test]
    fn invalid_hex_emits_warning_without_dropping_valid_fields() {
        let mut warnings = Vec::new();
        let bad = r##"
[themes.broken]
extends = "studio"
[themes.broken.dark]
bg = "not-a-color"
ink = "#f0f0f0"
"##;
        let defs = parse_animatix_toml_themes(bad, ThemeOrigin::ProjectConfig, None, &mut warnings);
        assert_eq!(defs.len(), 1);
        assert!(defs[0].dark.bg.is_none());
        assert!(defs[0].dark.ink.is_some());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn analyzer_includes_custom_themes_in_config_theme_completions() {
        let src = "config { theme:  }";
        let analyzer = crate::Analyzer::new(src).with_custom_themes(vec![(
            "nord".to_string(),
            animatix_core::theme::ThemeOrigin::ProjectConfig,
        )]);
        let items = analyzer.completions_at(0, "config { theme: ".len());
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"studio"), "missing built-in theme: {labels:?}");
        assert!(labels.contains(&"nord"), "missing custom theme: {labels:?}");
        let nord = items.iter().find(|i| i.label == "nord").unwrap();
        assert_eq!(nord.insert_text.as_deref(), Some("\"nord\""));
        assert!(
            nord.detail.as_deref().unwrap_or("").contains("Project"),
            "expected project origin detail, got {:?}",
            nord.detail
        );
    }

    #[test]
    fn parses_and_validates_default_render_style() {
        let mut warnings = Vec::new();
        let src = r##"
[themes.sketchbook]
extends = "paper"
default_render_style = "sketch"

[themes.bad_style]
extends = "studio"
default_render_style = "watercolor"
"##;
        let defs = parse_animatix_toml_themes(src, ThemeOrigin::ProjectConfig, None, &mut warnings);
        assert_eq!(defs.len(), 2);
        let sketch = defs.iter().find(|d| d.name == "sketchbook").unwrap();
        let bad = defs.iter().find(|d| d.name == "bad_style").unwrap();
        assert_eq!(sketch.default_render_style.as_deref(), Some("sketch"));
        assert_eq!(bad.default_render_style, None);
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].message.contains("default_render_style"),
            "expected default_render_style warning, got {:?}",
            warnings[0]
        );
    }
}
