//! Primitive-specific payload definitions.
//!
//! Decouples primitive-specific storage (plots, charts, SVG vector paths, raster
//! images) from the per-entity `World` components, so an actor carries at
//! most one kind of primitive state rather than a flat field per primitive.

use std::collections::HashMap;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::timeline::image::SceneImage;
use crate::timeline::plot::{BarDataTransition, ColorScaleTracks, FuncTransition, ProceduralPlot};
use crate::timeline::{BarChartLayout, EntityId, PropertyTrack, VelloPath};

/// Caption placements resolved with the same ordered datasets as the bars.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub(crate) struct BarCaptions {
    pub(crate) entities: std::collections::HashSet<EntityId>,
    pub(crate) initial: CaptionPlacements,
    pub(crate) transitions: Vec<BarCaptionTransition>,
}

type CaptionPlacements = std::collections::BTreeMap<EntityId, [f64; 2]>;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub(crate) struct BarCaptionTransition {
    pub(crate) active: CaptionPlacements,
    pub(crate) settled: CaptionPlacements,
}

/// Per-actor plot and bar-chart state. Function transitions blend sampled values
/// or crossfade the two paths. Bar transitions match heights by label.
/// See `docs/architecture.md` §10 for the extension checklist.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct PlotPayload {
    /// Procedural plot generator, re-sampled each frame.
    pub procedural_plot: Option<ProceduralPlot>,
    /// Per-parameter keyframe tracks for procedural plot actors (e.g. "freq" -> f64 track).
    pub plot_param_tracks: HashMap<String, PropertyTrack<f64>>,
    /// Function transitions (side-channel for non-interpolatable closures).
    pub func_transitions: Vec<FuncTransition>,
    /// Layout resolved from the declaration for bar charts.
    pub(crate) bar_layout: Option<BarChartLayout>,
    /// Base dataset for bar charts.
    pub bar_data: Vec<(String, f32)>,
    /// Timed dataset transitions for bar charts.
    pub bar_data_transitions: Vec<BarDataTransition>,
    /// Layouts of prebuilt caption actors for a chart with timed data.
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) bar_captions: Option<Box<BarCaptions>>,
    /// Keyframed scientific color-scale tracks (`palette`, `color_domain`, `out_of_range`).
    #[cfg_attr(feature = "serde", serde(default))]
    pub color_scale: Option<Box<ColorScaleTracks>>,
}

/// Payload for vector SVG assets and timed SVG frame sequences.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct SvgPayload {
    /// Static SVG paths from declarations.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub svg_paths: Vec<VelloPath>,
    /// Keyframed SVG paths from timed `Svg.url` assignments.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub svg_paths_track: Option<PropertyTrack<Option<Vec<VelloPath>>>>,
}

/// Payload for raster images.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ImagePayload {
    /// Raster image data track.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub image: Option<PropertyTrack<Option<SceneImage>>>,
}

/// Polymorphic payload holding primitive-specific state on an actor track.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum PrimitivePayload {
    /// Default empty payload (used for basic shapes, containers, text without extra payload).
    #[default]
    None,
    /// Procedural plot or bar chart payload.
    Plot(Box<PlotPayload>),
    /// Vector SVG asset payload.
    Svg(Box<SvgPayload>),
    /// Raster image payload.
    Image(Box<ImagePayload>),
}

impl PrimitivePayload {
    /// Return a reference to the plot payload if present.
    pub fn as_plot(&self) -> Option<&PlotPayload> {
        match self {
            Self::Plot(p) => Some(p),
            _ => None,
        }
    }

    /// Return a mutable reference to the plot payload if present.
    pub fn as_plot_mut(&mut self) -> Option<&mut PlotPayload> {
        match self {
            Self::Plot(p) => Some(p),
            _ => None,
        }
    }

    /// Ensure the payload is initialized as a [`PlotPayload`] and return a mutable reference.
    pub fn ensure_plot(&mut self) -> &mut PlotPayload {
        if !matches!(self, Self::Plot(_)) {
            *self = Self::Plot(Box::default());
        }
        match self {
            Self::Plot(p) => p,
            _ => unreachable!(),
        }
    }

    /// Return a reference to the SVG payload if present.
    pub fn as_svg(&self) -> Option<&SvgPayload> {
        match self {
            Self::Svg(p) => Some(p),
            _ => None,
        }
    }

    /// Return a mutable reference to the SVG payload if present.
    pub fn as_svg_mut(&mut self) -> Option<&mut SvgPayload> {
        match self {
            Self::Svg(p) => Some(p),
            _ => None,
        }
    }

    /// Ensure the payload is initialized as a [`SvgPayload`] and return a mutable reference.
    pub fn ensure_svg(&mut self) -> &mut SvgPayload {
        if !matches!(self, Self::Svg(_)) {
            *self = Self::Svg(Box::default());
        }
        match self {
            Self::Svg(p) => p,
            _ => unreachable!(),
        }
    }

    /// Return a reference to the image payload if present.
    pub fn as_image(&self) -> Option<&ImagePayload> {
        match self {
            Self::Image(p) => Some(p),
            _ => None,
        }
    }

    /// Return a mutable reference to the image payload if present.
    pub fn as_image_mut(&mut self) -> Option<&mut ImagePayload> {
        match self {
            Self::Image(p) => Some(p),
            _ => None,
        }
    }

    /// Ensure the payload is initialized as an [`ImagePayload`] and return a mutable reference.
    pub fn ensure_image(&mut self) -> &mut ImagePayload {
        if !matches!(self, Self::Image(_)) {
            *self = Self::Image(Box::default());
        }
        match self {
            Self::Image(p) => p,
            _ => unreachable!(),
        }
    }
}

impl SvgPayload {
    /// Evaluate SVG paths at `time_ms`, preferring timed assignments over the
    /// declaration-level static path set.
    pub fn svg_paths_at(&self, time_ms: u64) -> Option<Vec<crate::renderer::types::VelloPath>> {
        self.svg_paths_track
            .as_ref()
            .and_then(|track| track.evaluate(time_ms))
            .or_else(|| {
                if self.svg_paths.is_empty() {
                    None
                } else {
                    Some(self.svg_paths.clone())
                }
            })
    }
}
