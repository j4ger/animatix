use std::collections::BTreeMap;

use super::ResolvedColorscheme;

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
    /// Light-first high-contrast print-ready theme (pure white ground, crisp solid rules, grayscale-friendly cycle).
    PrintNeutral,
}

#[derive(Clone, Debug)]
pub(super) struct ThemeSpec {
    pub(super) bg: [f32; 4],
    pub(super) surface: [f32; 4],
    pub(super) surface_raised: [f32; 4],
    pub(super) surface_glass: [f32; 4],
    pub(super) scrim: [f32; 4],
    pub(super) ink: [f32; 4],
    pub(super) ink_secondary: [f32; 4],
    pub(super) ink_muted: [f32; 4],
    pub(super) line_subtle: [f32; 4],
    pub(super) line: [f32; 4],
    pub(super) accent: [f32; 4],
    pub(super) accent_2: [f32; 4],
    pub(super) info: [f32; 4],
    pub(super) ok: [f32; 4],
    pub(super) warn: [f32; 4],
    pub(super) danger: [f32; 4],
    pub(super) auto_cycle: Vec<[f32; 4]>,
}

impl ThemeSpec {
    pub(super) fn into_resolved(self, name: String) -> ResolvedColorscheme {
        let mut colors = BTreeMap::new();
        // 16 unified theme.color.* tokens
        colors.insert("theme.color.bg".to_string(), self.bg);
        colors.insert("theme.color.surface".to_string(), self.surface);
        colors.insert("theme.color.surface_raised".to_string(), self.surface_raised);
        colors.insert("theme.color.surface_glass".to_string(), self.surface_glass);
        colors.insert("theme.color.scrim".to_string(), self.scrim);
        colors.insert("theme.color.ink".to_string(), self.ink);
        colors.insert("theme.color.ink_secondary".to_string(), self.ink_secondary);
        colors.insert("theme.color.ink_muted".to_string(), self.ink_muted);
        colors.insert("theme.color.line".to_string(), self.line);
        colors.insert("theme.color.line_subtle".to_string(), self.line_subtle);
        colors.insert("theme.color.accent".to_string(), self.accent);
        colors.insert("theme.color.accent_2".to_string(), self.accent_2);
        colors.insert("theme.color.info".to_string(), self.info);
        colors.insert("theme.color.ok".to_string(), self.ok);
        colors.insert("theme.color.warn".to_string(), self.warn);
        colors.insert("theme.color.danger".to_string(), self.danger);

        ResolvedColorscheme {
            name,
            colors,
            auto_cycle: self.auto_cycle,
        }
    }
}

impl BuiltInTheme {
    /// All built-in themes in canonical display order.
    pub const ALL: &'static [BuiltInTheme] = &[
        Self::Studio,
        Self::Paper,
        Self::Chalk,
        Self::Blueprint,
        Self::PrintNeutral,
    ];

    /// Parse a theme preset name (`"studio"`, `"paper"`, `"chalk"`, `"blueprint"`, or `"print-neutral"`).
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "studio" => Some(Self::Studio),
            "paper" => Some(Self::Paper),
            "chalk" => Some(Self::Chalk),
            "blueprint" => Some(Self::Blueprint),
            "print-neutral" | "print_neutral" => Some(Self::PrintNeutral),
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
            Self::PrintNeutral => "print-neutral",
        }
    }

    /// Natural default polarity when `appearance` is `Auto` or omitted.
    pub fn default_appearance(self) -> Appearance {
        match self {
            Self::Studio => Appearance::Dark,
            Self::Paper => Appearance::Light,
            Self::Chalk => Appearance::Dark,
            Self::Blueprint => Appearance::Dark,
            Self::PrintNeutral => Appearance::Light,
        }
    }

    /// Default scene easing curve applied when `config { ease: ... }` is omitted.
    pub fn default_easing(self) -> crate::easing::Easing {
        match self {
            Self::Studio | Self::Chalk => crate::easing::Easing::EaseOut,
            Self::Paper | Self::Blueprint | Self::PrintNeutral => crate::easing::Easing::EaseInOut,
        }
    }

    /// Base spacing tokens `[margin, gap, inset, radius]` at 720p reference scale.
    pub fn shape_spacing(self) -> [f64; 4] {
        match self {
            Self::Studio => [56.0, 24.0, 20.0, 14.0],
            Self::Paper => [64.0, 28.0, 24.0, 8.0],
            Self::Chalk => [52.0, 24.0, 20.0, 12.0],
            Self::Blueprint => [48.0, 20.0, 16.0, 4.0],
            Self::PrintNeutral => [56.0, 24.0, 20.0, 6.0],
        }
    }

    /// Base stroke width (`theme.shape.stroke`) at 720p reference scale.
    pub fn shape_stroke(self) -> f64 {
        match self {
            Self::Studio => 2.5,
            Self::Paper => 2.0,
            Self::Chalk => 3.0,
            Self::Blueprint => 1.75,
            Self::PrintNeutral => 2.0,
        }
    }

    /// Default motion timing `(beat, stagger)` in seconds (`theme.motion.{beat,stagger}`).
    pub fn motion_timing(self) -> (f64, f64) {
        match self {
            Self::Studio => (0.45, 0.08),
            Self::Paper => (0.55, 0.10),
            Self::Chalk => (0.50, 0.09),
            Self::Blueprint => (0.35, 0.06),
            Self::PrintNeutral => (0.45, 0.08),
        }
    }

    pub(super) fn spec(self, dark: bool) -> ThemeSpec {
        match self {
            Self::Studio => studio_spec(dark),
            Self::Paper => paper_spec(dark),
            Self::Chalk => chalk_spec(dark),
            Self::Blueprint => blueprint_spec(dark),
            Self::PrintNeutral => print_neutral_spec(dark),
        }
    }

    /// Resolve this theme and appearance polarity into a calibrated [`ResolvedColorscheme`].
    pub fn resolved(self, appearance: Appearance) -> ResolvedColorscheme {
        let polarity = appearance.resolve_for(self);
        let dark = !matches!(polarity, Appearance::Light);
        let spec = self.spec(dark);
        let suffix = if dark { "dark" } else { "light" };
        spec.into_resolved(format!("{}-{suffix}", self.name()))
    }

    /// Return `(bg, ink, accent)` preview swatches for UI theme selectors.
    pub fn preview_swatches(self, appearance: Appearance) -> ([f32; 4], [f32; 4], [f32; 4]) {
        let polarity = appearance.resolve_for(self);
        let spec = self.spec(!matches!(polarity, Appearance::Light));
        (spec.bg, spec.ink, spec.accent)
    }
}

