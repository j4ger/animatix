//! ECS Components for Animatix Timeline.
//!
//! This module defines strongly-typed data components attached to entities in
//! the timeline world, separating domain concerns (coordinates, layout, shapes,
//! styling) from monolithic tracks.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use animatix_text::transcript::SpeechTranscript;

use super::build::utils::ScaleType;
use super::entity::EntityId;
use super::property_track::PropertyTrack;

/// 2D Mathematical Coordinate Frame Component.
///
/// Attached to coordinate host entities (such as `Graph`). Holds domains,
/// axis scales, padding, and screen transformation properties.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct CoordinateFrameComponent {
    /// Domain of the horizontal math axis `[min_x, max_x]`.
    pub x_domain: [f64; 2],
    /// Domain of the vertical math axis `[min_y, max_y]`.
    pub y_domain: [f64; 2],
    /// Scaling algorithm for the horizontal axis.
    pub x_scale: ScaleType,
    /// Scaling algorithm for the vertical axis.
    pub y_scale: ScaleType,
    /// Internal padding `[left, right, top, bottom]` in pixels.
    pub padding: [f64; 4],
    /// Whether to display background grid lines.
    pub grid: bool,
    /// Whether to display axis tick marks.
    pub ticks: bool,
    /// Axis tick label display mode (`"auto"`, `"x"`, `"y"`, `"both"`, `"false"`).
    pub tick_labels: String,
    /// Graph presentation and optional authored tick positions.
    #[cfg_attr(feature = "serde", serde(default))]
    pub axis_options: GraphAxisOptions,
}

impl CoordinateFrameComponent {
    /// Map a 2D data-space coordinate `(x, y)` into local pixel coordinates relative
    /// to the host plot's center, honoring `padding`, `x_domain`/`y_domain`, and
    /// linear/log axis scales identically to `build_graph_paths`.
    #[inline]
    pub fn map_data_to_screen(&self, host_half_size: [f32; 2], data_pos: [f64; 2]) -> [f32; 2] {
        let [pad_left, pad_right, pad_top, pad_bottom] = self.padding;
        let hw = host_half_size[0] as f64;
        let hh = host_half_size[1] as f64;
        let plot_fw = (2.0 * hw - pad_left - pad_right).max(0.0);
        let plot_fh = (2.0 * hh - pad_top - pad_bottom).max(0.0);
        let shift_x = (pad_left - pad_right) / 2.0;
        let shift_y = (pad_top - pad_bottom) / 2.0;
        let norm_x = super::build::utils::normalize(
            data_pos[0],
            self.x_domain[0],
            self.x_domain[1],
            self.x_scale,
        );
        let norm_y = super::build::utils::normalize(
            data_pos[1],
            self.y_domain[0],
            self.y_domain[1],
            self.y_scale,
        );
        let sx = shift_x + (norm_x - 0.5) * plot_fw;
        let sy = shift_y + (0.5 - norm_y) * plot_fh;
        [sx as f32, sy as f32]
    }
}

/// Authored major tick specification for a graph axis: either explicit math-space
/// positions or a target non-negative tick count.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum AxisTicks {
    /// Explicit math-space tick positions.
    Values(Vec<f64>),
    /// Target number of automatically spaced major ticks (`0` suppresses ticks).
    Count(usize),
}

/// Declaration-time options for a graph's major ticks and labels.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct GraphAxisOptions {
    /// Font size for the explainer's size-aware major ticks and labels.
    pub label_size: Option<f64>,
    /// Place horizontal labels in the bottom margin of the plot.
    #[cfg_attr(feature = "serde", serde(default))]
    pub label_x_at_edge: bool,
    /// Horizontal tick positions or target count.
    pub x_ticks: Option<AxisTicks>,
    /// Vertical tick positions or target count.
    pub y_ticks: Option<AxisTicks>,
    /// Optional custom labels aligned with `x_ticks` (or generated x ticks).
    #[cfg_attr(feature = "serde", serde(default))]
    pub x_tick_labels: Option<Vec<String>>,
    /// Optional custom labels aligned with `y_ticks` (or generated y ticks).
    #[cfg_attr(feature = "serde", serde(default))]
    pub y_tick_labels: Option<Vec<String>>,
}

