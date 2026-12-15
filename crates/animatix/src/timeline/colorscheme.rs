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

mod palettes;
#[cfg(test)]
mod tests;
mod themes;

use std::collections::BTreeMap;

use crate::ast::{Expr, Property};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::env::{Environment, EvalError, Value};
use crate::timeline::utils::resolve_color_in_env;

pub use palettes::BuiltInColorscheme;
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
                            format!(
                                "Colorscheme '{name}' property '{}' has invalid color value; skipping.",
                                prop.name
                            ),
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
