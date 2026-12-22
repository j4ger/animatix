//! User-defined custom theme resolution, `extends` inheritance, and
//! zero-magic-number relative-axis neutral token derivation.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use animatix_core::theme::{
    CustomThemeDef, ThemeCatalogRaw, ThemeLoadWarning, ThemeOrigin, ThemePaletteOverrides,
};

use super::ResolvedColorscheme;
use super::themes::{Appearance, BuiltInTheme, ThemeSpec};
use crate::easing::Easing;

/// A fully resolved user-defined theme ready for build-time colorscheme and
/// style default seeding.
#[derive(Clone, Debug)]
pub struct ResolvedCustomTheme {
    /// Canonical lowercase name of this custom theme.
    pub name: String,
    /// Where this theme was discovered (project or global).
    pub origin: ThemeOrigin,
    /// Natural default polarity when `appearance` is `Auto` or omitted.
    pub default_appearance: Appearance,
    /// Default easing curve when `config { ease }` is omitted.
    pub default_easing: Easing,
    /// Optional default vector render style preset name when `config { render_style }` is omitted.
    pub default_render_style: Option<String>,
    /// Base stroke width (`theme.shape.stroke`) at 720p scale.
    pub shape_stroke: f64,
    /// Base spacing tokens `[margin, gap, inset, radius]` at 720p scale.
    pub shape_spacing: [f64; 4],
    /// Default motion timing `(beat, stagger)` in seconds.
    pub motion_timing: (f64, f64),
    pub(super) dark: ThemeSpec,
    pub(super) light: ThemeSpec,
}

impl ResolvedCustomTheme {
    /// Resolve this custom theme for `appearance` (`Auto` uses `default_appearance`).
    pub fn resolved(&self, appearance: Appearance) -> ResolvedColorscheme {
        let polarity = match appearance {
            Appearance::Auto => self.default_appearance,
            concrete => concrete,
        };
        let dark = !matches!(polarity, Appearance::Light);
        let spec = if dark {
            self.dark.clone()
        } else {
            self.light.clone()
        };
        let suffix = if dark { "dark" } else { "light" };
        spec.into_resolved(format!("{}-{suffix}", self.name))
    }

    /// Return `(bg, ink, accent)` preview swatches for the given polarity.
    pub fn preview_swatches(&self, appearance: Appearance) -> ([f32; 4], [f32; 4], [f32; 4]) {
        let polarity = match appearance {
            Appearance::Auto => self.default_appearance,
            concrete => concrete,
        };
        let spec = if matches!(polarity, Appearance::Light) {
            &self.light
        } else {
            &self.dark
        };
        (spec.bg, spec.ink, spec.accent)
    }
}

/// Active theme attached to a scene build — either a built-in preset or a
/// resolved custom theme from [`ThemeCatalog`].
#[derive(Clone, Debug)]
pub enum ActiveTheme {
    /// One of the built-in Animatix themes.
    BuiltIn(BuiltInTheme),
    /// A user-defined custom theme loaded from `animatix.toml` or `themes/*.toml`.
    Custom(Arc<ResolvedCustomTheme>),
}

impl Default for ActiveTheme {
    fn default() -> Self {
        Self::BuiltIn(BuiltInTheme::Studio)
    }
}

impl ActiveTheme {
    /// Canonical lowercase name of the active theme.
    pub fn name(&self) -> &str {
        match self {
            Self::BuiltIn(b) => b.name(),
            Self::Custom(c) => &c.name,
        }
    }

    /// Natural default polarity when `appearance` is `Auto` or omitted.
    pub fn default_appearance(&self) -> Appearance {
        match self {
            Self::BuiltIn(b) => b.default_appearance(),
            Self::Custom(c) => c.default_appearance,
        }
    }

    /// Default scene easing curve when `config { ease: ... }` is omitted.
    pub fn default_easing(&self) -> Easing {
        match self {
            Self::BuiltIn(b) => b.default_easing(),
            Self::Custom(c) => c.default_easing,
        }
    }

    /// Optional default vector render style preset name when `config { render_style }` is omitted.
    pub fn default_render_style(&self) -> Option<&str> {
        match self {
            Self::BuiltIn(_) => None,
            Self::Custom(c) => c.default_render_style.as_deref(),
        }
    }

    /// Base spacing tokens `[margin, gap, inset, radius]` at 720p scale.
    pub fn shape_spacing(&self) -> [f64; 4] {
        match self {
            Self::BuiltIn(b) => b.shape_spacing(),
            Self::Custom(c) => c.shape_spacing,
        }
    }

