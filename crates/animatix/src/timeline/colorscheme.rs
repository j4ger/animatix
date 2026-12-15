//! Colorscheme resolution and the precedence model for color assignment.
//!
//! Precedence order (lowest to highest):
//! 1. Runtime hardcoded default (white `[1,1,1,1]`)
//! 2. Colorscheme primitive-type defaults (when property omitted)
//! 3. Alias-based declaration defaults (e.g., `color: text.primary`)
//! 4. `color: auto` from scheme auto pool
//! 5. Explicit declaration values
//! 6. Later timed assignments
//! 7. Frame-local reactive overrides (`always`)
//!
//! Colorscheme resolution is build-time, not frame-time, for deterministic preview/export.

use std::collections::BTreeMap;

use crate::ast::{Expr, Property};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::env::{Environment, EvalError, Value};
use crate::timeline::utils::resolve_color_in_env;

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

/// Polarity of a built-in theme (`dark`, `light`, or `auto`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    /// Dark background with light ink.
    Dark,
    /// Light background with dark ink.
    Light,
    /// Defer to the theme's natural default polarity.
    Auto,
}

impl Appearance {
    /// Parse an appearance name (`"dark"`, `"light"`, or `"auto"`).
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }

    /// Resolve `Auto` to `theme.default_appearance()`; concrete polarities pass through unchanged.
    pub fn resolve_for(self, theme: BuiltInTheme) -> Self {
        match self {
            Self::Auto => theme.default_appearance(),
            concrete => concrete,
        }
    }
}

/// Unified built-in visual themes bundling palette, spacing, stroke, and motion defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltInTheme {
    /// Dark-first technical studio theme (deep slate, crisp cyan and violet accents).
    Studio,
    /// Light-first warm print-inspired editorial theme (cream paper, terracotta and teal accents).
    Paper,
    /// Dark-first classroom chalkboard theme (slate-green board, warm chalk and amber accents).
    Chalk,
    /// Dark-first engineering blueprint theme (cobalt drafting ground, crisp cyan and amber accents).
    Blueprint,
}

struct ThemeSpec {
    bg: [f32; 4],
    surface: [f32; 4],
    surface_secondary: [f32; 4],
    surface_raised: [f32; 4],
    surface_glass: [f32; 4],
    scrim: [f32; 4],
    ink: [f32; 4],
    ink_secondary: [f32; 4],
    ink_muted: [f32; 4],
    line_subtle: [f32; 4],
    line: [f32; 4],
    accent: [f32; 4],
    accent_2: [f32; 4],
    info: [f32; 4],
    ok: [f32; 4],
    warn: [f32; 4],
    danger: [f32; 4],
    glow_accent: [f32; 4],
    auto_cycle: [[f32; 4]; 6],
}

impl ThemeSpec {
    fn into_resolved(self, name: String) -> ResolvedColorscheme {
        let mut colors = BTreeMap::new();
        // 19 legacy keys
        colors.insert("scene.background".to_string(), self.bg);
        colors.insert("text.primary".to_string(), self.ink);
        colors.insert("text.secondary".to_string(), self.ink_secondary);
        colors.insert("text.muted".to_string(), self.ink_muted);
        colors.insert("surface.primary".to_string(), self.surface);
        colors.insert("surface.secondary".to_string(), self.surface_secondary);
        colors.insert("accent.primary".to_string(), self.accent);
        colors.insert("accent.secondary".to_string(), self.accent_2);
        colors.insert("accent.info".to_string(), self.info);
        colors.insert("accent.success".to_string(), self.ok);
        colors.insert("accent.warning".to_string(), self.warn);
        colors.insert("accent.danger".to_string(), self.danger);
        colors.insert("stroke.default".to_string(), self.ink);
        colors.insert("surface.elevated".to_string(), self.surface_raised);
        colors.insert("surface.glass".to_string(), self.surface_glass);
        colors.insert("border.subtle".to_string(), self.line_subtle);
        colors.insert("border.strong".to_string(), self.line);
        colors.insert("shadow.ambient".to_string(), self.scrim);
        colors.insert("glow.accent".to_string(), self.glow_accent);
        // 12 unified theme.color.* tokens
        colors.insert("theme.color.bg".to_string(), self.bg);
        colors.insert("theme.color.surface".to_string(), self.surface);
        colors.insert("theme.color.surface_raised".to_string(), self.surface_raised);
        colors.insert("theme.color.scrim".to_string(), self.scrim);
        colors.insert("theme.color.ink".to_string(), self.ink);
        colors.insert("theme.color.ink_muted".to_string(), self.ink_muted);
        colors.insert("theme.color.line".to_string(), self.line);
        colors.insert("theme.color.accent".to_string(), self.accent);
        colors.insert("theme.color.accent_2".to_string(), self.accent_2);
        colors.insert("theme.color.ok".to_string(), self.ok);
        colors.insert("theme.color.warn".to_string(), self.warn);
        colors.insert("theme.color.danger".to_string(), self.danger);

        ResolvedColorscheme {
            name,
            colors,
            auto_cycle: self.auto_cycle.to_vec(),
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

impl BuiltInTheme {
    /// Parse a theme preset name (`"studio"`, `"paper"`, `"chalk"`, or `"blueprint"`).
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "studio" => Some(Self::Studio),
            "paper" => Some(Self::Paper),
            "chalk" => Some(Self::Chalk),
            "blueprint" => Some(Self::Blueprint),
            _ => None,
        }
    }

    /// Canonical lowercase name of this theme preset.
    pub fn name(self) -> &'static str {
        match self {
            Self::Studio => "studio",
            Self::Paper => "paper",
            Self::Chalk => "chalk",
            Self::Blueprint => "blueprint",
        }
    }

