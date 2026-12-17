#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::renderer::types::GradientSpec;
use crate::timeline::morph::MorphOptions;
use crate::timeline::property_track::PropertyTrack;

use super::track_bundle;

/// CSS compositing blend mode stored directly in [`StyleExtras::blend`] so
/// per-frame evaluation performs zero string allocations or comparisons.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum BlendMode {
    /// Default source-over compositing (no isolated layer needed).
    #[default]
    Normal,
    /// Multiply blend mode.
    Multiply,
    /// Screen blend mode.
    Screen,
    /// Overlay blend mode.
    Overlay,
    /// Darken blend mode.
    Darken,
    /// Lighten blend mode.
    Lighten,
    /// Color-dodge blend mode.
    ColorDodge,
    /// Color-burn blend mode.
    ColorBurn,
    /// Hard-light blend mode.
    HardLight,
    /// Soft-light blend mode.
    SoftLight,
    /// Difference blend mode.
    Difference,
    /// Exclusion blend mode.
    Exclusion,
    /// Hue blend mode.
    Hue,
    /// Saturation blend mode.
    Saturation,
    /// Color blend mode.
    Color,
    /// Luminosity blend mode.
    Luminosity,
}

impl BlendMode {
    /// Parse a CSS mix-blend-mode name (empty string maps to [`BlendMode::Normal`]).
    pub fn from_str_name(name: &str) -> Option<Self> {
        match name {
            "" | "normal" => Some(Self::Normal),
            "multiply" => Some(Self::Multiply),
            "screen" => Some(Self::Screen),
            "overlay" => Some(Self::Overlay),
            "darken" => Some(Self::Darken),
            "lighten" => Some(Self::Lighten),
            "color-dodge" | "color_dodge" => Some(Self::ColorDodge),
            "color-burn" | "color_burn" => Some(Self::ColorBurn),
            "hard-light" | "hard_light" => Some(Self::HardLight),
            "soft-light" | "soft_light" => Some(Self::SoftLight),
            "difference" => Some(Self::Difference),
            "exclusion" => Some(Self::Exclusion),
            "hue" => Some(Self::Hue),
            "saturation" => Some(Self::Saturation),
            "color" => Some(Self::Color),
            "luminosity" => Some(Self::Luminosity),
            _ => None,
        }
    }

    /// Canonical CSS mix-blend-mode name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
            Self::Darken => "darken",
            Self::Lighten => "lighten",
            Self::ColorDodge => "color-dodge",
            Self::ColorBurn => "color-burn",
            Self::HardLight => "hard-light",
            Self::SoftLight => "soft-light",
            Self::Difference => "difference",
            Self::Exclusion => "exclusion",
            Self::Hue => "hue",
            Self::Saturation => "saturation",
            Self::Color => "color",
            Self::Luminosity => "luminosity",
        }
    }

    /// Convert to `peniko::Mix`, returning `None` for [`BlendMode::Normal`]
    /// (source-over default requires no compositing layer).
    pub const fn to_peniko_mix(self) -> Option<peniko::Mix> {
        match self {
            Self::Normal => None,
            Self::Multiply => Some(peniko::Mix::Multiply),
            Self::Screen => Some(peniko::Mix::Screen),
            Self::Overlay => Some(peniko::Mix::Overlay),
            Self::Darken => Some(peniko::Mix::Darken),
            Self::Lighten => Some(peniko::Mix::Lighten),
            Self::ColorDodge => Some(peniko::Mix::ColorDodge),
            Self::ColorBurn => Some(peniko::Mix::ColorBurn),
            Self::HardLight => Some(peniko::Mix::HardLight),
            Self::SoftLight => Some(peniko::Mix::SoftLight),
            Self::Difference => Some(peniko::Mix::Difference),
            Self::Exclusion => Some(peniko::Mix::Exclusion),
            Self::Hue => Some(peniko::Mix::Hue),
            Self::Saturation => Some(peniko::Mix::Saturation),
            Self::Color => Some(peniko::Mix::Color),
            Self::Luminosity => Some(peniko::Mix::Luminosity),
        }
    }
}

impl std::fmt::Display for BlendMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// StyleTracks sub-struct

