//! Pure data contracts for user-defined custom themes shared across core,
//! analyzer/LSP, CLI, GUI, and the timeline engine.
//!
//! Keeping these types in `animatix-core` (dependency-free) lets the engine stay
//! pure and WASM-compatible while CLI, GUI, and LSP load TOML definitions from
//! cascading `animatix.toml` and `themes/<name>.toml` files.

use std::collections::BTreeMap;
use std::path::PathBuf;

/// Where a theme definition originated in the cascading discovery chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeOrigin {
    /// Built-in engine theme (`studio`, `paper`, `chalk`, `blueprint`, `print-neutral`).
    BuiltIn,
    /// Standalone file under `<config_dir>/themes/<name>.toml`.
    GlobalFile,
    /// `[themes.<name>]` table in `<config_dir>/animatix.toml`.
    GlobalConfig,
    /// Standalone file under `<project_root>/themes/<name>.toml`.
    ProjectFile,
    /// `[themes.<name>]` table in `<project_root>/animatix.toml`.
    ProjectConfig,
}

impl ThemeOrigin {
    /// Human-readable short label for UI badges and completion details.
    pub const fn label(self) -> &'static str {
        match self {
            Self::BuiltIn => "Built-in",
            Self::GlobalFile | Self::GlobalConfig => "Global theme",
            Self::ProjectFile | Self::ProjectConfig => "Project theme",
        }
    }
}

/// Optional per-polarity (`light` or `dark`) color overrides for a custom theme.
///
/// Any `None` neutral token is derived from the `extends` base theme via
/// relative-axis projection whenever `bg` or `ink` is overridden; otherwise it
/// inherits the base token verbatim.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemePaletteOverrides {
    pub bg: Option<[f32; 4]>,
    pub surface: Option<[f32; 4]>,
    pub surface_raised: Option<[f32; 4]>,
    pub surface_glass: Option<[f32; 4]>,
    pub scrim: Option<[f32; 4]>,
    pub ink: Option<[f32; 4]>,
    pub ink_secondary: Option<[f32; 4]>,
    pub ink_muted: Option<[f32; 4]>,
    pub line_subtle: Option<[f32; 4]>,
    pub line: Option<[f32; 4]>,
    pub accent: Option<[f32; 4]>,
    pub accent_2: Option<[f32; 4]>,
    pub info: Option<[f32; 4]>,
    pub ok: Option<[f32; 4]>,
    pub warn: Option<[f32; 4]>,
    pub danger: Option<[f32; 4]>,
    pub auto_cycle: Option<Vec<[f32; 4]>>,
}

impl ThemePaletteOverrides {
    /// Returns `true` when every override field is `None`.
    pub fn is_empty(&self) -> bool {
        self.bg.is_none()
            && self.surface.is_none()
            && self.surface_raised.is_none()
            && self.surface_glass.is_none()
            && self.scrim.is_none()
            && self.ink.is_none()
            && self.ink_secondary.is_none()
            && self.ink_muted.is_none()
            && self.line_subtle.is_none()
            && self.line.is_none()
            && self.accent.is_none()
            && self.accent_2.is_none()
            && self.info.is_none()
            && self.ok.is_none()
            && self.warn.is_none()
            && self.danger.is_none()
            && self.auto_cycle.is_none()
    }
}

/// Unresolved user-defined theme parsed from `animatix.toml` or `themes/<name>.toml`.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomThemeDef {
    /// Canonical theme identifier (used in `config { theme: "<name>" }`).
    pub name: String,
    /// Optional base theme name to inherit from (defaults to `"studio"`).
    pub extends: Option<String>,
    /// Optional default polarity (`"dark"` or `"light"`).
    pub default_appearance: Option<String>,
    /// Optional default easing curve name (e.g. `"in_out"`, `"out"`).
    pub default_easing: Option<String>,
    /// Optional default vector render style preset name (e.g. `"sketch"`, `"ink"`).
    pub default_render_style: Option<String>,
    /// Optional default shape stroke width.
    pub shape_stroke: Option<f64>,
    /// Optional default layout spacing `[margin, gap, inset, radius]`.
    pub shape_spacing: Option<[f64; 4]>,
    /// Optional default motion beat duration (seconds).
    pub motion_beat: Option<f64>,
    /// Optional default motion stagger duration (seconds).
    pub motion_stagger: Option<f64>,
    /// Light-polarity color overrides.
    pub light: ThemePaletteOverrides,
    /// Dark-polarity color overrides.
    pub dark: ThemePaletteOverrides,
    /// Discovery origin in the cascading config chain.
    pub origin: ThemeOrigin,
    /// Source file path on disk, if loaded from a file.
    pub source_path: Option<PathBuf>,
}