fn studio_spec(dark: bool) -> ThemeSpec {
    if dark {
        ThemeSpec {
            bg: [0.055, 0.067, 0.094, 1.0],
            surface: [0.102, 0.122, 0.165, 1.0],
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
            // Okabe-Ito-inspired colorblind-safe 6-color cycle (dark)
            auto_cycle: vec![
                [0.337, 0.753, 0.980, 1.0], // sky blue
                [0.950, 0.640, 0.220, 1.0], // orange
                [0.270, 0.840, 0.620, 1.0], // bluish green
                [0.950, 0.870, 0.360, 1.0], // yellow
                [0.800, 0.569, 0.969, 1.0], // reddish purple
                [0.960, 0.450, 0.380, 1.0], // vermilion
            ],
        }
    } else {
        ThemeSpec {
            bg: [0.973, 0.980, 0.992, 1.0],
            surface: [0.922, 0.941, 0.969, 1.0],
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
            auto_cycle: vec![
                [0.059, 0.416, 0.780, 1.0], // blue
                [0.835, 0.420, 0.039, 1.0], // orange
                [0.059, 0.529, 0.361, 1.0], // bluish green
                [0.541, 0.247, 0.769, 1.0], // purple
                [0.780, 0.188, 0.239, 1.0], // vermilion
                [0.118, 0.549, 0.690, 1.0], // cyan
            ],
        }
    }
}

fn paper_spec(dark: bool) -> ThemeSpec {
    if dark {
        ThemeSpec {
            bg: [0.110, 0.098, 0.086, 1.0],
            surface: [0.165, 0.149, 0.129, 1.0],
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
            auto_cycle: vec![
                [0.910, 0.490, 0.310, 1.0], // terracotta
                [0.349, 0.741, 0.749, 1.0], // teal
                [0.929, 0.741, 0.310, 1.0], // ochre
                [0.471, 0.780, 0.451, 1.0], // sage
                [0.780, 0.569, 0.839, 1.0], // plum
                [0.439, 0.722, 0.851, 1.0], // slate blue
            ],
        }
    } else {
        ThemeSpec {
            bg: [0.969, 0.949, 0.914, 1.0],
            surface: [0.925, 0.898, 0.851, 1.0],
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
            auto_cycle: vec![
                [0.710, 0.267, 0.118, 1.0], // terracotta
                [0.118, 0.427, 0.478, 1.0], // teal
                [0.690, 0.439, 0.059, 1.0], // ochre
                [0.200, 0.478, 0.220, 1.0], // moss
                [0.459, 0.278, 0.569, 1.0], // plum
                [0.169, 0.439, 0.620, 1.0], // steel blue
            ],
        }
    }
}