    /// Base stroke width (`theme.shape.stroke`) at 720p scale.
    pub fn shape_stroke(&self) -> f64 {
        match self {
            Self::BuiltIn(b) => b.shape_stroke(),
            Self::Custom(c) => c.shape_stroke,
        }
    }

    /// Default motion timing `(beat, stagger)` in seconds.
    pub fn motion_timing(&self) -> (f64, f64) {
        match self {
            Self::BuiltIn(b) => b.motion_timing(),
            Self::Custom(c) => c.motion_timing,
        }
    }

    /// Resolve this theme and polarity into a [`ResolvedColorscheme`].
    pub fn resolved(&self, appearance: Appearance) -> ResolvedColorscheme {
        match self {
            Self::BuiltIn(b) => b.resolved(appearance),
            Self::Custom(c) => c.resolved(appearance),
        }
    }

    /// Return `(bg, ink, accent)` preview swatches for UI theme selectors.
    pub fn preview_swatches(&self, appearance: Appearance) -> ([f32; 4], [f32; 4], [f32; 4]) {
        match self {
            Self::BuiltIn(b) => {
                let polarity = appearance.resolve_for(*b);
                let spec = b.spec(!matches!(polarity, Appearance::Light));
                (spec.bg, spec.ink, spec.accent)
            },
            Self::Custom(c) => c.preview_swatches(appearance),
        }
    }
}

/// Pure-data catalog of resolved custom themes injected into [`crate::timeline::BuildOptions`].
#[derive(Clone, Debug, Default)]
pub struct ThemeCatalog {
    themes: BTreeMap<String, Arc<ResolvedCustomTheme>>,
}

impl ThemeCatalog {
    /// Resolve all raw custom theme definitions with `extends` inheritance and
    /// cycle protection.
    pub fn from_raw(raw: &ThemeCatalogRaw) -> (Self, Vec<ThemeLoadWarning>) {
        let mut resolved: BTreeMap<String, Arc<ResolvedCustomTheme>> = BTreeMap::new();
        let mut warnings = Vec::new();
        let mut visiting = HashSet::new();

        for name in raw.themes.keys() {
            resolve_recursive(name, raw, &mut resolved, &mut visiting, &mut warnings);
        }

        (Self { themes: resolved }, warnings)
    }

    /// Returns `true` when no custom themes are registered.
    pub fn is_empty(&self) -> bool {
        self.themes.is_empty()
    }

    /// Look up `name` in custom themes first, then fall back to [`BuiltInTheme`].
    pub fn resolve(&self, name: &str) -> Option<ActiveTheme> {
        let key = name.trim().to_ascii_lowercase();
        if let Some(custom) = self.themes.get(&key) {
            return Some(ActiveTheme::Custom(Arc::clone(custom)));
        }
        BuiltInTheme::from_name(&key).map(ActiveTheme::BuiltIn)
    }

    /// Iterate over all resolved custom themes in alphabetical order.
    pub fn custom_themes(&self) -> impl Iterator<Item = &Arc<ResolvedCustomTheme>> {
        self.themes.values()
    }

    /// List of all available theme names (built-in + custom, deduplicated).
    pub fn available_names(&self) -> Vec<String> {
        let mut names: Vec<String> =
            BuiltInTheme::ALL.iter().map(|b| b.name().to_string()).collect();
        for name in self.themes.keys() {
            if !names.iter().any(|existing| existing == name) {
                names.push(name.clone());
            }
        }
        names
    }
}

