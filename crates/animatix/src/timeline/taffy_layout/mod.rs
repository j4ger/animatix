//! Taffy-backed Row, Col, and Grid layout.
//!
//! Build-time and dynamic layout convert Taffy's top-left coordinates to
//! center-relative child positions. Manual children still reserve slots;
//! callers decide which computed positions to publish. Stack placement is separate.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};
use taffy::prelude::*;

use crate::timeline::LayoutType;
use crate::timeline::layout::ChildExtent;
#[cfg(test)]
use crate::timeline::layout::compute_container_size;

mod grid;
mod linear;
mod specs;
mod style;
#[cfg(test)]
mod tests;
mod types;

pub use grid::{compute_taffy_grid_layout, compute_taffy_grid_layout_with_specs};
#[cfg(test)]
pub use linear::compute_taffy_linear_layout_with_baselines;
pub use linear::{compute_taffy_linear_layout, compute_taffy_linear_layout_with_specs};
pub use specs::{ChildSizeSpec, SizeSpec, parse_size_spec};
pub use types::{SizeConstraints, TaffyLayoutOutput, TaffyLayoutResult};
