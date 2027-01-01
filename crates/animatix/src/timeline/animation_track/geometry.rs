#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::timeline::property_track::{Interpolate, PropertyTrack};

use super::track_bundle;

/// Default half-size for layout bounds (`[50.0, 50.0]`).
pub const DEFAULT_LAYOUT_HALF_SIZE: [f32; 2] = [50.0, 50.0];
/// Default white color in RGBA (`[1.0, 1.0, 1.0, 1.0]`).
pub const DEFAULT_WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// Placement side for a targeted callout annotation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum CalloutPlace {
    /// Place on the right side of the target (default).
    #[default]
    Right,
    /// Place on the left side of the target.
    Left,
    /// Place above the target.
    Top,
    /// Place below the target.
    Bottom,
    /// Automatically pick the best side.
    Auto,
}

impl CalloutPlace {
    /// Parse from a string identifier or quoted string.
    /// Accepts `right`, `left`, `top`, `above`, `bottom`, `below`, `auto`.
    /// Returns `None` for unrecognised values.
    // Inherent `from_str` returns `Option` (not `Result`) and predates any
    // `FromStr` need; implementing the std trait would change the signature and
    // break call sites that rely on the `Option` return.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "right" => Some(Self::Right),
            "left" => Some(Self::Left),
            "top" | "above" => Some(Self::Top),
            "bottom" | "below" => Some(Self::Bottom),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }

    /// Canonical string representation (lowercase, matches source syntax).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Left => "left",
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Auto => "auto",
        }
    }
}

impl std::fmt::Display for CalloutPlace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Controls whether an actor's position is managed by a layout container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum PlacementMode {
    /// Position is computed by the parent layout container.
    LayoutManaged,
    /// Position is set manually, ignoring layout.
    Manual,
}

impl PlacementMode {
    /// Return the stable source-level name of this mode.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::LayoutManaged => "layout_managed",
            Self::Manual => "manual",
        }
    }

    /// Parse a stable source-level mode name.
    // Inherent `from_str` returns `Option` (not `Result`) to match the
    // established parser helpers in this module; implementing the std trait
    // would change the signature and break call sites.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "layout_managed" => Some(Self::LayoutManaged),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }
}

impl std::fmt::Display for PlacementMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Controls how an actor's dimensions are interpreted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeMode {
    /// Absolute width and height.
    Size,
    /// Uniform scale factor.
    Scale,
}

impl Interpolate for PlacementMode {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { *self } else { *other }
    }
}

/// Anchor point on a 3×3 scene grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum SceneAnchor {
    /// Top-left corner.
    TopLeft,
    /// Top edge center.
    Top,
    /// Top-right corner.
    TopRight,
    /// Left edge center.
    Left,
    /// Center of the scene.
    Center,
    /// Right edge center.
    Right,
    /// Bottom-left corner.
    BottomLeft,
    /// Bottom edge center.
    Bottom,
    /// Bottom-right corner.
    BottomRight,
}

impl SceneAnchor {
    /// All 9 scene grid anchors in canonical order.
    pub const ALL: [Self; 9] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Left,
        Self::Center,
        Self::Right,
        Self::BottomLeft,
        Self::Bottom,
        Self::BottomRight,
    ];

    /// Parse a 9-point anchor name (the `scene.*` vocabulary) into a `SceneAnchor`.
    /// Returns `None` for unrecognised names.
    // Inherent `from_str` returns `Option` (not `Result`) to match the style of
    // `CalloutPlace::from_str`; implementing the std trait would change the
    // signature and break the pattern.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "top_left" => Some(Self::TopLeft),
            "top" => Some(Self::Top),
            "top_right" => Some(Self::TopRight),
            "left" => Some(Self::Left),
            "center" => Some(Self::Center),
            "right" => Some(Self::Right),
            "bottom_left" => Some(Self::BottomLeft),
            "bottom" => Some(Self::Bottom),
            "bottom_right" => Some(Self::BottomRight),
            _ => None,
        }
    }

    /// Canonical string representation (lowercase, matches source syntax).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top_left",
            Self::Top => "top",
            Self::TopRight => "top_right",
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::BottomLeft => "bottom_left",
            Self::Bottom => "bottom",
            Self::BottomRight => "bottom_right",
        }
    }
}

impl Interpolate for SceneAnchor {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { *self } else { *other }
    }
}

