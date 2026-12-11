#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::renderer::types::GradientSpec;
use crate::timeline::morph::MorphOptions;
use crate::timeline::property_track::PropertyTrack;

use super::track_bundle;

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
    /// Optional model-space hidden-line color; absence disables the overlay.
    pub hidden_stroke: Option<Box<PropertyTrack<[f32; 4]>>>,
    /// Stroke draw progress (0-1).
    pub stroke_progress: Option<Box<PropertyTrack<f32>>>,
    /// Fill opacity multiplier.
    pub fill_opacity: Option<Box<PropertyTrack<f32>>>,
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
    pub blend: Option<Box<PropertyTrack<String>>>,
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
}

// every animated track field must be listed here
track_bundle!(StyleTracks {
    color,
    opacity,
    stroke_width,
    stroke_color,
    hidden_stroke,
    stroke_progress,
    fill_opacity,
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
});

impl StyleTracks {
    /// Latest keyframe across the style property tracks.
    pub fn max_keyframe_time(&self) -> Option<u64> {
        self.tracks_max_keyframe_time()
    }

    /// Whether any style property track has animated keyframes.
    pub fn has_any_keyframes(&self) -> bool {
        self.tracks_has_any_keyframes()
    }
}