    /// Natural default polarity when `appearance` is `Auto` or omitted.
    pub fn default_appearance(self) -> Appearance {
        match self {
            Self::Studio => Appearance::Dark,
            Self::Paper => Appearance::Light,
            Self::Chalk => Appearance::Dark,
            Self::Blueprint => Appearance::Dark,
        }
    }

    /// Default scene easing curve applied when `config { ease: ... }` is omitted.
    pub fn default_easing(self) -> crate::easing::Easing {
        match self {
            Self::Studio | Self::Chalk => crate::easing::Easing::EaseOut,
            Self::Paper | Self::Blueprint => crate::easing::Easing::EaseInOut,
        }
    }

    /// Base spacing tokens `[margin, gap, inset, radius]` at 720p reference scale.
    pub fn shape_spacing(self) -> [f64; 4] {
        match self {
            Self::Studio => [56.0, 24.0, 20.0, 14.0],
            Self::Paper => [64.0, 28.0, 24.0, 8.0],
            Self::Chalk => [52.0, 24.0, 20.0, 12.0],
            Self::Blueprint => [48.0, 20.0, 16.0, 4.0],
        }
    }

    /// Base stroke width (`theme.shape.stroke`) at 720p reference scale.
    pub fn shape_stroke(self) -> f64 {
        match self {
            Self::Studio => 2.5,
            Self::Paper => 2.0,
            Self::Chalk => 3.0,
            Self::Blueprint => 1.75,
        }
    }

    /// Default motion timing `(beat, stagger)` in seconds (`theme.motion.{beat,stagger}`).
    pub fn motion_timing(self) -> (f64, f64) {
        match self {
            Self::Studio => (0.45, 0.08),
            Self::Paper => (0.55, 0.10),
            Self::Chalk => (0.50, 0.09),
            Self::Blueprint => (0.35, 0.06),
        }
    }