fn chalk_spec(dark: bool) -> ThemeSpec {
    if dark {
        ThemeSpec {
            bg: [0.094, 0.125, 0.114, 1.0],
            surface: [0.137, 0.180, 0.165, 1.0],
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
            auto_cycle: vec![
                [0.969, 0.788, 0.369, 1.0], // chalk yellow
                [0.478, 0.831, 0.878, 1.0], // chalk cyan
                [0.961, 0.549, 0.451, 1.0], // chalk coral
                [0.510, 0.851, 0.580, 1.0], // chalk mint
                [0.831, 0.631, 0.929, 1.0], // chalk lavender
                [0.969, 0.678, 0.349, 1.0], // chalk tangerine
            ],
        }
    } else {
        ThemeSpec {
            bg: [0.957, 0.965, 0.949, 1.0],
            surface: [0.898, 0.918, 0.894, 1.0],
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
            auto_cycle: vec![
                [0.620, 0.400, 0.039, 1.0], // warm amber
                [0.098, 0.447, 0.510, 1.0], // deep teal
                [0.749, 0.188, 0.220, 1.0], // crimson
                [0.137, 0.478, 0.278, 1.0], // forest
                [0.451, 0.251, 0.620, 1.0], // violet
                [0.118, 0.427, 0.639, 1.0], // cobalt
            ],
        }
    }
}

fn blueprint_spec(dark: bool) -> ThemeSpec {
    if dark {
        ThemeSpec {
            bg: [0.047, 0.102, 0.212, 1.0],
            surface: [0.078, 0.157, 0.302, 1.0],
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
            auto_cycle: vec![
                [0.369, 0.831, 1.000, 1.0], // cyan
                [1.000, 0.749, 0.329, 1.0], // amber
                [0.349, 0.890, 0.678, 1.0], // emerald
                [0.980, 0.910, 0.451, 1.0], // lemon
                [0.839, 0.620, 1.000, 1.0], // violet
                [1.000, 0.478, 0.510, 1.0], // coral
            ],
        }
    } else {
        ThemeSpec {
            bg: [0.937, 0.965, 0.996, 1.0],
            surface: [0.867, 0.918, 0.976, 1.0],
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
            auto_cycle: vec![
                [0.055, 0.369, 0.741, 1.0], // cobalt
                [0.678, 0.361, 0.039, 1.0], // ochre
                [0.059, 0.490, 0.341, 1.0], // emerald
                [0.490, 0.220, 0.710, 1.0], // purple
                [0.749, 0.161, 0.220, 1.0], // vermilion
                [0.059, 0.447, 0.729, 1.0], // cerulean
            ],
        }
    }
}

fn print_neutral_spec(dark: bool) -> ThemeSpec {
    if dark {
        ThemeSpec {
            bg: [0.060, 0.060, 0.060, 1.0],
            surface: [0.120, 0.120, 0.120, 1.0],
            surface_raised: [0.180, 0.180, 0.180, 1.0],
            surface_glass: [0.120, 0.120, 0.120, 0.85],
            scrim: [0.000, 0.000, 0.000, 0.60],
            ink: [0.960, 0.960, 0.960, 1.0],
            ink_secondary: [0.800, 0.800, 0.800, 1.0],
            ink_muted: [0.650, 0.650, 0.650, 1.0],
            line_subtle: [0.350, 0.350, 0.350, 1.0],
            line: [0.700, 0.700, 0.700, 1.0],
            accent: [0.920, 0.920, 0.920, 1.0],
            accent_2: [0.720, 0.720, 0.720, 1.0],
            info: [0.550, 0.720, 0.920, 1.0],
            ok: [0.500, 0.820, 0.600, 1.0],
            warn: [0.920, 0.760, 0.420, 1.0],
            danger: [0.920, 0.480, 0.480, 1.0],
            auto_cycle: vec![
                [0.940, 0.940, 0.940, 1.0],
                [0.800, 0.800, 0.800, 1.0],
                [0.660, 0.660, 0.660, 1.0],
                [0.520, 0.520, 0.520, 1.0],
                [0.380, 0.380, 0.380, 1.0],
                [0.240, 0.240, 0.240, 1.0],
            ],
        }
    } else {
        ThemeSpec {
            bg: [1.000, 1.000, 1.000, 1.0],
            surface: [0.950, 0.950, 0.950, 1.0],
            surface_raised: [1.000, 1.000, 1.000, 1.0],
            surface_glass: [1.000, 1.000, 1.000, 0.92],
            scrim: [0.000, 0.000, 0.000, 0.16],
            ink: [0.050, 0.050, 0.050, 1.0],
            ink_secondary: [0.200, 0.200, 0.200, 1.0],
            ink_muted: [0.350, 0.350, 0.350, 1.0],
            line_subtle: [0.650, 0.650, 0.650, 1.0],
            line: [0.250, 0.250, 0.250, 1.0],
            accent: [0.120, 0.120, 0.120, 1.0],
            accent_2: [0.320, 0.320, 0.320, 1.0],
            info: [0.150, 0.300, 0.500, 1.0],
            ok: [0.120, 0.420, 0.220, 1.0],
            warn: [0.550, 0.360, 0.050, 1.0],
            danger: [0.650, 0.120, 0.140, 1.0],
            auto_cycle: vec![
                [0.080, 0.080, 0.080, 1.0],
                [0.240, 0.240, 0.240, 1.0],
                [0.380, 0.380, 0.380, 1.0],
                [0.520, 0.520, 0.520, 1.0],
                [0.640, 0.640, 0.640, 1.0],
                [0.760, 0.760, 0.760, 1.0],
            ],
        }
    }
}
