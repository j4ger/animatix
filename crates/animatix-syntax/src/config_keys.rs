//! The single source for the language's `config { ... }` keys.
//!
//! Mirrors [`crate::schema`]'s role for effects and primitives: everything the
//! author can write inside a `config` block is declared here once, and the
//! consumers derive their knowledge from this table — the timeline build's
//! unknown-key warning, the composition path's scene-scoped validation, and the
//! scope table in `docs/spec.md` (pinned by
//! `config_scope_table_matches_catalog`).
//!
//! A key has exactly one [`ConfigScope`], which is where it is *honoured*: a
//! key scoped to a stricter unit warns when it appears somewhere narrower (a
//! scene-level `canvas_size` cannot change the document's canvas). Adding a key
//! is one row here plus the code that applies it.

use std::collections::HashMap;

use crate::ast::{BinaryOp, Expr, Property, Stmt, UnaryOp};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase, DiagnosticPresentation};

#[derive(Clone)]
enum ConstConfigVal {
    Num(f64),
    Pair(f64, f64),
}

fn eval_const_config_expr(
    expr: &Expr,
    bindings: &HashMap<String, ConstConfigVal>,
) -> Option<ConstConfigVal> {
    match expr {
        Expr::Num(n) => n.is_finite().then_some(ConstConfigVal::Num(*n)),
        Expr::Ident(name) => bindings.get(name).cloned(),
        Expr::Unary(UnaryOp::Neg, inner) => match eval_const_config_expr(inner, bindings)? {
            ConstConfigVal::Num(n) => Some(ConstConfigVal::Num(-n)),
            ConstConfigVal::Pair(x, y) => Some(ConstConfigVal::Pair(-x, -y)),
        },
        Expr::Binary(lhs, op, rhs) => {
            let (ConstConfigVal::Num(a), ConstConfigVal::Num(b)) =
                (eval_const_config_expr(lhs, bindings)?, eval_const_config_expr(rhs, bindings)?)
            else {
                return None;
            };
            let result = match op {
                BinaryOp::Add => a + b,
                BinaryOp::Sub => a - b,
                BinaryOp::Mul => a * b,
                BinaryOp::Div => {
                    if b == 0.0 {
                        return None;
                    }
                    a / b
                },
                BinaryOp::Mod => {
                    if b == 0.0 {
                        return None;
                    }
                    a % b
                },
                BinaryOp::Pow => a.powf(b),
                _ => return None,
            };
            result.is_finite().then_some(ConstConfigVal::Num(result))
        },
        Expr::Tuple(items) if items.len() == 2 => {
            let (ConstConfigVal::Num(w), ConstConfigVal::Num(h)) = (
                eval_const_config_expr(&items[0], bindings)?,
                eval_const_config_expr(&items[1], bindings)?,
            ) else {
                return None;
            };
            Some(ConstConfigVal::Pair(w, h))
        },
        Expr::Call(callee, args) => {
            let name = callee.callable_name()?;
            let mut nums = Vec::with_capacity(args.len());
            for arg in args {
                if arg.name.is_some() {
                    return None;
                }
                let ConstConfigVal::Num(n) = eval_const_config_expr(&arg.value, bindings)? else {
                    return None;
                };
                nums.push(n);
            }
            let result = match (name.as_str(), nums.as_slice()) {
                ("floor", [x]) => x.floor(),
                ("ceil", [x]) => x.ceil(),
                ("round", [x]) => x.round(),
                ("abs", [x]) => x.abs(),
                ("min", [a, b]) => a.min(*b),
                ("max", [a, b]) => a.max(*b),
                _ => return None,
            };
            result.is_finite().then_some(ConstConfigVal::Num(result))
        },
        _ => None,
    }
}

fn positive_u32_dim(n: f64) -> Option<u32> {
    if n.is_finite() && (1.0..=f64::from(u32::MAX)).contains(&n) && n.fract() == 0.0 {
        Some(n as u32)
    } else {
        None
    }
}

