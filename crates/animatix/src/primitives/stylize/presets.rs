//! Built-in vector render style presets (`sketch`, `risograph`, `blueprint`, `ink`, `chalk`).

use super::{FillStyle, StrokeBrush, StylizeSpec};

/// Built-in high-level vector stylization presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RenderStylePreset {
    /// Unstylized clean vector rendering.
    #[default]
    None,
    /// Hand-drawn whiteboard/architectural sketch style.
    Sketch,
    /// Misregistered ink offset + halftone dot risograph print style.
    Risograph,
    /// Crisp architectural blueprint with overshoot ticks and 45° hachure.
    Blueprint,
    /// Tapered ink pen + layered translucent watercolor wash.
    Ink,
    /// Multi-strand boiling chalk-on-slate style.
    Chalk,
}

impl RenderStylePreset {
    /// Parse a render style name, falling back to [`RenderStylePreset::None`].
    pub fn from_str_opt(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "sketch" => Self::Sketch,
            "risograph" => Self::Risograph,
            "blueprint" => Self::Blueprint,
            "ink" => Self::Ink,
            "chalk" => Self::Chalk,
            _ => Self::None,
        }
    }

    /// Parse a render style name strictly, returning `None` for unknown values.
    pub fn parse_strict(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "sketch" => Some(Self::Sketch),
            "risograph" => Some(Self::Risograph),
            "blueprint" => Some(Self::Blueprint),
            "ink" => Some(Self::Ink),
            "chalk" => Some(Self::Chalk),
            _ => None,
        }
    }

    /// Canonical lowercase name of this render style preset.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Sketch => "sketch",
            Self::Risograph => "risograph",
            Self::Blueprint => "blueprint",
            Self::Ink => "ink",
            Self::Chalk => "chalk",
        }
    }

    /// Default `boil_fps` for this preset (used by `compute_static_subtree` as well).
    pub const fn default_boil_fps(self) -> f64 {
        match self {
            Self::Chalk => 6.0,
            _ => 0.0,
        }
    }

    /// Expand this preset into its baseline [`StylizeSpec`].
    pub const fn default_spec(self) -> StylizeSpec {
        match self {
            Self::None => StylizeSpec {
                preset: Self::None,
                roughness: 0.0,
                seed: 0,
                passes: 2,
                boil_fps: 0.0,
                fill_style: FillStyle::Solid,
                stroke_brush: StrokeBrush::Uniform,
                stroke_overshoot: 0.0,
                fill_offset: [0.0, 0.0],
                fill_density: 1.0,
                line_cap: 1,
                line_join: 1,
                blueprint_ticks: false,
                phase_jitter: 0.0,
            },
            Self::Sketch => StylizeSpec {
                preset: Self::Sketch,
                roughness: 1.35,
                seed: 0,
                passes: 2,
                boil_fps: 0.0,
                fill_style: FillStyle::Hachure,
                stroke_brush: StrokeBrush::Uniform,
                stroke_overshoot: 4.5,
                fill_offset: [0.0, 0.0],
                fill_density: 1.0,
                line_cap: 1,
                line_join: 1,
                blueprint_ticks: false,
                phase_jitter: 0.0,
            },
            Self::Risograph => StylizeSpec {
                preset: Self::Risograph,
                roughness: 0.35,
                seed: 0,
                passes: 1,
                boil_fps: 0.0,
                fill_style: FillStyle::Dots,
                stroke_brush: StrokeBrush::Uniform,
                stroke_overshoot: 0.0,
                fill_offset: [5.0, 5.0],
                fill_density: 1.0,
                line_cap: 1,
                line_join: 1,
                blueprint_ticks: false,
                phase_jitter: 0.0,
            },
            Self::Blueprint => StylizeSpec {
                preset: Self::Blueprint,
                roughness: 0.0,
                seed: 0,
                passes: 1,
                boil_fps: 0.0,
                fill_style: FillStyle::Hachure,
                stroke_brush: StrokeBrush::Uniform,
                stroke_overshoot: 9.0,
                fill_offset: [0.0, 0.0],
                fill_density: 1.15,
                line_cap: 0,
                line_join: 0,
                blueprint_ticks: true,
                phase_jitter: 0.0,
            },
            Self::Ink => StylizeSpec {
                preset: Self::Ink,
                roughness: 0.45,
                seed: 0,
                passes: 1,
                boil_fps: 0.0,
                fill_style: FillStyle::Wash,
                stroke_brush: StrokeBrush::Tapered,
                stroke_overshoot: 2.0,
                fill_offset: [2.5, 2.0],
                fill_density: 1.0,
                line_cap: 1,
                line_join: 1,
                blueprint_ticks: false,
                phase_jitter: 0.0,
            },
            Self::Chalk => StylizeSpec {
                preset: Self::Chalk,
                roughness: 1.05,
                seed: 0,
                passes: 1,
                boil_fps: 6.0,
                fill_style: FillStyle::Hachure,
                stroke_brush: StrokeBrush::Chalk,
                stroke_overshoot: 3.0,
                fill_offset: [0.0, 0.0],
                fill_density: 0.85,
                line_cap: 1,
                line_join: 1,
                blueprint_ticks: false,
                phase_jitter: 0.0,
            },
        }
    }
}