/// Edge on a target actor's bounding box for declarative relative placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum RelativeEdge {
    /// Place above the target actor's top edge.
    Above,
    /// Place below the target actor's bottom edge.
    Below,
    /// Place to the left of the target actor's left edge.
    LeftOf,
    /// Place to the right of the target actor's right edge.
    RightOf,
}

impl RelativeEdge {
    /// Parse from property name (`above`, `below`, `left_of`, `right_of`).
    pub fn from_prop_name(name: &str) -> Option<Self> {
        match name {
            "above" => Some(Self::Above),
            "below" => Some(Self::Below),
            "left_of" => Some(Self::LeftOf),
            "right_of" => Some(Self::RightOf),
            _ => None,
        }
    }

    /// Canonical property name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Above => "above",
            Self::Below => "below",
            Self::LeftOf => "left_of",
            Self::RightOf => "right_of",
        }
    }
}

/// Strategy for binding an actor's position to a reference frame.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum PositionBinding {
    /// Absolute coordinates in the scene.
    Absolute,
    /// Offset from a [`SceneAnchor`].
    SceneAnchor {
        /// Anchor point on the scene.
        anchor: SceneAnchor,
        /// Pixel offset from the anchor.
        offset: [f32; 2],
    },
    /// Percentage-based position within the scene, plus offset.
    ScenePercent {
        /// Horizontal percentage (0-1).
        x: f32,
        /// Vertical percentage (0-1).
        y: f32,
        /// Pixel offset from the computed position.
        offset: [f32; 2],
    },
    /// Per-axis percentage and/or pixel coordinates relative to parent or scene, plus offset.
    AxisPercent {
        /// Horizontal percentage (0-1), when that axis uses `%`.
        x_pct: Option<f32>,
        /// Horizontal pixel offset component on this axis.
        x_px: f32,
        /// Vertical percentage (0-1), when that axis uses `%`.
        y_pct: Option<f32>,
        /// Vertical pixel offset component on this axis.
        y_px: f32,
        /// Pixel offset from `offset:`.
        offset: [f32; 2],
    },
    /// Default position inside a container, anchored at a [`SceneAnchor`].
    ContainerDefault {
        /// Anchor point within the container.
        anchor: SceneAnchor,
    },
    /// Percentage-based position inside a container.
    ContainerPercent {
        /// Horizontal percentage (0-1).
        x: f32,
        /// Vertical percentage (0-1).
        y: f32,
    },
    /// Bounds-relative placement against another actor in the same scene.
    RelativeTo {
        /// Target entity whose evaluated bounds anchor this actor.
        target: crate::timeline::EntityId,
        /// Edge on the target actor's bounds.
        edge: RelativeEdge,
        /// Spacing in logical pixels between the adjacent edges.
        gap: f32,
        /// Additional `(x, y)` pixel offset after relative placement.
        offset: [f32; 2],
    },
}