    /// Resolve this theme and appearance polarity into a calibrated [`ResolvedColorscheme`].
    pub fn resolved(self, appearance: Appearance) -> ResolvedColorscheme {
        let polarity = appearance.resolve_for(self);
        let is_light = matches!(polarity, Appearance::Light);
        let spec = match (self, is_light) {
            (Self::Studio, false) => ThemeSpec {
                bg: [0.055, 0.067, 0.094, 1.0],
                surface: [0.102, 0.122, 0.165, 1.0],
                surface_secondary: [0.125, 0.149, 0.200, 1.0],
                surface_raised: [0.145, 0.173, 0.231, 1.0],
                surface_glass: [0.102, 0.122, 0.165, 0.68],
                scrim: [0.012, 0.016, 0.028, 0.56],
                ink: [0.945, 0.961, 0.984, 1.0],
                ink_secondary: [0.761, 0.808, 0.875, 1.0],
                ink_muted: [0.620, 0.671, 0.749, 1.0],
                line_subtle: [0.850, 0.910, 1.000, 0.14],
                line: [0.850, 0.910, 1.000, 0.30],
                accent: [0.337, 0.753, 0.980, 1.0],
                accent_2: [0.800, 0.569, 0.969, 1.0],
                info: [0.440, 0.780, 0.980, 1.0],
                ok: [0.270, 0.840, 0.620, 1.0],
                warn: [0.960, 0.770, 0.290, 1.0],
                danger: [0.980, 0.440, 0.490, 1.0],
                glow_accent: [0.337, 0.753, 0.980, 0.36],
                // Okabe-Ito-inspired colorblind-safe 6-color cycle (dark)
                auto_cycle: [
                    [0.337, 0.753, 0.980, 1.0], // sky blue
                    [0.950, 0.640, 0.220, 1.0], // orange
                    [0.270, 0.840, 0.620, 1.0], // bluish green
                    [0.950, 0.870, 0.360, 1.0], // yellow
                    [0.800, 0.569, 0.969, 1.0], // reddish purple
                    [0.960, 0.450, 0.380, 1.0], // vermilion
                ],
            },
            (Self::Studio, true) => ThemeSpec {
                bg: [0.973, 0.980, 0.992, 1.0],
                surface: [0.922, 0.941, 0.969, 1.0],
                surface_secondary: [0.875, 0.902, 0.941, 1.0],
                surface_raised: [1.000, 1.000, 1.000, 1.0],
                surface_glass: [1.000, 1.000, 1.000, 0.76],
                scrim: [0.055, 0.075, 0.125, 0.16],
                ink: [0.082, 0.102, 0.145, 1.0],
                ink_secondary: [0.220, 0.267, 0.341, 1.0],
                ink_muted: [0.341, 0.392, 0.471, 1.0],
                line_subtle: [0.082, 0.102, 0.145, 0.12],
                line: [0.082, 0.102, 0.145, 0.28],
                accent: [0.059, 0.416, 0.780, 1.0],
                accent_2: [0.541, 0.247, 0.769, 1.0],
                info: [0.082, 0.486, 0.769, 1.0],
                ok: [0.059, 0.529, 0.361, 1.0],
                warn: [0.729, 0.471, 0.039, 1.0],
                danger: [0.780, 0.188, 0.239, 1.0],
                glow_accent: [0.059, 0.416, 0.780, 0.22],
                auto_cycle: [
                    [0.059, 0.416, 0.780, 1.0], // blue
                    [0.835, 0.420, 0.039, 1.0], // orange
                    [0.059, 0.529, 0.361, 1.0], // bluish green
                    [0.541, 0.247, 0.769, 1.0], // purple
                    [0.780, 0.188, 0.239, 1.0], // vermilion
                    [0.118, 0.549, 0.690, 1.0], // cyan
                ],
            },
            (Self::Paper, false) => ThemeSpec {
                bg: [0.110, 0.098, 0.086, 1.0],
                surface: [0.165, 0.149, 0.129, 1.0],
                surface_secondary: [0.196, 0.176, 0.153, 1.0],
                surface_raised: [0.220, 0.196, 0.173, 1.0],
                surface_glass: [0.165, 0.149, 0.129, 0.72],
                scrim: [0.031, 0.024, 0.016, 0.58],
                ink: [0.953, 0.929, 0.890, 1.0],
                ink_secondary: [0.816, 0.776, 0.722, 1.0],
                ink_muted: [0.710, 0.667, 0.608, 1.0],
                line_subtle: [0.953, 0.929, 0.890, 0.14],
                line: [0.953, 0.929, 0.890, 0.30],
                accent: [0.910, 0.490, 0.310, 1.0],
                accent_2: [0.349, 0.741, 0.749, 1.0],
                info: [0.439, 0.722, 0.851, 1.0],
                ok: [0.471, 0.780, 0.451, 1.0],
                warn: [0.929, 0.741, 0.310, 1.0],
                danger: [0.929, 0.420, 0.380, 1.0],
                glow_accent: [0.910, 0.490, 0.310, 0.34],
                auto_cycle: [
                    [0.910, 0.490, 0.310, 1.0], // terracotta
                    [0.349, 0.741, 0.749, 1.0], // teal
                    [0.929, 0.741, 0.310, 1.0], // ochre
                    [0.471, 0.780, 0.451, 1.0], // sage
                    [0.780, 0.569, 0.839, 1.0], // plum
                    [0.439, 0.722, 0.851, 1.0], // slate blue
                ],
            },
            (Self::Paper, true) => ThemeSpec {
                bg: [0.969, 0.949, 0.914, 1.0],
                surface: [0.925, 0.898, 0.851, 1.0],
                surface_secondary: [0.878, 0.847, 0.792, 1.0],
                surface_raised: [0.992, 0.984, 0.965, 1.0],
                surface_glass: [0.992, 0.984, 0.965, 0.78],
                scrim: [0.149, 0.118, 0.086, 0.16],
                ink: [0.149, 0.129, 0.106, 1.0],
                ink_secondary: [0.278, 0.247, 0.208, 1.0],
                ink_muted: [0.388, 0.349, 0.302, 1.0],
                line_subtle: [0.149, 0.129, 0.106, 0.12],
                line: [0.149, 0.129, 0.106, 0.28],
                accent: [0.710, 0.267, 0.118, 1.0],
                accent_2: [0.118, 0.427, 0.478, 1.0],
                info: [0.169, 0.439, 0.620, 1.0],
                ok: [0.200, 0.478, 0.220, 1.0],
                warn: [0.690, 0.439, 0.059, 1.0],
                danger: [0.690, 0.149, 0.149, 1.0],
                glow_accent: [0.710, 0.267, 0.118, 0.20],
                auto_cycle: [
                    [0.710, 0.267, 0.118, 1.0], // terracotta
                    [0.118, 0.427, 0.478, 1.0], // teal
                    [0.690, 0.439, 0.059, 1.0], // ochre
                    [0.200, 0.478, 0.220, 1.0], // moss
                    [0.459, 0.278, 0.569, 1.0], // plum
                    [0.169, 0.439, 0.620, 1.0], // steel blue
                ],
            },
            (Self::Chalk, false) => ThemeSpec {
                bg: [0.094, 0.125, 0.114, 1.0],
                surface: [0.137, 0.180, 0.165, 1.0],
                surface_secondary: [0.161, 0.212, 0.192, 1.0],
                surface_raised: [0.184, 0.239, 0.220, 1.0],
                surface_glass: [0.137, 0.180, 0.165, 0.72],
                scrim: [0.024, 0.039, 0.031, 0.58],
                ink: [0.949, 0.945, 0.902, 1.0],
                ink_secondary: [0.808, 0.824, 0.784, 1.0],
                ink_muted: [0.686, 0.718, 0.682, 1.0],
                line_subtle: [0.949, 0.945, 0.902, 0.16],
                line: [0.949, 0.945, 0.902, 0.34],
                accent: [0.969, 0.788, 0.369, 1.0],
                accent_2: [0.478, 0.831, 0.878, 1.0],
                info: [0.529, 0.800, 0.949, 1.0],
                ok: [0.510, 0.851, 0.580, 1.0],
                warn: [0.969, 0.710, 0.349, 1.0],
                danger: [0.961, 0.510, 0.510, 1.0],
                glow_accent: [0.969, 0.788, 0.369, 0.34],
                auto_cycle: [
                    [0.969, 0.788, 0.369, 1.0], // chalk yellow
                    [0.478, 0.831, 0.878, 1.0], // chalk cyan
                    [0.961, 0.549, 0.451, 1.0], // chalk coral
                    [0.510, 0.851, 0.580, 1.0], // chalk mint
                    [0.831, 0.631, 0.929, 1.0], // chalk lavender
                    [0.969, 0.678, 0.349, 1.0], // chalk tangerine
                ],
            },
            (Self::Chalk, true) => ThemeSpec {
                bg: [0.957, 0.965, 0.949, 1.0],
                surface: [0.898, 0.918, 0.894, 1.0],
                surface_secondary: [0.847, 0.875, 0.843, 1.0],
                surface_raised: [0.992, 0.996, 0.988, 1.0],
                surface_glass: [0.992, 0.996, 0.988, 0.78],
                scrim: [0.059, 0.094, 0.078, 0.16],
                ink: [0.106, 0.145, 0.129, 1.0],
                ink_secondary: [0.220, 0.278, 0.255, 1.0],
                ink_muted: [0.329, 0.388, 0.365, 1.0],
                line_subtle: [0.106, 0.145, 0.129, 0.13],
                line: [0.106, 0.145, 0.129, 0.30],
                accent: [0.620, 0.400, 0.039, 1.0],
                accent_2: [0.098, 0.447, 0.510, 1.0],
                info: [0.118, 0.427, 0.639, 1.0],
                ok: [0.137, 0.478, 0.278, 1.0],
                warn: [0.710, 0.388, 0.039, 1.0],
                danger: [0.749, 0.188, 0.220, 1.0],
                glow_accent: [0.620, 0.400, 0.039, 0.20],
                auto_cycle: [
                    [0.620, 0.400, 0.039, 1.0], // warm amber
                    [0.098, 0.447, 0.510, 1.0], // deep teal
                    [0.749, 0.188, 0.220, 1.0], // crimson
                    [0.137, 0.478, 0.278, 1.0], // forest
                    [0.451, 0.251, 0.620, 1.0], // violet
                    [0.118, 0.427, 0.639, 1.0], // cobalt
                ],
            },
            (Self::Blueprint, false) => ThemeSpec {
                bg: [0.047, 0.102, 0.212, 1.0],
                surface: [0.078, 0.157, 0.302, 1.0],
                surface_secondary: [0.098, 0.184, 0.345, 1.0],
                surface_raised: [0.114, 0.212, 0.388, 1.0],
                surface_glass: [0.078, 0.157, 0.302, 0.70],
                scrim: [0.012, 0.031, 0.078, 0.60],
                ink: [0.929, 0.965, 1.000, 1.0],
                ink_secondary: [0.761, 0.855, 0.969, 1.0],
                ink_muted: [0.651, 0.761, 0.902, 1.0],
                line_subtle: [0.651, 0.831, 1.000, 0.18],
                line: [0.651, 0.831, 1.000, 0.38],
                accent: [0.369, 0.831, 1.000, 1.0],
                accent_2: [1.000, 0.749, 0.329, 1.0],
                info: [0.471, 0.839, 1.000, 1.0],
                ok: [0.349, 0.890, 0.678, 1.0],
                warn: [1.000, 0.749, 0.329, 1.0],
                danger: [1.000, 0.478, 0.510, 1.0],
                glow_accent: [0.369, 0.831, 1.000, 0.40],
                auto_cycle: [
                    [0.369, 0.831, 1.000, 1.0], // cyan
                    [1.000, 0.749, 0.329, 1.0], // amber
                    [0.349, 0.890, 0.678, 1.0], // emerald
                    [0.980, 0.910, 0.451, 1.0], // lemon
                    [0.839, 0.620, 1.000, 1.0], // violet
                    [1.000, 0.478, 0.510, 1.0], // coral
                ],
            },
            (Self::Blueprint, true) => ThemeSpec {
                bg: [0.937, 0.965, 0.996, 1.0],
                surface: [0.867, 0.918, 0.976, 1.0],
                surface_secondary: [0.808, 0.875, 0.953, 1.0],
                surface_raised: [0.988, 0.996, 1.000, 1.0],
                surface_glass: [0.988, 0.996, 1.000, 0.78],
                scrim: [0.039, 0.094, 0.212, 0.16],
                ink: [0.059, 0.133, 0.278, 1.0],
                ink_secondary: [0.149, 0.251, 0.431, 1.0],
                ink_muted: [0.247, 0.361, 0.529, 1.0],
                line_subtle: [0.059, 0.133, 0.278, 0.14],
                line: [0.059, 0.133, 0.278, 0.32],
                accent: [0.055, 0.369, 0.741, 1.0],
                accent_2: [0.678, 0.361, 0.039, 1.0],
                info: [0.059, 0.447, 0.729, 1.0],
                ok: [0.059, 0.490, 0.341, 1.0],
                warn: [0.678, 0.361, 0.039, 1.0],
                danger: [0.749, 0.161, 0.220, 1.0],
                glow_accent: [0.055, 0.369, 0.741, 0.22],
                auto_cycle: [
                    [0.055, 0.369, 0.741, 1.0], // cobalt
                    [0.678, 0.361, 0.039, 1.0], // ochre
                    [0.059, 0.490, 0.341, 1.0], // emerald
                    [0.490, 0.220, 0.710, 1.0], // purple
                    [0.749, 0.161, 0.220, 1.0], // vermilion
                    [0.059, 0.447, 0.729, 1.0], // cerulean
                ],
            },
        };
        let suffix = if is_light { "light" } else { "dark" };
        spec.into_resolved(format!("{}-{suffix}", self.name()))
    }
}

