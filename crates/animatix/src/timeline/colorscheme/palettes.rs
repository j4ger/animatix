use std::collections::BTreeMap;

use super::ResolvedColorscheme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Built-in colorscheme presets.
pub enum BuiltInColorscheme {
    /// Dark theme with blue accents.
    DefaultDark,
    /// Light theme with blue accents.
    DefaultLight,
    /// Editorial dark theme with refined contrast.
    EditorialDark,
    /// High-energy saturated palette on near-black — demo/trailer material.
    Vivid,
    /// Warm light "paper" theme — daytime, editorial, print-adjacent.
    Paper,
    /// Neon-on-charcoal night theme for glow/screen-blend material.
    NeonNight,
}

/// `(name, rgba)` rows of a built-in palette.
type ColorPalette = &'static [(&'static str, [f32; 4])];

const DEFAULT_DARK_COLORS: ColorPalette = &[
    ("scene.background", [0.0, 0.0, 0.0, 1.0]),
    ("text.primary", [1.0, 1.0, 1.0, 1.0]),
    ("text.secondary", [0.75, 0.8, 0.88, 1.0]),
    ("text.muted", [0.5, 0.55, 0.6, 1.0]),
    ("surface.primary", [0.11, 0.16, 0.24, 1.0]),
    ("surface.secondary", [0.18, 0.21, 0.27, 1.0]),
    ("accent.primary", [0.38, 0.78, 1.0, 1.0]),
    ("accent.secondary", [0.85, 0.55, 0.95, 1.0]),
    ("accent.info", [0.50, 0.80, 0.95, 1.0]),
    ("accent.success", [0.35, 0.86, 0.63, 1.0]),
    ("accent.warning", [0.98, 0.83, 0.44, 1.0]),
    ("accent.danger", [1.0, 0.46, 0.54, 1.0]),
    ("stroke.default", [1.0, 1.0, 1.0, 1.0]),
    ("surface.elevated", [0.15, 0.21, 0.30, 1.0]),
    ("surface.glass", [0.14, 0.19, 0.28, 0.62]),
    ("border.subtle", [1.0, 1.0, 1.0, 0.12]),
    ("border.strong", [1.0, 1.0, 1.0, 0.28]),
    ("shadow.ambient", [0.0, 0.0, 0.0, 0.45]),
    ("glow.accent", [0.38, 0.78, 1.0, 0.36]),
];

const DEFAULT_LIGHT_COLORS: ColorPalette = &[
    ("scene.background", [0.97, 0.98, 1.0, 1.0]),
    ("text.primary", [0.08, 0.1, 0.14, 1.0]),
    ("text.secondary", [0.27, 0.33, 0.4, 1.0]),
    ("text.muted", [0.58, 0.62, 0.68, 1.0]),
    ("surface.primary", [0.9, 0.93, 0.97, 1.0]),
    ("surface.secondary", [0.84, 0.88, 0.93, 1.0]),
    ("accent.primary", [0.16, 0.48, 0.88, 1.0]),
    ("accent.secondary", [0.65, 0.35, 0.85, 1.0]),
    ("accent.info", [0.25, 0.65, 0.90, 1.0]),
    ("accent.success", [0.18, 0.66, 0.46, 1.0]),
    ("accent.warning", [0.86, 0.62, 0.12, 1.0]),
    ("accent.danger", [0.84, 0.29, 0.35, 1.0]),
    ("stroke.default", [0.08, 0.1, 0.14, 1.0]),
    ("surface.elevated", [0.99, 0.995, 1.0, 1.0]),
    ("surface.glass", [1.0, 1.0, 1.0, 0.72]),
    ("border.subtle", [0.08, 0.1, 0.14, 0.10]),
    ("border.strong", [0.08, 0.1, 0.14, 0.24]),
    ("shadow.ambient", [0.05, 0.08, 0.14, 0.16]),
    ("glow.accent", [0.16, 0.48, 0.88, 0.24]),
];

const EDITORIAL_DARK_COLORS: ColorPalette = &[
    ("scene.background", [0.04, 0.06, 0.09, 1.0]),
    ("text.primary", [0.97, 0.98, 1.0, 1.0]),
    ("text.secondary", [0.73, 0.8, 0.89, 1.0]),
    ("text.muted", [0.5, 0.56, 0.65, 1.0]),
    ("surface.primary", [0.11, 0.16, 0.24, 1.0]),
    ("surface.secondary", [0.17, 0.22, 0.3, 1.0]),
    ("accent.primary", [0.38, 0.78, 1.0, 1.0]),
    ("accent.secondary", [0.82, 0.58, 0.92, 1.0]),
    ("accent.info", [0.52, 0.78, 0.93, 1.0]),
    ("accent.success", [0.35, 0.86, 0.63, 1.0]),
    ("accent.warning", [0.98, 0.83, 0.44, 1.0]),
    ("accent.danger", [1.0, 0.46, 0.54, 1.0]),
    ("stroke.default", [0.97, 0.98, 1.0, 1.0]),
    ("surface.elevated", [0.15, 0.21, 0.31, 1.0]),
    ("surface.glass", [0.11, 0.16, 0.24, 0.66]),
    ("border.subtle", [0.85, 0.92, 1.0, 0.13]),
    ("border.strong", [0.85, 0.92, 1.0, 0.30]),
    ("shadow.ambient", [0.01, 0.02, 0.04, 0.52]),
    ("glow.accent", [0.38, 0.78, 1.0, 0.34]),
];