/// The top-level canvas declaration, if present. Resolves constant expressions
/// and prior top-level `let` bindings so syntax validation, analyzer, and
/// timeline builds share one canonical contract.
pub fn configured_canvas_size(
    statements: &[Stmt],
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<(u32, u32)> {
    let mut bindings: HashMap<String, ConstConfigVal> = HashMap::new();
    let mut size = None;
    let mut seen = false;
    for stmt in statements {
        match stmt {
            Stmt::LetDecl { name, value, .. } => {
                if let Some(val) = eval_const_config_expr(value, &bindings) {
                    bindings.insert(name.clone(), val);
                }
            },
            Stmt::Config { settings, span } => {
                for property in settings {
                    let (message, presentation) = match property.name.as_str() {
                        "resolution" => (
                            removed_resolution_message(),
                            DiagnosticPresentation::RemovedResolution,
                        ),
                        "canvas_size" | "canvas" if seen => (
                            "Declare 'canvas_size' only once per document.",
                            DiagnosticPresentation::DuplicateCanvasSize,
                        ),
                        "canvas_size" | "canvas" => {
                            seen = true;
                            size = match eval_const_config_expr(&property.value, &bindings) {
                                Some(ConstConfigVal::Pair(w, h)) => {
                                    positive_u32_dim(w).zip(positive_u32_dim(h))
                                },
                                _ => None,
                            };
                            if size.is_some() {
                                continue;
                            }
                            (
                                "'canvas_size' expects two positive integers (width, height).",
                                DiagnosticPresentation::InvalidCanvasSize,
                            )
                        },
                        _ => continue,
                    };
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidConfigValue,
                            DiagnosticPhase::Build,
                            message,
                        )
                        .with_presentation(presentation)
                        .with_subject(&property.name)
                        .with_ast_span(*span)
                        .with_byte_span(property.value_span),
                    );
                }
            },
            _ => {},
        }
    }
    size
}

fn removed_resolution_message() -> &'static str {
    "Config key 'resolution' has been removed. Use 'canvas_size' for the logical canvas."
}

/// Diagnose canvas declarations inside a named scene.
pub fn scene_canvas_diagnostic(property: &Property, scene: &str) -> Option<Diagnostic> {
    let diagnostic = match property.name.as_str() {
        "resolution" => Diagnostic::error(
            DiagnosticCode::InvalidConfigValue,
            DiagnosticPhase::Build,
            removed_resolution_message(),
        ).with_presentation(DiagnosticPresentation::RemovedResolution).with_subject("resolution"),
        "canvas_size" | "canvas" => Diagnostic::warning(
            DiagnosticCode::InvalidConfigValue,
            DiagnosticPhase::Build,
            format!("Config key '{}' in scene '{scene}' is composition-scoped and will be ignored; set it in the top-level config block instead.", property.name),
        ).with_presentation(DiagnosticPresentation::SceneCanvasSize).with_subject(scene),
        _ => return None,
    };
    Some(diagnostic.with_byte_span(property.value_span))
}

/// Where a `config` key is honoured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConfigScope {
    /// Applies to one scene; scenes may override the prelude.
    Scene,
    /// Applies to the whole document; set in the top-level (prelude) config.
    Composition,
    /// Gates a whole-program phase (e.g. type checking strictness).
    Program,
}

/// The value shape a `config` key accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigValueKind {
    /// A bare number.
    Number,
    /// A quoted string (or a bare identifier, for preset-style keys).
    Text,
    /// `true`/`false`, also accepted as a string for authoring convenience.
    Boolean,
    /// A `(width, height)` tuple of positive integer literals.
    Size,
    /// A brace-list of quoted strings or bare identifiers.
    Names,
    /// A color literal or color expression (e.g. `#202c39`).
    Color,
    /// A bare identifier from a closed preset set.
    Enum,
}

/// One `config` key: its name, where it applies, what it accepts.
#[derive(Clone, Copy, Debug)]
pub struct ConfigKeyInfo {
    /// The key as written inside a `config` block.
    pub name: &'static str,
    /// The document unit the key applies to.
    pub scope: ConfigScope,
    /// The value shape the key accepts.
    pub value: ConfigValueKind,
    /// One-line summary for completions and the reference table.
    pub summary: &'static str,
}