impl Default for CoordinateFrameComponent {
    fn default() -> Self {
        Self {
            x_domain: super::plot::DEFAULT_AXIS_DOMAIN,
            y_domain: super::plot::DEFAULT_AXIS_DOMAIN,
            x_scale: ScaleType::Linear,
            y_scale: ScaleType::Linear,
            padding: [0.0; 4],
            grid: false,
            ticks: false,
            tick_labels: "auto".to_string(),
            axis_options: GraphAxisOptions::default(),
        }
    }
}

/// A target accepted by [`crate::timeline::Timeline::set_coordinate_frame`].
///
/// Build code already holds the [`EntityId`]; the action / carry / test
/// boundary holds the actor label. Resolving the label happens once, at the
/// boundary, so the component store itself is only ever keyed by id.
#[derive(Clone, Copy, Debug)]
pub enum CoordinateFrameTarget<'a> {
    /// Stable entity handle (no label lookup).
    Id(EntityId),
    /// Actor label, resolved through the entity store.
    Label(&'a str),
}

impl From<EntityId> for CoordinateFrameTarget<'_> {
    #[inline(always)]
    fn from(id: EntityId) -> Self {
        Self::Id(id)
    }
}

impl<'a> From<&'a str> for CoordinateFrameTarget<'a> {
    #[inline(always)]
    fn from(label: &'a str) -> Self {
        Self::Label(label)
    }
}

/// Resolved Coordinate Context passed to child plot entities during building/sampling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoordinateContext {
    /// The EntityId of the parent host providing this coordinate context.
    pub host_id: EntityId,
    /// Domain of the horizontal math axis `[min_x, max_x]`.
    pub x_domain: [f64; 2],
    /// Domain of the vertical math axis `[min_y, max_y]`.
    pub y_domain: [f64; 2],
    /// Scaling algorithm for the horizontal axis.
    pub x_scale: ScaleType,
    /// Scaling algorithm for the vertical axis.
    pub y_scale: ScaleType,
    /// Internal padding `[left, right, top, bottom]` in pixels.
    pub padding: [f64; 4],
    /// Full width and height of the host plot area in pixels.
    pub full_size: [f64; 2],
}

impl CoordinateContext {
    /// Create a new coordinate context from a frame component and full size.
    pub fn new(host_id: EntityId, frame: &CoordinateFrameComponent, full_size: [f64; 2]) -> Self {
        Self {
            host_id,
            x_domain: frame.x_domain,
            y_domain: frame.y_domain,
            x_scale: frame.x_scale,
            y_scale: frame.y_scale,
            padding: frame.padding,
            full_size,
        }
    }
}

/// Whether an actor is carried into the successor scene.
///
/// Written by the `persist` / `remove` actions. An entity without this
/// component has never been targeted by either action, which resolves exactly
/// like a `false` flag (the pre-ECS `persistence_flags` map default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct PersistenceComponent {
    /// `true` = carry the actor across a scene boundary; `false` = `remove`d.
    pub persistent: bool,
}

/// Auto-color slot assigned by `color: auto`, indexing the colorscheme cycle.
///
/// Presence means the actor was declared with `color: auto`; the slot is
/// carried across scenes so the actor keeps the same cycle color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct AutoColorComponent {
    /// Slot index into the resolved colorscheme's `auto_cycle`.
    pub slot: usize,
}

/// Animated child order for a layout container.
///
/// Written by the `swap` / `reorder` actions. The track holds
/// [`EntityId`]s so the frame path never hashes a label to restore an order;
/// labels are resolved only at the language / layout boundary.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ChildOrderComponent {
    /// Animated child order, sampled per frame by the layout path.
    pub track: PropertyTrack<Vec<EntityId>>,
}

/// Parsed speech transcript attached to an `Audio` / `Captions` actor.
///
/// Holds the word-level timing data used by the captions renderer and the GUI
/// speech lanes.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct TranscriptComponent(pub SpeechTranscript);

/// Precomputed or cached local-space bounding box for an entity.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct LocalBoundsComponent(pub kurbo::Rect);

/// Component-instance public property aliases, mapping an exported alias name
/// (e.g. `"reading"`) to `(target_entity, target_property)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct PublicPropsComponent {
    /// Alias -> `(target_entity_id, target_property_name)`.
    pub aliases: std::collections::BTreeMap<String, (crate::timeline::EntityId, String)>,
    /// Optional default direct-assignment target `(target_entity_id, target_property_name)`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub default_prop: Option<(crate::timeline::EntityId, String)>,
}