fn resolve_recursive(
    name: &str,
    raw: &ThemeCatalogRaw,
    resolved: &mut BTreeMap<String, Arc<ResolvedCustomTheme>>,
    visiting: &mut HashSet<String>,
    warnings: &mut Vec<ThemeLoadWarning>,
) -> Option<Arc<ResolvedCustomTheme>> {
    if let Some(existing) = resolved.get(name) {
        return Some(Arc::clone(existing));
    }
    let def = raw.themes.get(name)?;
    if !visiting.insert(name.to_string()) {
        warnings.push(ThemeLoadWarning {
            path: def.source_path.clone(),
            theme_name: Some(def.name.clone()),
            message: format!(
                "Circular `extends` reference involving theme '{}'; falling back to `studio`.",
                def.name
            ),
        });
        return None;
    }

    let base = resolve_base(def, raw, resolved, visiting, warnings);
    visiting.remove(name);

    let default_appearance = match def.default_appearance.as_deref() {
        Some("dark") => Appearance::Dark,
        Some("light") => Appearance::Light,
        Some(raw_app) => {
            warnings.push(ThemeLoadWarning {
                path: def.source_path.clone(),
                theme_name: Some(def.name.clone()),
                message: format!(
                    "Unknown `default_appearance` '{raw_app}' in theme '{}'; expected `dark` or `light`, keeping base appearance.",
                    def.name
                ),
            });
            base.default_appearance()
        },
        None => base.default_appearance(),
    };
    let default_easing =
        def.default_easing.as_deref().and_then(parse_theme_easing).unwrap_or_else(|| {
            if let Some(raw_ease) = def.default_easing.as_deref() {
                warnings.push(ThemeLoadWarning {
                    path: def.source_path.clone(),
                    theme_name: Some(def.name.clone()),
                    message: format!(
                        "Unknown `default_easing` '{raw_ease}' in theme '{}'; keeping base easing.",
                        def.name
                    ),
                });
            }
            base.default_easing()
        });
    let default_render_style = match def.default_render_style.as_deref() {
        Some(raw_style) => {
            let lower = raw_style.trim().to_ascii_lowercase();
            if crate::primitives::stylize::RenderStylePreset::parse_strict(&lower).is_some() {
                Some(lower)
            } else {
                warnings.push(ThemeLoadWarning {
                    path: def.source_path.clone(),
                    theme_name: Some(def.name.clone()),
                    message: format!(
                        "Unknown `default_render_style` '{raw_style}' in theme '{}'; expected none, sketch, risograph, blueprint, ink, or chalk, keeping base render_style.",
                        def.name
                    ),
                });
                base.default_render_style().map(str::to_string)
            }
        },
        None => base.default_render_style().map(str::to_string),
    };

    let (base_beat, base_stagger) = base.motion_timing();
    let (base_dark, base_light) = match &base {
        ActiveTheme::BuiltIn(b) => (b.spec(true), b.spec(false)),
        ActiveTheme::Custom(c) => (c.dark.clone(), c.light.clone()),
    };

    let custom = Arc::new(ResolvedCustomTheme {
        name: def.name.clone(),
        origin: def.origin,
        default_appearance,
        default_easing,
        default_render_style,
        shape_stroke: def.shape_stroke.unwrap_or_else(|| base.shape_stroke()),
        shape_spacing: def.shape_spacing.unwrap_or_else(|| base.shape_spacing()),
        motion_timing: (
            def.motion_beat.unwrap_or(base_beat),
            def.motion_stagger.unwrap_or(base_stagger),
        ),
        dark: derive_spec(&base_dark, &def.dark),
        light: derive_spec(&base_light, &def.light),
    });
    resolved.insert(name.to_string(), Arc::clone(&custom));
    Some(custom)
}

fn resolve_base(
    def: &CustomThemeDef,
    raw: &ThemeCatalogRaw,
    resolved: &mut BTreeMap<String, Arc<ResolvedCustomTheme>>,
    visiting: &mut HashSet<String>,
    warnings: &mut Vec<ThemeLoadWarning>,
) -> ActiveTheme {
    let Some(extends) = def.extends.as_deref() else {
        return ActiveTheme::BuiltIn(BuiltInTheme::Studio);
    };
    // Allow extending a built-in theme even when a custom theme overrides the same name.
    if extends == def.name {
        if let Some(builtin) = BuiltInTheme::from_name(extends) {
            return ActiveTheme::BuiltIn(builtin);
        }
        warnings.push(ThemeLoadWarning {
            path: def.source_path.clone(),
            theme_name: Some(def.name.clone()),
            message: format!(
                "Theme '{}' cannot extend itself; falling back to `studio`.",
                def.name
            ),
        });
        return ActiveTheme::BuiltIn(BuiltInTheme::Studio);
    }
    if raw.themes.contains_key(extends) {
        if let Some(parent) = resolve_recursive(extends, raw, resolved, visiting, warnings) {
            return ActiveTheme::Custom(parent);
        }
        return ActiveTheme::BuiltIn(BuiltInTheme::Studio);
    }
    if let Some(builtin) = BuiltInTheme::from_name(extends) {
        return ActiveTheme::BuiltIn(builtin);
    }
    warnings.push(ThemeLoadWarning {
        path: def.source_path.clone(),
        theme_name: Some(def.name.clone()),
        message: format!(
            "Unknown base theme '{extends}' in `extends` for '{}'; falling back to `studio`.",
            def.name
        ),
    });
    ActiveTheme::BuiltIn(BuiltInTheme::Studio)
}

