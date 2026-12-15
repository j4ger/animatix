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
        let dark = !matches!(polarity, Appearance::Light);
        let spec = match self {
            Self::Studio => studio_spec(dark),
            Self::Paper => paper_spec(dark),
            Self::Chalk => chalk_spec(dark),
            Self::Blueprint => blueprint_spec(dark),
        };
        let suffix = if dark { "dark" } else { "light" };
        spec.into_resolved(format!("{}-{suffix}", self.name()))
    }
}

fn studio_spec(dark: bool) -> ThemeSpec {
    if dark {
        ThemeSpec {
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
        }
    } else {
        ThemeSpec {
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
        }
    }
}

fn paper_spec(dark: bool) -> ThemeSpec {
    if dark {
        ThemeSpec {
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
        }
    } else {
        ThemeSpec {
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
        }
    }
}

fn chalk_spec(dark: bool) -> ThemeSpec {
    if dark {
        ThemeSpec {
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
        }
    } else {
        ThemeSpec {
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
        }
    }
}

fn blueprint_spec(dark: bool) -> ThemeSpec {
    if dark {
        ThemeSpec {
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
        }
    } else {
        ThemeSpec {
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
        }
    }
}
