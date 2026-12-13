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
        let colors = palette.iter().map(|(key, color)| ((*key).to_string(), *color)).collect();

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
}