fn parse_theme_easing(name: &str) -> Option<Easing> {
    crate::timeline::parse_easing_name(&name.trim().to_ascii_lowercase())
}

/// Project `base_tok` onto the `base_bg -> base_ink` RGB axis and remap onto
/// `new_bg -> new_ink`, preserving `base_tok`'s alpha channel verbatim.
fn project_neutral_token(
    base_tok: [f32; 4],
    base_bg: [f32; 4],
    base_ink: [f32; 4],
    new_bg: [f32; 4],
    new_ink: [f32; 4],
) -> [f32; 4] {
    let dx = [
        base_ink[0] - base_bg[0],
        base_ink[1] - base_bg[1],
        base_ink[2] - base_bg[2],
    ];
    let denom = dx[0] * dx[0] + dx[1] * dx[1] + dx[2] * dx[2];
    if denom < 1e-6 {
        return base_tok;
    }
    let num = (base_tok[0] - base_bg[0]) * dx[0]
        + (base_tok[1] - base_bg[1]) * dx[1]
        + (base_tok[2] - base_bg[2]) * dx[2];
    let t = (num / denom).clamp(-0.15, 1.15);
    [
        (new_bg[0] + t * (new_ink[0] - new_bg[0])).clamp(0.0, 1.0),
        (new_bg[1] + t * (new_ink[1] - new_bg[1])).clamp(0.0, 1.0),
        (new_bg[2] + t * (new_ink[2] - new_bg[2])).clamp(0.0, 1.0),
        base_tok[3],
    ]
}