impl Interpolate for PositionBinding {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        match (*self, *other) {
            (Self::Absolute, Self::Absolute) => Self::Absolute,
            (
                Self::SceneAnchor {
                    anchor,
                    offset: start_offset,
                },
                Self::SceneAnchor {
                    anchor: other_anchor,
                    offset: end_offset,
                },
            ) if anchor == other_anchor => Self::SceneAnchor {
                anchor,
                offset: start_offset.interpolate(&end_offset, t),
            },
            (
                Self::ScenePercent {
                    x: start_x,
                    y: start_y,
                    offset: start_offset,
                },
                Self::ScenePercent {
                    x: end_x,
                    y: end_y,
                    offset: end_offset,
                },
            ) => Self::ScenePercent {
                x: start_x.interpolate(&end_x, t),
                y: start_y.interpolate(&end_y, t),
                offset: start_offset.interpolate(&end_offset, t),
            },
            (
                Self::AxisPercent {
                    x_pct: sxp,
                    x_px: sx,
                    y_pct: syp,
                    y_px: sy,
                    offset: so,
                },
                Self::AxisPercent {
                    x_pct: exp,
                    x_px: ex,
                    y_pct: eyp,
                    y_px: ey,
                    offset: eo,
                },
            ) if sxp.is_some() == exp.is_some() && syp.is_some() == eyp.is_some() => {
                Self::AxisPercent {
                    x_pct: sxp.zip(exp).map(|(a, b)| a.interpolate(&b, t)),
                    x_px: sx.interpolate(&ex, t),
                    y_pct: syp.zip(eyp).map(|(a, b)| a.interpolate(&b, t)),
                    y_px: sy.interpolate(&ey, t),
                    offset: so.interpolate(&eo, t),
                }
            },
            (
                Self::ScenePercent { x, y, offset },
                Self::AxisPercent {
                    x_pct: Some(ex),
                    x_px,
                    y_pct: Some(ey),
                    y_px,
                    offset: eo,
                },
            ) => Self::AxisPercent {
                x_pct: Some(x.interpolate(&ex, t)),
                x_px: 0.0f32.interpolate(&x_px, t),
                y_pct: Some(y.interpolate(&ey, t)),
                y_px: 0.0f32.interpolate(&y_px, t),
                offset: offset.interpolate(&eo, t),
            },
            (
                Self::AxisPercent {
                    x_pct: Some(sx),
                    x_px,
                    y_pct: Some(sy),
                    y_px,
                    offset,
                },
                Self::ScenePercent {
                    x: ex,
                    y: ey,
                    offset: eo,
                },
            ) => Self::AxisPercent {
                x_pct: Some(sx.interpolate(&ex, t)),
                x_px: x_px.interpolate(&0.0f32, t),
                y_pct: Some(sy.interpolate(&ey, t)),
                y_px: y_px.interpolate(&0.0f32, t),
                offset: offset.interpolate(&eo, t),
            },
            (
                Self::ContainerDefault { anchor },
                Self::ContainerDefault {
                    anchor: other_anchor,
                },
            ) if anchor == other_anchor => Self::ContainerDefault { anchor },
            (Self::ContainerPercent { x: x1, y: y1 }, Self::ContainerPercent { x: x2, y: y2 }) => {
                Self::ContainerPercent {
                    x: x1.interpolate(&x2, t),
                    y: y1.interpolate(&y2, t),
                }
            },
            (
                Self::RelativeTo {
                    target: t0,
                    edge: e0,
                    gap: g0,
                    offset: o0,
                },
                Self::RelativeTo {
                    target: t1,
                    edge: e1,
                    gap: g1,
                    offset: o1,
                },
            ) if t0 == t1 && e0 == e1 => Self::RelativeTo {
                target: t0,
                edge: e0,
                gap: g0.interpolate(&g1, t),
                offset: o0.interpolate(&o1, t),
            },
            _ => {
                if t < 0.5 {
                    *self
                } else {
                    *other
                }
            },
        }
    }
}

impl Interpolate for Option<crate::timeline::image::SceneImage> {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { self.clone() } else { other.clone() }
    }
}

impl Interpolate for Option<Vec<crate::renderer::types::VelloPath>> {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { self.clone() } else { other.clone() }
    }
}

// GeometryTracks sub-struct

/// Sub-struct holding all geometry-related property tracks.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct GeometryTracks {
    /// Local pose, camera or primitive geometry for an entity in a model space.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub(crate) projection: Option<Box<crate::timeline::projection::ProjectedGeometry>>,
    /// Position track (x, y).
    pub position: Option<PropertyTrack<[f32; 2]>>,
    /// Motion offset applied after layout.
    pub motion_offset: Option<Box<PropertyTrack<[f32; 2]>>>,
    /// Rotation angle in radians.
    pub rotation: Option<PropertyTrack<f32>>,
    /// Scale factor.
    pub scale: Option<PropertyTrack<f32>>,
    /// 2×3 affine transform matrix.
    pub transform: Option<Box<PropertyTrack<[f32; 6]>>>,
    /// Whether the actor is layout-managed or manually placed.
    pub placement_mode: Option<Box<PropertyTrack<PlacementMode>>>,
    /// Position binding strategy.
    pub position_binding: Option<Box<PropertyTrack<PositionBinding>>>,
    /// Width and height.
    pub size: Option<PropertyTrack<[f32; 2]>>,
    /// Size allocated by the layout system.
    pub layout_size: Option<PropertyTrack<[f32; 2]>>,
    /// Size specification for percentage/auto/fill sizing (non-animated, set at build time).
    pub size_spec: Option<crate::timeline::taffy_layout::ChildSizeSpec>,
    /// Minimum width constraint.
    pub min_width: Option<Box<PropertyTrack<f32>>>,
    /// Minimum height constraint.
    pub min_height: Option<Box<PropertyTrack<f32>>>,
    /// Maximum width constraint for layout items (`max_item_width`).
    ///
    /// Distinct from `max_width`, which is the text wrap width.
    pub max_item_width: Option<Box<PropertyTrack<f32>>>,
    /// Maximum height constraint.
    pub max_height: Option<Box<PropertyTrack<f32>>>,
    /// Cold actor-specific geometry tracks (Callout, Connector, Audio, Mask).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub extras: Option<Box<GeometryExtras>>,
    /// A Group composites its own inherited opacity once for its whole subtree.
    #[cfg_attr(feature = "serde", serde(default))]
    pub isolate_opacity: bool,
}