/// Every `config` key the language recognises, sorted by name.
pub static CONFIG_KEYS: &[ConfigKeyInfo] = &[
    ConfigKeyInfo {
        name: "font_files_only",
        scope: ConfigScope::Program,
        value: ConfigValueKind::Boolean,
        summary: "Use only the fonts declared by the project",
    },
    ConfigKeyInfo {
        name: "font_files",
        scope: ConfigScope::Program,
        value: ConfigValueKind::Names,
        summary: "Ordered project font files",
    },
    ConfigKeyInfo {
        name: "accent",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Color,
        summary: "Override the active theme's primary accent color (e.g. #ff5a36).",
    },
    ConfigKeyInfo {
        name: "accent_2",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Color,
        summary: "Override the active theme's secondary accent color.",
    },
    ConfigKeyInfo {
        name: "appearance",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Enum,
        summary: "Theme polarity (dark, light, or auto).",
    },
    ConfigKeyInfo {
        name: "bg",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Color,
        summary: "Scene background color (e.g. #202c39).",
    },
    ConfigKeyInfo {
        name: "bpm",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Number,
        summary: "Tempo that resolves beat stamps (`#2b`, `[4b]`) into time.",
    },
    ConfigKeyInfo {
        name: "canvas",
        scope: ConfigScope::Composition,
        value: ConfigValueKind::Size,
        summary: "Alias for `canvas_size`: logical canvas width and height; set once at the top level.",
    },
    ConfigKeyInfo {
        name: "duration",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Number,
        summary: "Overrides the keyframe-inferred scene length; content past it never plays.",
    },
    ConfigKeyInfo {
        name: "ease",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Enum,
        summary: "Default easing curve for animations in this scene (e.g. in_out, out).",
    },
    ConfigKeyInfo {
        name: "export_preset",
        scope: ConfigScope::Composition,
        value: ConfigValueKind::Text,
        summary: "Export preset name the CLI video/GIF paths pick up (e.g. \"1080p30\").",
    },
    ConfigKeyInfo {
        name: "canvas_size",
        scope: ConfigScope::Composition,
        value: ConfigValueKind::Size,
        summary: "Logical canvas width and height; set once at the top level.",
    },
    ConfigKeyInfo {
        name: "inputs",
        scope: ConfigScope::Composition,
        value: ConfigValueKind::Names,
        summary: "Typed work-level parameters (defaults, bounds, enums, and structured values) shared across scenes, CLI, GUI, and web.",
    },
    ConfigKeyInfo {
        name: "render_style",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Enum,
        summary: "Default vector render style (none, sketch, risograph, blueprint, ink, or chalk).",
    },
    ConfigKeyInfo {
        name: "runtime_inputs",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Names,
        summary: "Names of finite numeric values that may be overridden while evaluating a single-scene timeline.",
    },
    ConfigKeyInfo {
        name: "seamless_loop",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Boolean,
        summary: "Assert this scene is replayed as a loop; the build then checks the seam.",
    },
    ConfigKeyInfo {
        name: "style",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Enum,
        summary: "Scene style (default, editorial, compact, or math_explainer).",
    },
    ConfigKeyInfo {
        name: "tail",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Number,
        summary: "Extra hold time appended after the scene's last animation finishes.",
    },
    ConfigKeyInfo {
        name: "theme",
        scope: ConfigScope::Scene,
        value: ConfigValueKind::Text,
        summary: "Theme preset (built-in: studio, paper, chalk, blueprint, print-neutral; or a custom theme from animatix.toml / themes/*.toml).",
    },
    ConfigKeyInfo {
        name: "transition",
        scope: ConfigScope::Composition,
        value: ConfigValueKind::Enum,
        summary: "Default scene-to-scene transition for bare play statements (e.g. cut, dip, fade, wipe_left, push_left).",
    },
    ConfigKeyInfo {
        name: "transition_duration",
        scope: ConfigScope::Composition,
        value: ConfigValueKind::Number,
        summary: "Default duration for the composition's default scene-to-scene transition (e.g. 600ms).",
    },
];