/// Derive a full 16-token [`ThemeSpec`] from `base` + user `overrides`.
///
/// - Any explicitly specified token wins verbatim.
/// - When `bg` or `ink` is overridden, every unspecified neutral token is
///   derived by relative-axis projection from `base` (zero magic numbers).
/// - When `accent` / `accent_2` is overridden without an explicit `auto_cycle`,
///   slots 0 and 1 of `auto_cycle` track the new brand accents.
pub(super) fn derive_spec(base: &ThemeSpec, ov: &ThemePaletteOverrides) -> ThemeSpec {
    let bg = ov.bg.unwrap_or(base.bg);
    let ink = ov.ink.unwrap_or(base.ink);
    let derive_neutral = ov.bg.is_some() || ov.ink.is_some();

    let pick_neutral = |explicit: Option<[f32; 4]>, base_tok: [f32; 4]| -> [f32; 4] {
        if let Some(c) = explicit {
            c
        } else if derive_neutral {
            project_neutral_token(base_tok, base.bg, base.ink, bg, ink)
        } else {
            base_tok
        }
    };

    let accent = ov.accent.unwrap_or(base.accent);
    let accent_2 = ov.accent_2.unwrap_or(base.accent_2);

    let auto_cycle = if let Some(ref custom_cycle) = ov.auto_cycle {
        if custom_cycle.is_empty() {
            base.auto_cycle.clone()
        } else {
            custom_cycle.clone()
        }
    } else {
        let mut cycle = base.auto_cycle.clone();
        if ov.accent.is_some() && !cycle.is_empty() {
            cycle[0] = accent;
        }
        if ov.accent_2.is_some() && cycle.len() > 1 {
            cycle[1] = accent_2;
        }
        cycle
    };

    ThemeSpec {
        bg,
        surface: pick_neutral(ov.surface, base.surface),
        surface_raised: pick_neutral(ov.surface_raised, base.surface_raised),
        surface_glass: pick_neutral(ov.surface_glass, base.surface_glass),
        scrim: pick_neutral(ov.scrim, base.scrim),
        ink,
        ink_secondary: pick_neutral(ov.ink_secondary, base.ink_secondary),
        ink_muted: pick_neutral(ov.ink_muted, base.ink_muted),
        line_subtle: pick_neutral(ov.line_subtle, base.line_subtle),
        line: pick_neutral(ov.line, base.line),
        accent,
        accent_2,
        info: ov.info.unwrap_or(base.info),
        ok: ov.ok.unwrap_or(base.ok),
        warn: ov.warn.unwrap_or(base.warn),
        danger: ov.danger.unwrap_or(base.danger),
        auto_cycle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix_core::theme::parse_hex_color;

    #[test]
    fn relative_axis_projection_preserves_light_surface_elevation_and_line_alpha() {
        let mut raw = ThemeCatalogRaw::default();
        let mut def = CustomThemeDef::new("terracotta", ThemeOrigin::ProjectConfig);
        def.extends = Some("paper".to_string());
        def.default_appearance = Some("light".to_string());
        def.light.bg = parse_hex_color("#faf6ee");
        def.light.ink = parse_hex_color("#1e1b18");
        def.light.accent = parse_hex_color("#c84b28");
        raw.insert(def);

        let (catalog, warnings) = ThemeCatalog::from_raw(&raw);
        assert!(warnings.is_empty(), "{warnings:?}");
        let active = catalog.resolve("terracotta").expect("resolved custom theme");
        let scheme = active.resolved(Appearance::Auto);
        let bg = scheme.color("theme.color.bg").unwrap();
        let surface = scheme.color("theme.color.surface").unwrap();
        let raised = scheme.color("theme.color.surface_raised").unwrap();
        let line = scheme.color("theme.color.line").unwrap();

        // Light mode: surface is slightly darker than bg, surface_raised is brighter than bg.
        assert!(surface[0] < bg[0], "surface should be darker than bg in light mode");
        assert!(raised[0] > bg[0], "surface_raised should be brighter than bg in light mode");
        // Line preserves translucent alpha from base paper-light (0.28).
        assert!((line[3] - 0.28).abs() < 1e-4, "line alpha={}", line[3]);
        // auto_cycle[0] tracks custom accent.
        assert_eq!(scheme.auto_cycle[0], scheme.color("theme.color.accent").unwrap());
    }

    #[test]
    fn cyclic_extends_emits_warning_and_falls_back_cleanly() {
        let mut raw = ThemeCatalogRaw::default();
        let mut a = CustomThemeDef::new("alpha", ThemeOrigin::ProjectConfig);
        a.extends = Some("beta".to_string());
        let mut b = CustomThemeDef::new("beta", ThemeOrigin::ProjectConfig);
        b.extends = Some("alpha".to_string());
        raw.insert(a);
        raw.insert(b);

        let (catalog, warnings) = ThemeCatalog::from_raw(&raw);
        assert!(!warnings.is_empty(), "cycle should emit warning");
        assert!(catalog.resolve("alpha").is_some());
        assert!(catalog.resolve("beta").is_some());
    }

    #[test]
    fn invalid_default_appearance_emits_warning_and_keeps_base() {
        let mut raw = ThemeCatalogRaw::default();
        let mut def = CustomThemeDef::new("typo-app", ThemeOrigin::ProjectConfig);
        def.extends = Some("paper".to_string());
        def.default_appearance = Some("sepia".to_string());
        raw.insert(def);

        let (catalog, warnings) = ThemeCatalog::from_raw(&raw);
        assert!(
            warnings
                .iter()
                .any(|w| w.message.contains("default_appearance") && w.message.contains("sepia")),
            "expected warning for invalid default_appearance, got: {warnings:?}"
        );
        let active = catalog.resolve("typo-app").expect("theme resolved");
        assert_eq!(active.default_appearance(), Appearance::Light);
    }

    #[test]
    fn default_render_style_inherits_across_extends() {
        let mut raw = ThemeCatalogRaw::default();
        let mut parent = CustomThemeDef::new("sketch_base", ThemeOrigin::ProjectConfig);
        parent.extends = Some("paper".to_string());
        parent.default_render_style = Some("sketch".to_string());

        let mut child = CustomThemeDef::new("sketch_child", ThemeOrigin::ProjectConfig);
        child.extends = Some("sketch_base".to_string());

        let mut override_child = CustomThemeDef::new("ink_child", ThemeOrigin::ProjectConfig);
        override_child.extends = Some("sketch_base".to_string());
        override_child.default_render_style = Some("ink".to_string());

        raw.insert(parent);
        raw.insert(child);
        raw.insert(override_child);

        let (catalog, warnings) = ThemeCatalog::from_raw(&raw);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(catalog.resolve("sketch_child").unwrap().default_render_style(), Some("sketch"));
        assert_eq!(catalog.resolve("ink_child").unwrap().default_render_style(), Some("ink"));
        assert!(catalog.available_names().contains(&"print-neutral".to_string()));
        assert_eq!(ActiveTheme::BuiltIn(BuiltInTheme::PrintNeutral).default_render_style(), None);
    }
}