/// Sub-struct holding all style-related property tracks.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct StyleTracks {
    /// Fill color in RGBA.
    pub color: Option<PropertyTrack<[f32; 4]>>,
    /// Overall opacity multiplier.
    pub opacity: Option<PropertyTrack<f32>>,
    /// Stroke width.
    pub stroke_width: Option<PropertyTrack<f32>>,
    /// Stroke color in RGBA.
    pub stroke_color: Option<PropertyTrack<[f32; 4]>>,
    /// Stroke draw progress (0-1).
    pub stroke_progress: Option<Box<PropertyTrack<f32>>>,
    /// Fill opacity multiplier.
    pub fill_opacity: Option<Box<PropertyTrack<f32>>>,
    /// Cold style tracks (dash, gradient, blend, line cap/join, hidden stroke, morph).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub extras: Option<Box<StyleExtras>>,
}

/// Cold style property tracks stored behind a single pointer on [`StyleTracks`]
/// so ordinary actors pay only 8 bytes in `RequiredStore<StyleTracks>`.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct StyleExtras {
    /// Optional model-space hidden-line color; absence disables the overlay.
    pub hidden_stroke: Option<Box<PropertyTrack<[f32; 4]>>>,
    /// Stroke line cap (0=Butt, 1=Round, 2=Square).
    pub line_cap: Option<Box<PropertyTrack<u32>>>,
    /// Stroke line join (0=Miter, 1=Round, 2=Bevel).
    pub line_join: Option<Box<PropertyTrack<u32>>>,
    /// Stroke dash pattern (alternating segment/gap lengths in scene pixels;
    /// empty = solid stroke).
    pub dash_pattern: Option<Box<PropertyTrack<Vec<f32>>>>,
    /// Phase offset into the dash pattern (animatable: marching ants).
    pub dash_offset: Option<Box<PropertyTrack<f32>>>,
    /// Compositing blend mode for the node's subtree; "normal" = source-over.
    pub blend: Option<Box<PropertyTrack<BlendMode>>>,
    /// Fill paint that ramps between colors, overriding `color`'s fill.
    pub fill_gradient: Option<Box<PropertyTrack<GradientSpec>>>,
    /// Stroke paint that ramps between colors, overriding `stroke_color`.
    pub stroke_gradient: Option<Box<PropertyTrack<GradientSpec>>>,
    /// How a gradient behaves past its end stops ("pad", "repeat", "reflect").
    pub gradient_extend: Option<Box<PropertyTrack<String>>>,
    /// Color space a gradient ramps through ("oklab", "srgb").
    pub gradient_space: Option<Box<PropertyTrack<String>>>,
    /// Path morphing options.
    pub morph_options: Option<Box<PropertyTrack<MorphOptions>>>,
    /// Sibling drawing order within the same 2D parent container (default 0; higher draws on top).
    pub z_index: Option<Box<PropertyTrack<f32>>>,
}

impl StyleExtras {
    /// Static lane names for cold style tracks when `extras` is absent.
    pub const LANE_NAMES: &'static [&'static str] = &[
        "hidden_stroke",
        "line_cap",
        "line_join",
        "dash_pattern",
        "dash_offset",
        "blend",
        "fill_gradient",
        "stroke_gradient",
        "gradient_extend",
        "gradient_space",
        "morph_options",
        "z_index",
    ];
}

// every animated track field in StyleExtras must be listed here
track_bundle!(StyleExtras {
    hidden_stroke,
    line_cap,
    line_join,
    dash_pattern,
    dash_offset,
    blend,
    fill_gradient,
    stroke_gradient,
    gradient_extend,
    gradient_space,
    morph_options,
    z_index,
});

// every animated track field directly on StyleTracks must be listed here
track_bundle!(StyleTracks {
    color,
    opacity,
    stroke_width,
    stroke_color,
    stroke_progress,
    fill_opacity,
}; extras: extras => StyleExtras);

impl StyleTracks {
    /// Latest keyframe across the style property tracks.
    pub fn max_keyframe_time(&self) -> Option<u64> {
        self.tracks_max_keyframe_time()
    }

    /// Whether any style property track has animated keyframes.
    pub fn has_any_keyframes(&self) -> bool {
        self.tracks_has_any_keyframes()
    }

    /// Read-only access to cold style tracks.
    #[inline]
    pub fn extras(&self) -> Option<&StyleExtras> {
        self.extras.as_deref()
    }

    /// Mutable access to cold style tracks, allocating lazily.
    #[inline]
    pub fn extras_mut(&mut self) -> &mut StyleExtras {
        self.extras.get_or_insert_with(Default::default)
    }
}