/// Typed representation of every recognised `config { ... }` key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConfigKey {
    /// `accent`: primary brand accent color override.
    Accent,
    /// `accent_2`: secondary brand accent color override.
    Accent2,
    /// `appearance`: theme polarity (`dark`, `light`, `auto`).
    Appearance,
    /// `bg`: scene background color.
    Bg,
    /// `bpm`: tempo for beat stamps.
    Bpm,
    /// `canvas`: alias for `canvas_size`.
    Canvas,
    /// `canvas_size`: logical canvas dimensions.
    CanvasSize,
    /// `duration`: explicit scene duration override.
    Duration,
    /// `ease`: default scene easing curve.
    Ease,
    /// `export_preset`: CLI export preset name.
    ExportPreset,
    /// `font_files`: ordered project font files.
    FontFiles,
    /// `font_files_only`: restrict to project-declared fonts only.
    FontFilesOnly,
    /// `inputs`: typed work-level input schema.
    Inputs,
    /// `render_style`: default vector stylization preset.
    RenderStyle,
    /// `runtime_inputs`: overridable numeric runtime inputs.
    RuntimeInputs,
    /// `seamless_loop`: assert scene loops seamlessly.
    SeamlessLoop,
    /// `style`: scene typography/layout style preset.
    Style,
    /// `tail`: extra hold duration after the last animation.
    Tail,
    /// `theme`: color theme preset (built-in or custom).
    Theme,
    /// `transition`: default transition for bare `play` statements.
    Transition,
    /// `transition_duration`: default duration for `transition`.
    TransitionDuration,
}

impl ConfigKey {
    /// Every recognised config key variant.
    pub const ALL: &'static [Self] = &[
        Self::Accent,
        Self::Accent2,
        Self::Appearance,
        Self::Bg,
        Self::Bpm,
        Self::Canvas,
        Self::CanvasSize,
        Self::Duration,
        Self::Ease,
        Self::ExportPreset,
        Self::FontFiles,
        Self::FontFilesOnly,
        Self::Inputs,
        Self::RenderStyle,
        Self::RuntimeInputs,
        Self::SeamlessLoop,
        Self::Style,
        Self::Tail,
        Self::Theme,
        Self::Transition,
        Self::TransitionDuration,
    ];

    /// Parse a config key name into its typed [`ConfigKey`] variant.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "accent" => Some(Self::Accent),
            "accent_2" => Some(Self::Accent2),
            "appearance" => Some(Self::Appearance),
            "bg" => Some(Self::Bg),
            "bpm" => Some(Self::Bpm),
            "canvas" => Some(Self::Canvas),
            "canvas_size" => Some(Self::CanvasSize),
            "duration" => Some(Self::Duration),
            "ease" => Some(Self::Ease),
            "export_preset" => Some(Self::ExportPreset),
            "font_files" => Some(Self::FontFiles),
            "font_files_only" => Some(Self::FontFilesOnly),
            "inputs" => Some(Self::Inputs),
            "render_style" => Some(Self::RenderStyle),
            "runtime_inputs" => Some(Self::RuntimeInputs),
            "seamless_loop" => Some(Self::SeamlessLoop),
            "style" => Some(Self::Style),
            "tail" => Some(Self::Tail),
            "theme" => Some(Self::Theme),
            "transition" => Some(Self::Transition),
            "transition_duration" => Some(Self::TransitionDuration),
            _ => None,
        }
    }

    /// Canonical source name for this config key.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accent => "accent",
            Self::Accent2 => "accent_2",
            Self::Appearance => "appearance",
            Self::Bg => "bg",
            Self::Bpm => "bpm",
            Self::Canvas => "canvas",
            Self::CanvasSize => "canvas_size",
            Self::Duration => "duration",
            Self::Ease => "ease",
            Self::ExportPreset => "export_preset",
            Self::FontFiles => "font_files",
            Self::FontFilesOnly => "font_files_only",
            Self::Inputs => "inputs",
            Self::RenderStyle => "render_style",
            Self::RuntimeInputs => "runtime_inputs",
            Self::SeamlessLoop => "seamless_loop",
            Self::Style => "style",
            Self::Tail => "tail",
            Self::Theme => "theme",
            Self::Transition => "transition",
            Self::TransitionDuration => "transition_duration",
        }
    }
}

/// Built-in `config { theme: ... }` preset names.
pub const THEME_PRESETS: &[&str] = &["studio", "paper", "chalk", "blueprint", "print-neutral"];
/// Built-in `config { appearance: ... }` polarity names.
pub const APPEARANCE_PRESETS: &[&str] = &["dark", "light", "auto"];
/// Built-in `config { style: ... }` preset names.
pub const STYLE_PRESETS: &[&str] = &["default", "editorial", "compact", "math_explainer"];
/// Built-in `config { render_style: ... }` vector stylization preset names.
pub const RENDER_STYLE_PRESETS: &[&str] =
    &["none", "sketch", "risograph", "blueprint", "ink", "chalk"];
