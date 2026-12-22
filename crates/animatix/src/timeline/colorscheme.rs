//! Colorscheme resolution and the precedence model for color assignment.
//!
//! Precedence order (lowest to highest):
//! 1. Runtime hardcoded default (white `[1,1,1,1]`)
//! 2. Colorscheme primitive-type defaults (when property omitted)
//! 3. Alias-based declaration defaults (e.g., `color: theme.color.ink`)
//! 4. `color: auto` from scheme auto pool
//! 5. Explicit declaration values
//! 6. Later timed assignments
//! 7. Frame-local reactive overrides (`always`)
//!
//! Colorscheme resolution is build-time, not frame-time, for deterministic preview/export.

mod custom;
#[cfg(test)]
mod tests;
mod themes;

use std::collections::BTreeMap;

use crate::timeline::env::{Environment, Value};

pub use custom::{ActiveTheme, ResolvedCustomTheme, ThemeCatalog};
pub use themes::{Appearance, BuiltInTheme};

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

    /// Override a single semantic theme color token (e.g. `theme.color.accent`).
    pub fn set_color(&mut self, key: &str, rgba: [f32; 4]) {
        self.colors.insert(key.to_string(), rgba);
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
        let ink = pick(&["theme.color.ink"], [1.0, 1.0, 1.0, 1.0]);
        crate::renderer::text::HighlightPalette {
            keyword: pick(&["theme.color.danger"], ink),
            function: pick(&["theme.color.accent"], ink),
            string: pick(&["theme.color.ok"], ink),
            number: pick(&["theme.color.accent_2"], ink),
            comment: pick(
                &["theme.color.ink_muted", "theme.color.ink_secondary"],
                [0.6, 0.6, 0.65, 1.0],
            ),
            interpolation: pick(&["theme.color.info"], ink),
            escape: pick(&["theme.color.info", "theme.color.accent"], ink),
            annotation: pick(&["theme.color.ink_secondary", "theme.color.ink_muted"], ink),
        }
    }
}