impl CustomThemeDef {
    /// Create an empty custom theme definition with `name` and `origin`.
    pub fn new(name: impl Into<String>, origin: ThemeOrigin) -> Self {
        Self {
            name: name.into(),
            extends: None,
            default_appearance: None,
            default_easing: None,
            default_render_style: None,
            shape_stroke: None,
            shape_spacing: None,
            motion_beat: None,
            motion_stagger: None,
            light: ThemePaletteOverrides::default(),
            dark: ThemePaletteOverrides::default(),
            origin,
            source_path: None,
        }
    }
}

/// Non-fatal diagnostic emitted when loading or validating custom theme files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeLoadWarning {
    /// File path where the issue occurred, if known.
    pub path: Option<PathBuf>,
    /// Theme name being parsed or resolved, if known.
    pub theme_name: Option<String>,
    /// Human-readable description of the warning.
    pub message: String,
}

/// Collection of raw custom themes discovered for a workspace, together with the
/// filesystem paths that should be watched for hot reload.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeCatalogRaw {
    /// Discovered custom theme definitions keyed by lowercase canonical name.
    pub themes: BTreeMap<String, CustomThemeDef>,
    /// Existing config files and `themes/` directories relevant to this workspace.
    pub watched_paths: Vec<PathBuf>,
}

impl ThemeCatalogRaw {
    /// Returns `true` when no custom themes were discovered.
    pub fn is_empty(&self) -> bool {
        self.themes.is_empty()
    }

    /// Insert or replace a custom theme definition under its canonical lowercase name.
    pub fn insert(&mut self, mut def: CustomThemeDef) {
        let key = def.name.trim().to_ascii_lowercase();
        def.name = key.clone();
        self.themes.insert(key, def);
    }
}

/// Parse a CSS-style hex color string (`#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA`)
/// into normalized `[r, g, b, a]` components in `0.0..=1.0`.
pub fn parse_hex_color(raw: &str) -> Option<[f32; 4]> {
    let hex = raw.trim().strip_prefix('#')?;
    let bytes = hex.as_bytes();
    let nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let pair =
        |hi: u8, lo: u8| -> Option<f32> { Some(f32::from(nibble(hi)? * 16 + nibble(lo)?) / 255.0) };
    let dup = |c: u8| -> Option<f32> {
        let v = nibble(c)?;
        Some(f32::from(v * 16 + v) / 255.0)
    };
    match bytes.len() {
        3 => Some([dup(bytes[0])?, dup(bytes[1])?, dup(bytes[2])?, 1.0]),
        4 => Some([
            dup(bytes[0])?,
            dup(bytes[1])?,
            dup(bytes[2])?,
            dup(bytes[3])?,
        ]),
        6 => Some([
            pair(bytes[0], bytes[1])?,
            pair(bytes[2], bytes[3])?,
            pair(bytes[4], bytes[5])?,
            1.0,
        ]),
        8 => Some([
            pair(bytes[0], bytes[1])?,
            pair(bytes[2], bytes[3])?,
            pair(bytes[4], bytes[5])?,
            pair(bytes[6], bytes[7])?,
        ]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hex_color_supports_short_and_long_forms() {
        assert_eq!(parse_hex_color("#fff"), Some([1.0, 1.0, 1.0, 1.0]));
        assert_eq!(parse_hex_color("#0000"), Some([0.0, 0.0, 0.0, 0.0]));
        let c = parse_hex_color(" #ff8000 ").expect("6-digit hex");
        assert!((c[0] - 1.0).abs() < 1e-4);
        assert!((c[1] - 128.0 / 255.0).abs() < 1e-4);
        assert!(c[2].abs() < 1e-4);
        assert!((c[3] - 1.0).abs() < 1e-4);
        let ca = parse_hex_color("#00ff0080").expect("8-digit hex");
        assert!((ca[1] - 1.0).abs() < 1e-4);
        assert!((ca[3] - 128.0 / 255.0).abs() < 1e-4);
        assert_eq!(parse_hex_color("ff0000"), None);
        assert_eq!(parse_hex_color("#12345"), None);
        assert_eq!(parse_hex_color("#zzzzzz"), None);
    }
}
