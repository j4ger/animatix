//! Shared Editorial theme tokens and 18-role syntax palette loaded from
//! `crates/animatix-gui/src/app/design_tokens/editor-theme.json`.

use std::sync::OnceLock;

use egui::Color32;
use eparts::Theme;
use serde::{Deserialize, Deserializer};

const EMBEDDED_EDITOR_THEME_JSON: &str = include_str!("editor-theme.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SyntaxPalette {
    pub keyframe: Color32,
    pub cue: Color32,
    pub keyword: Color32,
    pub boolean: Color32,
    pub type_name: Color32,
    pub property: Color32,
    pub parameter: Color32,
    pub function: Color32,
    pub label: Color32,
    pub string: Color32,
    pub number: Color32,
    pub enum_member: Color32,
    pub modifier: Color32,
    pub comment: Color32,
    pub variable: Color32,
    pub operator: Color32,
    pub punctuation: Color32,
    pub default: Color32,
}

impl SyntaxPalette {
    pub(crate) const fn editorial_dark() -> Self {
        Self {
            keyframe: Color32::from_rgb(0xff, 0x5a, 0x42),
            cue: Color32::from_rgb(0xf0, 0xbf, 0x68),
            keyword: Color32::from_rgb(0xd8, 0xaf, 0xf1),
            boolean: Color32::from_rgb(0xd8, 0xaf, 0xf1),
            type_name: Color32::from_rgb(0x7d, 0xd3, 0xfc),
            property: Color32::from_rgb(0xb9, 0xb8, 0xf1),
            parameter: Color32::from_rgb(0xf7, 0xc4, 0x8e),
            function: Color32::from_rgb(0xd5, 0xab, 0xfd),
            label: Color32::from_rgb(0x93, 0xc5, 0xfd),
            string: Color32::from_rgb(0xb7, 0xe1, 0x8f),
            number: Color32::from_rgb(0xf2, 0xb8, 0x80),
            enum_member: Color32::from_rgb(0xf6, 0xa8, 0xca),
            modifier: Color32::from_rgb(0x6e, 0xe7, 0xb7),
            comment: Color32::from_rgb(0x8c, 0x91, 0x9b),
            variable: Color32::from_rgb(0xe2, 0xe5, 0xec),
            operator: Color32::from_rgb(0xad, 0xb4, 0xc0),
            punctuation: Color32::from_rgb(0x96, 0x9d, 0xa9),
            default: Color32::from_rgb(0xf7, 0xf7, 0xf5),
        }
    }

    pub(crate) const fn editorial_light() -> Self {
        Self {
            keyframe: Color32::from_rgb(0xc9, 0x27, 0x0d),
            cue: Color32::from_rgb(0x8a, 0x5a, 0x00),
            keyword: Color32::from_rgb(0x7e, 0x33, 0x87),
            boolean: Color32::from_rgb(0x7e, 0x33, 0x87),
            type_name: Color32::from_rgb(0x0f, 0x5b, 0x78),
            property: Color32::from_rgb(0x4b, 0x46, 0x9c),
            parameter: Color32::from_rgb(0x86, 0x50, 0x20),
            function: Color32::from_rgb(0x60, 0x40, 0x91),
            label: Color32::from_rgb(0x1d, 0x4e, 0xd8),
            string: Color32::from_rgb(0x3d, 0x63, 0x14),
            number: Color32::from_rgb(0x9a, 0x4b, 0x1e),
            enum_member: Color32::from_rgb(0x84, 0x36, 0x56),
            modifier: Color32::from_rgb(0x14, 0x6c, 0x43),
            comment: Color32::from_rgb(0x64, 0x68, 0x70),
            variable: Color32::from_rgb(0x27, 0x2b, 0x33),
            operator: Color32::from_rgb(0x52, 0x57, 0x60),
            punctuation: Color32::from_rgb(0x63, 0x68, 0x73),
            default: Color32::from_rgb(0x0d, 0x0e, 0x10),
        }
    }
}

#[derive(Deserialize)]
struct RawSyntaxPalette {
    #[serde(deserialize_with = "deserialize_color")]
    keyframe: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    cue: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    keyword: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    boolean: Color32,
    #[serde(rename = "type", deserialize_with = "deserialize_color")]
    type_name: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    property: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    parameter: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    function: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    label: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    string: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    number: Color32,
    #[serde(rename = "enumMember", deserialize_with = "deserialize_color")]
    enum_member: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    modifier: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    comment: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    variable: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    operator: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    punctuation: Color32,
    #[serde(deserialize_with = "deserialize_color")]
    default: Color32,
}