/// Cold actor-specific geometry tracks stored behind a single pointer on
/// [`GeometryTracks`] so ordinary actors avoid paying per-field slot overhead.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct GeometryExtras {
    /// Local 2D pivot point `(x, y)` for rotation, scale, tilt, and affine transforms.
    #[cfg_attr(feature = "serde", serde(default))]
    pub pivot: Option<Box<PropertyTrack<[f32; 2]>>>,
    /// Label position offset for callout annotations.
    pub label_at: Option<Box<PropertyTrack<[f32; 2]>>>,
    /// Target actor path for targeted callout mode.
    pub callout_target: Option<Box<PropertyTrack<String>>>,
    /// Placement hint for targeted callout.
    pub callout_place: Option<Box<PropertyTrack<CalloutPlace>>>,
    /// Standoff distance between callout tip and target.
    pub callout_standoff: Option<Box<PropertyTrack<f32>>>,
    /// Offset applied to the callout anchor on the target side.
    pub callout_to_offset: Option<Box<PropertyTrack<[f32; 2]>>>,
    /// Connector start endpoint (actor anchor or coordinate point).
    pub connector_from: Option<Box<PropertyTrack<ConnectorEndpoint>>>,
    /// Connector end endpoint (actor anchor or coordinate point).
    pub connector_to: Option<Box<PropertyTrack<ConnectorEndpoint>>>,
    /// Connector routing strategy (Elbow, LBend, Straight).
    pub connector_routing: Option<Box<PropertyTrack<ConnectorRouting>>>,
    /// Connector arrowhead toggle.
    pub connector_arrow: Option<Box<PropertyTrack<bool>>>,
    /// Audio playback volume track.
    pub volume: Option<Box<PropertyTrack<f32>>>,
    /// Explicit direct child providing a Mask's clip geometry.
    #[cfg_attr(feature = "serde", serde(default))]
    pub mask_clip: Option<Box<MaskClip>>,
    /// Whether this actor hosts a rich `@label` child slot rendered at its computed label anchor.
    #[cfg_attr(feature = "serde", serde(default))]
    pub has_label_slot: bool,
}

impl GeometryExtras {
    /// Static lane names for cold tracks when `extras` is absent.
    pub const LANE_NAMES: &'static [&'static str] = &[
        "pivot",
        "label_at",
        "callout_target",
        "callout_place",
        "callout_standoff",
        "callout_to_offset",
        "connector_from",
        "connector_to",
        "connector_routing",
        "connector_arrow",
        "volume",
    ];
}

// every animated track field in GeometryExtras must be listed here
track_bundle!(GeometryExtras {
    pivot,
    label_at,
    callout_target,
    callout_place,
    callout_standoff,
    callout_to_offset,
    connector_from,
    connector_to,
    connector_routing,
    connector_arrow,
    volume,
});

// every animated track field directly on GeometryTracks must be listed here
track_bundle!(GeometryTracks {
    position,
    motion_offset,
    rotation,
    scale,
    transform,
    placement_mode,
    position_binding,
    size,
    layout_size,
    min_width,
    min_height,
    max_item_width,
    max_height,
}; extras: extras => GeometryExtras);

/// A Mask's explicit clip provider. Entity identity is resolved per scene.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct MaskClip {
    /// Resolved or forward-declared actor label.
    pub(crate) label: String,
    /// Bound direct child in this scene.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) id: Option<crate::timeline::EntityId>,
}