#[derive(Clone, Debug)]
/// A fully-resolved colorscheme with named colors and an auto-assignment cycle.
pub struct ResolvedColorscheme {
    /// Name of the colorscheme.
    pub name: String,
    /// Map of color keys to RGBA values.
    pub colors: BTreeMap<String, [f32; 4]>,
    /// Pool of colors for automatic assignment.
    pub auto_cycle: Vec<[f32; 4]>,
}

impl ResolvedColorscheme {
    /// Look up a color by its key.
    pub fn color(&self, key: &str) -> Option<[f32; 4]> {
        self.colors.get(key).copied()
    }

    /// Inject all defined colors into the runtime environment.
    pub fn seed_environment(&self, env: &mut Environment) {
        for (key, color) in &self.colors {
            env.set_host_global(
                key,
                Value::Color([
                    color[0] as f64,
                    color[1] as f64,
                    color[2] as f64,
                    color[3] as f64,
                ]),
            );
        }
    }

    /// Build a ResolvedColorscheme from a list of AST properties.
    pub fn from_properties(
        name: String,
        properties: &[Property],
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<Self> {
        let mut colors = BTreeMap::new();
        let mut auto_cycle = Vec::new();

        let env = Environment::new();
        for prop in properties {
            let mut parse = |value: &Expr| match resolve_color_in_env(value, &env) {
                Ok(Some(color)) => Some(color),
                Err(
                    error @ (EvalError::StringInColor | EvalError::ColorChannelOutOfRange { .. }),
                ) => {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::TypeMismatch,
                            DiagnosticPhase::Build,
                            error.to_string(),
                        )
                        .with_subject(format!("{name}.{}", prop.name)),
                    );
                    None
                },
                _ => {
                    diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::InvalidColorschemeData,
                            DiagnosticPhase::Build,
                            format!("Colorscheme '{name}' property '{}' has invalid color value; skipping.", prop.name),
                        )
                        .with_subject(&prop.name),
                    );
                    None
                },
            };
            if prop.name == "auto" {
                if let Expr::Tuple(items) = &prop.value {
                    auto_cycle.extend(items.iter().filter_map(parse));
                }
            } else if let Some(color) = parse(&prop.value) {
                colors.insert(prop.name.clone(), color);
            }
        }

        Some(ResolvedColorscheme {
            name,
            colors,
            auto_cycle,
        })
    }

    /// Merge this colorscheme on top of a base, inheriting missing colors.
    pub fn merge_with_base(&mut self, base: &ResolvedColorscheme) {
        let mut merged = base.colors.clone();
        merged.extend(self.colors.clone());
        self.colors = merged;

        if self.auto_cycle.is_empty() {
            self.auto_cycle = base.auto_cycle.clone();
        }
    }

    /// Returns the appropriate default color for a primitive and property.
    pub fn default_color_for_primitive(
        &self,
        primitive: &dyn crate::primitives::Primitive,
        caps: &crate::timeline::ActorCaps,
        property: &str,
    ) -> Option<[f32; 4]> {
        let key = primitive.default_color_key(property, caps)?;
        self.color(key)
    }

    /// Build the `Code` syntax-highlighting palette from this colorscheme,
    /// mapping each token role to a named scheme colour (with fallbacks so a
    /// scheme missing a token still yields a usable palette). This is the same
    /// `self.color(key)` resolution other primitives use for their `color`
    /// property — just eight roles instead of one, resolved once at build.
    pub fn highlight_palette(&self) -> crate::renderer::text::HighlightPalette {
        // First present key wins; final fallback keeps the render valid.
        let pick = |keys: &[&str], fallback: [f32; 4]| -> [f32; 4] {
            keys.iter().find_map(|k| self.color(k)).unwrap_or(fallback)
        };
        let text_primary = pick(&["text.primary"], [1.0, 1.0, 1.0, 1.0]);
        crate::renderer::text::HighlightPalette {
            keyword: pick(&["accent.danger"], text_primary),
            function: pick(&["accent.primary"], text_primary),
            string: pick(&["accent.success"], text_primary),
            number: pick(&["accent.secondary"], text_primary),
            comment: pick(&["text.muted", "text.secondary"], [0.6, 0.6, 0.65, 1.0]),
            interpolation: pick(&["accent.info"], text_primary),
            escape: pick(&["accent.info", "accent.primary"], text_primary),
            annotation: pick(&["text.secondary", "text.muted"], text_primary),
        }
    }
}

#[cfg(test)]
mod tests {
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
                assert!(
                    accent_bg >= 3.0,
                    "{} accent/bg contrast {accent_bg:.2} < 3.0",
                    resolved.name
                );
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
}