impl From<RawSyntaxPalette> for SyntaxPalette {
    fn from(raw: RawSyntaxPalette) -> Self {
        Self {
            keyframe: raw.keyframe,
            cue: raw.cue,
            keyword: raw.keyword,
            boolean: raw.boolean,
            type_name: raw.type_name,
            property: raw.property,
            parameter: raw.parameter,
            function: raw.function,
            label: raw.label,
            string: raw.string,
            number: raw.number,
            enum_member: raw.enum_member,
            modifier: raw.modifier,
            comment: raw.comment,
            variable: raw.variable,
            operator: raw.operator,
            punctuation: raw.punctuation,
            default: raw.default,
        }
    }
}

#[derive(Deserialize)]
struct SyntaxPaletteModes {
    dark: Option<RawSyntaxPalette>,
    light: Option<RawSyntaxPalette>,
}

#[derive(Deserialize)]
struct EditorThemeFile {
    #[cfg(feature = "theme-json")]
    #[serde(default)]
    dark: Option<eparts::tokens::theme_json::PartialTheme>,
    #[cfg(feature = "theme-json")]
    #[serde(default)]
    light: Option<eparts::tokens::theme_json::PartialTheme>,
    #[serde(default)]
    syntax: Option<SyntaxPaletteModes>,
}

#[derive(Clone, Debug, PartialEq)]
struct EditorThemeBundle {
    dark_theme: Theme,
    light_theme: Theme,
    dark_syntax: SyntaxPalette,
    light_syntax: SyntaxPalette,
}

impl EditorThemeBundle {
    fn builtin_fallback() -> Self {
        Self {
            dark_theme: Theme::dark(),
            light_theme: Theme::light(),
            dark_syntax: SyntaxPalette::editorial_dark(),
            light_syntax: SyntaxPalette::editorial_light(),
        }
    }
}

fn deserialize_color<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Color32, D::Error> {
    let text = String::deserialize(deserializer)?;
    parse_hex_or_rgba(&text).map_err(serde::de::Error::custom)
}

fn parse_u8_channel(raw: &str, full_text: &str) -> Result<u8, String> {
    let s = raw.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid RGB channel {raw:?} in color {full_text:?}"));
    }
    s.parse::<u8>()
        .map_err(|_| format!("RGB channel out of range 0..=255 in color {full_text:?}"))
}

fn parse_hex_or_rgba(text: &str) -> Result<Color32, String> {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("rgba(") {
        let inner =
            rest.strip_suffix(')').ok_or_else(|| format!("malformed rgba color {text:?}"))?;
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() != 4 {
            return Err(format!("rgba color {text:?} must have 4 components"));
        }
        let r = parse_u8_channel(parts[0], text)?;
        let g = parse_u8_channel(parts[1], text)?;
        let b = parse_u8_channel(parts[2], text)?;
        let a = parts[3]
            .trim()
            .parse::<f32>()
            .map_err(|_| format!("invalid alpha in color {text:?}"))?;
        if !a.is_finite() || !(0.0..=1.0).contains(&a) {
            return Err(format!("alpha out of range 0.0..=1.0 in color {text:?}"));
        }
        let alpha_u8 = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        return Ok(Color32::from_rgba_unmultiplied(r, g, b, alpha_u8));
    }
    if let Some(rest) = trimmed.strip_prefix("rgb(") {
        let inner =
            rest.strip_suffix(')').ok_or_else(|| format!("malformed rgb color {text:?}"))?;
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() != 3 {
            return Err(format!("rgb color {text:?} must have 3 components"));
        }
        let r = parse_u8_channel(parts[0], text)?;
        let g = parse_u8_channel(parts[1], text)?;
        let b = parse_u8_channel(parts[2], text)?;
        return Ok(Color32::from_rgb(r, g, b));
    }
    Color32::from_hex(trimmed).map_err(|e| format!("invalid color {text:?}: {e:?}"))
}

fn parse_editor_theme_json(json: &str) -> Result<EditorThemeBundle, String> {
    let parsed: EditorThemeFile =
        serde_json::from_str(json).map_err(|err| format!("invalid editor theme JSON: {err}"))?;
    #[cfg(feature = "theme-json")]
    let (dark_theme, light_theme) = (
        parsed.dark.unwrap_or_default().apply_to(Theme::dark()),
        parsed.light.unwrap_or_default().apply_to(Theme::light()),
    );
    #[cfg(not(feature = "theme-json"))]
    let (dark_theme, light_theme) = (Theme::dark(), Theme::light());

    let Some(syntax) = parsed.syntax else {
        return Err("editor theme JSON is missing `syntax` section".to_owned());
    };
    let dark_syntax = syntax
        .dark
        .map(SyntaxPalette::from)
        .ok_or_else(|| "editor theme JSON is missing `syntax.dark`".to_owned())?;
    let light_syntax = syntax
        .light
        .map(SyntaxPalette::from)
        .ok_or_else(|| "editor theme JSON is missing `syntax.light`".to_owned())?;
    Ok(EditorThemeBundle {
        dark_theme,
        light_theme,
        dark_syntax,
        light_syntax,
    })
}