/// Built-in `config { ease: ... }` canonical easing names.
pub const EASE_PRESETS: &[&str] = &[
    "linear",
    "ease_in",
    "ease_out",
    "ease_in_out",
    "expo_out",
    "expo_in_out",
    crate::easing::EASING_SPRING,
    "spring_snappy",
    "spring_smooth",
    "spring_gentle",
    "spring_bouncy",
    "bounce_in",
    "elastic",
    "back",
    "expo",
];
/// Built-in `Space3D.view` orthographic/isometric preset names.
pub const SPACE3D_VIEW_PRESETS: &[&str] =
    &["iso", "front", "back", "left", "right", "top", "bottom"];
/// Built-in `Space3D.lighting` preset names (re-exported from `animatix-core`).
pub const SPACE3D_LIGHTING_PRESETS: &[&str] = animatix_core::property::SPACE3D_LIGHTING_PRESETS;

/// Preset string values accepted by a `config { key: ... }` entry, if any.
pub fn config_value_presets(key: &str) -> &'static [&'static str] {
    match ConfigKey::from_name(key) {
        Some(ConfigKey::Theme) => THEME_PRESETS,
        Some(ConfigKey::Appearance) => APPEARANCE_PRESETS,
        Some(ConfigKey::Style) => STYLE_PRESETS,
        Some(ConfigKey::RenderStyle) => RENDER_STYLE_PRESETS,
        Some(ConfigKey::Ease) => EASE_PRESETS,
        Some(ConfigKey::Transition) => crate::transition_registry::all_ids(),
        _ => &[],
    }
}

/// Every recognised key name, sorted — the timeline build's allow-list.
pub fn config_key_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = CONFIG_KEYS.iter().map(|key| key.name).collect();
    names.sort_unstable();
    names
}

/// Keys a scene's own config block may set. The prelude provides everything
/// else; a stricter scope appearing in a scene warns as out of place.
pub fn scene_scoped_config_key_names() -> Vec<&'static str> {
    CONFIG_KEYS
        .iter()
        .filter(|key| key.scope == ConfigScope::Scene)
        .map(|key| key.name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `docs/spec.md`'s "Config key scopes" table is generated knowledge: it
    /// must name exactly the keys in this catalog, with matching scopes. The
    /// same pattern the primitives catalog uses for the LLM checklist.
    #[test]
    fn config_scope_table_matches_catalog() {
        let spec = include_str!("../../../docs/spec.md");
        let start = spec
            .find("**Config key scopes:**")
            .expect("spec.md has a config key scopes table");
        let rows: Vec<&str> = spec[start..]
            .lines()
            .skip_while(|line| !line.starts_with("| `"))
            .take_while(|line| line.starts_with("|"))
            .collect();
        assert!(!rows.is_empty(), "no table rows found in spec.md");

        let mut documented: Vec<(&str, ConfigScope)> = Vec::new();
        for row in rows {
            let cells: Vec<&str> = row.split('|').collect();
            let name = cells[1].trim().trim_matches('`');
            let scope = match cells[2].trim() {
                "Scene" => ConfigScope::Scene,
                "Composition" => ConfigScope::Composition,
                "Program" => ConfigScope::Program,
                other => panic!("spec.md row '{name}' has an unknown scope '{other}'"),
            };
            documented.push((name, scope));
        }
        assert!(!documented.is_empty(), "no table rows found in spec.md");

        let mut catalog: Vec<(&str, ConfigScope)> =
            CONFIG_KEYS.iter().map(|key| (key.name, key.scope)).collect();
        documented.sort_unstable();
        catalog.sort_unstable();

        assert_eq!(
            documented, catalog,
            "docs/spec.md config table is out of sync with CONFIG_KEYS"
        );
    }

    #[test]
    fn config_key_enum_matches_catalog() {
        let mut from_enum: Vec<&str> = ConfigKey::ALL.iter().map(|k| k.as_str()).collect();
        from_enum.sort_unstable();
        let from_catalog = config_key_names();
        assert_eq!(from_enum, from_catalog);
        for &key in ConfigKey::ALL {
            assert_eq!(ConfigKey::from_name(key.as_str()), Some(key));
        }
    }
}