/// Endpoint of a smart connector (either an explicit point or a target actor anchor).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ConnectorEndpoint {
    /// Explicit (x, y) coordinate point.
    Point([f32; 2]),
    /// Named actor with an optional side anchor and world-space offset.
    Target {
        /// Target actor label.
        actor: String,
        /// Anchor side on the target actor.
        anchor: Option<SceneAnchor>,
        /// Optional world-space pixel offset applied after resolving the anchor.
        #[cfg_attr(feature = "serde", serde(default))]
        offset: [f32; 2],
    },
    /// A named actor geometry point, bound before frame evaluation.
    BoundActor {
        /// Source identity used when rebuilding or carrying the scene.
        actor: String,
        /// Geometry member to read.
        point: crate::timeline::ActorPoint,
        /// Optional world-space pixel offset applied after resolving the point.
        #[cfg_attr(feature = "serde", serde(default))]
        offset: [f32; 2],
        /// Entity identity in the current scene.
        #[cfg_attr(feature = "serde", serde(skip))]
        id: Option<crate::timeline::EntityId>,
    },
}

impl Default for ConnectorEndpoint {
    fn default() -> Self {
        Self::Point([0.0, 0.0])
    }
}

impl Interpolate for ConnectorEndpoint {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        match (self, other) {
            (Self::Point(a), Self::Point(b)) => {
                Self::Point([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t])
            },
            _ => {
                if t < 0.5 {
                    self.clone()
                } else {
                    other.clone()
                }
            },
        }
    }
}

/// Routing algorithm for smart connectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ConnectorRouting {
    /// 2-bend orthogonal routing with bus margin.
    #[default]
    Elbow,
    /// 1-bend L-shape orthogonal routing.
    LBend,
    /// Direct straight point-to-point connection.
    Straight,
    /// Smooth cubic Bézier curve following endpoint normals.
    Curved,
}

impl std::str::FromStr for ConnectorRouting {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "elbow" => Ok(Self::Elbow),
            "l-bend" | "lbend" => Ok(Self::LBend),
            "straight" => Ok(Self::Straight),
            "curved" => Ok(Self::Curved),
            _ => Err(()),
        }
    }
}

impl Interpolate for ConnectorRouting {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { *self } else { *other }
    }
}

impl GeometryTracks {
    /// Model and camera property lanes exposed by this entity, including empty tracks.
    pub fn model_keyframes(&self) -> impl Iterator<Item = (&'static str, Vec<u64>)> + '_ {
        self.projection.iter().flat_map(|g| {
            ["at", "rotate", "size", "radius", "height", "view"]
                .into_iter()
                .filter_map(|n| g.times(n).map(|v| (n, v)))
        })
    }
    /// Latest keyframe across the geometry property tracks.
    pub fn max_keyframe_time(&self) -> Option<u64> {
        self.tracks_max_keyframe_time()
            .max(self.projection.as_ref().and_then(|g| g.latest()))
    }

    /// Whether any geometry property track has animated keyframes.
    pub fn has_any_keyframes(&self) -> bool {
        self.projection.as_ref().is_some_and(|g| g.animated()) || self.tracks_has_any_keyframes()
    }

    /// Read-only access to cold actor-specific geometry extras.
    #[inline]
    pub fn extras(&self) -> Option<&GeometryExtras> {
        self.extras.as_deref()
    }

    /// Mutable access to cold actor-specific geometry extras, allocating lazily.
    #[inline]
    pub fn extras_mut(&mut self) -> &mut GeometryExtras {
        self.extras.get_or_insert_with(Default::default)
    }
}

impl GeometryTracks {
    /// Evaluate `layout_size` at `time_ms`.
    pub fn layout_size_get(&self, time_ms: u64) -> Option<[f32; 2]> {
        self.layout_size.as_ref().map(|t| t.evaluate(time_ms))
    }
    /// Return the last value of `layout_size`.
    pub fn layout_size_last(&self) -> Option<[f32; 2]> {
        self.layout_size.as_ref().map(|t| t.last_value())
    }
    /// Ensure `layout_size` exists, creating it with `default` if absent.
    pub fn ensure_layout_size(&mut self, default: [f32; 2]) -> &mut PropertyTrack<[f32; 2]> {
        self.layout_size.get_or_insert_with(|| PropertyTrack::new(default))
    }
    /// Return `true` if `layout_size` has been set.
    pub fn has_layout_size(&self) -> bool {
        self.layout_size.is_some()
    }
}