fn load_or_fallback(json: &str) -> EditorThemeBundle {
    match parse_editor_theme_json(json) {
        Ok(bundle) => bundle,
        Err(err) => {
            tracing::warn!("Falling back to built-in Editorial theme: {err}");
            EditorThemeBundle::builtin_fallback()
        },
    }
}

fn bundle() -> &'static EditorThemeBundle {
    static BUNDLE: OnceLock<EditorThemeBundle> = OnceLock::new();
    BUNDLE.get_or_init(|| load_or_fallback(EMBEDDED_EDITOR_THEME_JSON))
}

pub(crate) fn default_theme(dark: bool) -> Theme {
    let bundle = bundle();
    if dark {
        bundle.dark_theme
    } else {
        bundle.light_theme
    }
}

pub(crate) fn syntax_palette(dark: bool) -> SyntaxPalette {
    let bundle = bundle();
    if dark {
        bundle.dark_syntax
    } else {
        bundle.light_syntax
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EditorDecorationColors {
    pub find_match_current: Color32,
    pub find_match_other: Color32,
    pub diagnostic_error_underline: Color32,
    pub diagnostic_warning_underline: Color32,
    pub diagnostic_info_underline: Color32,
    pub diagnostic_hint_underline: Color32,
    pub diagnostic_error_bg: Color32,
    pub diagnostic_warning_bg: Color32,
    pub diagnostic_info_bg: Color32,
    pub diagnostic_hint_bg: Color32,
}

pub(crate) fn editor_decoration_colors() -> EditorDecorationColors {
    EditorDecorationColors {
        find_match_current: Color32::from_rgba_unmultiplied(80, 140, 255, 100),
        find_match_other: Color32::from_rgba_unmultiplied(220, 180, 40, 80),
        diagnostic_error_underline: Color32::from_rgb(235, 76, 80),
        diagnostic_warning_underline: Color32::from_rgb(216, 155, 42),
        diagnostic_info_underline: Color32::from_rgb(72, 142, 220),
        diagnostic_hint_underline: Color32::from_rgb(78, 160, 110),
        diagnostic_error_bg: Color32::from_rgba_unmultiplied(255, 60, 60, 55),
        diagnostic_warning_bg: Color32::from_rgba_unmultiplied(255, 200, 80, 75),
        diagnostic_info_bg: Color32::from_rgba_unmultiplied(80, 140, 255, 40),
        diagnostic_hint_bg: Color32::from_rgba_unmultiplied(80, 220, 140, 40),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_editor_theme_parses_both_modes_and_all_18_syntax_roles() {
        let parsed = parse_editor_theme_json(EMBEDDED_EDITOR_THEME_JSON)
            .expect("crates/animatix-gui/src/app/design_tokens/editor-theme.json must parse");
        assert_eq!(parsed.dark_theme.palette.surface.base, Color32::from_rgb(0x08, 0x09, 0x0b));
        assert_eq!(parsed.dark_theme.palette.accent.primary, Color32::from_rgb(0xff, 0x3b, 0x1f));
        assert_eq!(parsed.light_theme.palette.surface.base, Color32::from_rgb(0xff, 0xff, 0xff));
        assert_eq!(parsed.light_theme.palette.accent.primary, Color32::from_rgb(0xd9, 0x2b, 0x0f));

        assert_eq!(parsed.dark_syntax, SyntaxPalette::editorial_dark());
        assert_eq!(parsed.light_syntax, SyntaxPalette::editorial_light());
        assert_eq!(syntax_palette(true).label, Color32::from_rgb(0x93, 0xc5, 0xfd));
        assert_eq!(syntax_palette(false).label, Color32::from_rgb(0x1d, 0x4e, 0xd8));
    }

    #[test]
    fn malformed_editor_theme_json_falls_back_gracefully() {
        for bad in [
            "{ not valid json",
            "{}",
            r##"{"dark":{"surface":{"base":"#090b0f"}}}"##,
        ] {
            let loaded = load_or_fallback(bad);
            assert_eq!(loaded, EditorThemeBundle::builtin_fallback());
        }
    }
}
