mod actions;
pub(crate) mod bundle;
mod geometry;
mod highlight;
mod shape;
mod style;
#[cfg(test)]
mod tests;
mod text;
pub mod text_subunits;

pub use super::dispatch::{TrackFieldMut, TrackFieldRef};
pub use actions::{ActionCategory, ActionEvent};
pub(crate) use bundle::track_bundle;
pub use geometry::{
    CalloutPlace, ConnectorEndpoint, ConnectorRouting, DEFAULT_LAYOUT_HALF_SIZE, DEFAULT_WHITE,
    GeometryExtras, GeometryTracks, MaskClip, PlacementMode, PositionBinding, RelativeEdge,
    ResizeMode, SceneAnchor,
};
pub use highlight::HighlightTracks;
pub(crate) use highlight::TermHighlightStyle;
pub use shape::ShapeTracks;
pub use style::{BlendMode, StyleExtras, StyleTracks};
pub use text::{TextSpan, TextTracks, apply_split_text_animation};
pub use text_subunits::{
    SubUnitFrameValues, SubUnitKind, SubUnitOverride, SubUnitProp, SubUnitSelector,
    TextSubUnitTracks, scan_all_stmts_for_chars,
};