const VIVID_COLORS: ColorPalette = &[
    ("scene.background", [0.055, 0.04, 0.11, 1.0]),
    ("text.primary", [1.0, 0.98, 0.95, 1.0]),
    ("text.secondary", [0.86, 0.82, 0.95, 1.0]),
    ("text.muted", [0.62, 0.58, 0.75, 1.0]),
    ("surface.primary", [0.13, 0.1, 0.24, 1.0]),
    ("surface.secondary", [0.2, 0.15, 0.35, 1.0]),
    ("accent.primary", [1.0, 0.42, 0.31, 1.0]),
    ("accent.secondary", [0.4, 0.94, 0.78, 1.0]),
    ("accent.info", [0.36, 0.68, 1.0, 1.0]),
    ("accent.success", [0.55, 0.9, 0.35, 1.0]),
    ("accent.warning", [1.0, 0.78, 0.26, 1.0]),
    ("accent.danger", [1.0, 0.25, 0.45, 1.0]),
    ("stroke.default", [0.85, 0.8, 1.0, 1.0]),
    ("surface.elevated", [0.18, 0.13, 0.33, 1.0]),
    ("surface.glass", [0.16, 0.12, 0.30, 0.64]),
    ("border.subtle", [0.86, 0.82, 0.98, 0.16]),
    ("border.strong", [0.86, 0.82, 0.98, 0.36]),
    ("shadow.ambient", [0.02, 0.01, 0.06, 0.56]),
    ("glow.accent", [1.0, 0.42, 0.31, 0.42]),
];

const PAPER_COLORS: ColorPalette = &[
    ("scene.background", [0.965, 0.945, 0.905, 1.0]),
    ("text.primary", [0.16, 0.14, 0.11, 1.0]),
    ("text.secondary", [0.38, 0.34, 0.28, 1.0]),
    ("text.muted", [0.6, 0.56, 0.5, 1.0]),
    ("surface.primary", [0.99, 0.98, 0.955, 1.0]),
    ("surface.secondary", [0.92, 0.895, 0.85, 1.0]),
    ("accent.primary", [0.72, 0.28, 0.12, 1.0]),
    ("accent.secondary", [0.16, 0.4, 0.55, 1.0]),
    ("accent.info", [0.3, 0.5, 0.62, 1.0]),
    ("accent.success", [0.3, 0.52, 0.24, 1.0]),
    ("accent.warning", [0.78, 0.5, 0.08, 1.0]),
    ("accent.danger", [0.7, 0.16, 0.14, 1.0]),
    ("stroke.default", [0.2, 0.18, 0.15, 1.0]),
    ("surface.elevated", [1.0, 0.992, 0.975, 1.0]),
    ("surface.glass", [0.99, 0.98, 0.955, 0.76]),
    ("border.subtle", [0.2, 0.18, 0.15, 0.12]),
    ("border.strong", [0.2, 0.18, 0.15, 0.28]),
    ("shadow.ambient", [0.16, 0.12, 0.08, 0.14]),
    ("glow.accent", [0.72, 0.28, 0.12, 0.22]),
];

const NEON_NIGHT_COLORS: ColorPalette = &[
    ("scene.background", [0.05, 0.055, 0.07, 1.0]),
    ("text.primary", [0.92, 0.96, 1.0, 1.0]),
    ("text.secondary", [0.66, 0.74, 0.85, 1.0]),
    ("text.muted", [0.45, 0.52, 0.62, 1.0]),
    ("surface.primary", [0.09, 0.1, 0.13, 1.0]),
    ("surface.secondary", [0.13, 0.15, 0.19, 1.0]),
    ("accent.primary", [0.2, 1.0, 0.85, 1.0]),
    ("accent.secondary", [1.0, 0.35, 0.75, 1.0]),
    ("accent.info", [0.3, 0.55, 1.0, 1.0]),
    ("accent.success", [0.55, 1.0, 0.4, 1.0]),
    ("accent.warning", [1.0, 0.62, 0.25, 1.0]),
    ("accent.danger", [1.0, 0.2, 0.35, 1.0]),
    ("stroke.default", [0.55, 0.95, 0.9, 1.0]),
    ("surface.elevated", [0.13, 0.15, 0.20, 1.0]),
    ("surface.glass", [0.09, 0.11, 0.15, 0.60]),
    ("border.subtle", [0.2, 1.0, 0.85, 0.20]),
    ("border.strong", [0.2, 1.0, 0.85, 0.45]),
    ("shadow.ambient", [0.0, 0.0, 0.02, 0.62]),
    ("glow.accent", [0.2, 1.0, 0.85, 0.48]),
];

impl BuiltInColorscheme {
    /// Parse a colorscheme name into a built-in variant.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "default-dark" => Some(Self::DefaultDark),
            "default-light" => Some(Self::DefaultLight),
            "editorial-dark" => Some(Self::EditorialDark),
            "vivid" => Some(Self::Vivid),
            "paper" => Some(Self::Paper),
            "neon-night" => Some(Self::NeonNight),
            _ => None,
        }
    }

    /// Resolve this built-in colorscheme into a full color map.
    pub fn resolved(self) -> ResolvedColorscheme {
        let (palette, auto_cycle): (ColorPalette, Vec<[f32; 4]>) = match self {
            Self::DefaultDark => (
                DEFAULT_DARK_COLORS,
                vec![
                    [0.38, 0.78, 1.0, 1.0],
                    [0.85, 0.55, 0.95, 1.0],
                    [0.50, 0.80, 0.95, 1.0],
                    [0.35, 0.86, 0.63, 1.0],
                    [1.0, 0.46, 0.54, 1.0],
                    [0.98, 0.83, 0.44, 1.0],
                ],
            ),
            Self::DefaultLight => (
                DEFAULT_LIGHT_COLORS,
                vec![
                    [0.16, 0.48, 0.88, 1.0],
                    [0.65, 0.35, 0.85, 1.0],
                    [0.25, 0.65, 0.90, 1.0],
                    [0.18, 0.66, 0.46, 1.0],
                    [0.84, 0.29, 0.35, 1.0],
                    [0.86, 0.62, 0.12, 1.0],
                ],
            ),
            Self::EditorialDark => (
                EDITORIAL_DARK_COLORS,
                vec![
                    [0.38, 0.78, 1.0, 1.0],
                    [0.82, 0.58, 0.92, 1.0],
                    [0.52, 0.78, 0.93, 1.0],
                    [0.35, 0.86, 0.63, 1.0],
                    [1.0, 0.46, 0.54, 1.0],
                    [0.98, 0.83, 0.44, 1.0],
                ],
            ),
            Self::Vivid => (
                VIVID_COLORS,
                vec![
                    [1.0, 0.42, 0.31, 1.0],
                    [0.4, 0.94, 0.78, 1.0],
                    [0.36, 0.68, 1.0, 1.0],
                    [1.0, 0.78, 0.26, 1.0],
                    [1.0, 0.25, 0.45, 1.0],
                    [0.55, 0.9, 0.35, 1.0],
                ],
            ),
            Self::Paper => (
                PAPER_COLORS,
                vec![
                    [0.72, 0.28, 0.12, 1.0],
                    [0.16, 0.4, 0.55, 1.0],
                    [0.3, 0.52, 0.24, 1.0],
                    [0.78, 0.5, 0.08, 1.0],
                    [0.7, 0.16, 0.14, 1.0],
                    [0.45, 0.38, 0.6, 1.0],
                ],
            ),
            Self::NeonNight => (
                NEON_NIGHT_COLORS,
                vec![
                    [0.2, 1.0, 0.85, 1.0],
                    [1.0, 0.35, 0.75, 1.0],
                    [0.3, 0.55, 1.0, 1.0],
                    [1.0, 0.62, 0.25, 1.0],
                    [0.55, 1.0, 0.4, 1.0],
                    [0.75, 0.5, 1.0, 1.0],
                ],
            ),
        };
        let mut colors: BTreeMap<String, [f32; 4]> =
            palette.iter().map(|(key, color)| ((*key).to_string(), *color)).collect();
        seed_unified_theme_colors(&mut colors);

        let name = match self {
            Self::DefaultDark => "default-dark",
            Self::DefaultLight => "default-light",
            Self::EditorialDark => "editorial-dark",
            Self::Vivid => "vivid",
            Self::Paper => "paper",
            Self::NeonNight => "neon-night",
        };

        ResolvedColorscheme {
            name: name.to_string(),
            colors,
            auto_cycle,
        }
    }
}

fn seed_unified_theme_colors(colors: &mut BTreeMap<String, [f32; 4]>) {
    const MAPPINGS: &[(&str, &[&str])] = &[
        ("theme.color.bg", &["scene.background"]),
        ("theme.color.surface", &["surface.primary"]),
        ("theme.color.surface_raised", &["surface.elevated", "surface.secondary"]),
        ("theme.color.scrim", &["shadow.ambient"]),
        ("theme.color.ink", &["text.primary"]),
        ("theme.color.ink_muted", &["text.muted", "text.secondary"]),
        ("theme.color.line", &["border.strong", "stroke.default"]),
        ("theme.color.accent", &["accent.primary"]),
        ("theme.color.accent_2", &["accent.secondary"]),
        ("theme.color.ok", &["accent.success"]),
        ("theme.color.warn", &["accent.warning"]),
        ("theme.color.danger", &["accent.danger"]),
    ];
    for &(unified, sources) in MAPPINGS {
        if !colors.contains_key(unified)
            && let Some(color) = sources.iter().find_map(|key| colors.get(*key).copied())
        {
            colors.insert(unified.to_string(), color);
        }
    }
}
