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
pub use specs::{ChildSizeSpec, SizeSpec, parse_dimension_spec, parse_size_spec};
pub use types::{SizeConstraints, TaffyLayoutOutput, TaffyLayoutResult};

struct PooledTaffy {
    tree: TaffyTree<()>,
    child_nodes: Vec<NodeId>,
}

impl PooledTaffy {
    fn new() -> Self {
        Self {
            tree: TaffyTree::new(),
            child_nodes: Vec::new(),
        }
    }
}

thread_local! {
    static TAFFY_POOL: std::cell::RefCell<PooledTaffy> =
        std::cell::RefCell::new(PooledTaffy::new());
}

/// Borrow a cleared thread-local `TaffyTree` and node scratch vector, resetting
/// rounding for this layout pass so cached trees never leak state across calls.
pub(super) fn with_pooled_taffy<R>(
    rounding: bool,
    f: impl FnOnce(&mut TaffyTree<()>, &mut Vec<NodeId>) -> R,
) -> R {
    let run = |pool: &mut PooledTaffy| {
        pool.tree.clear();
        pool.child_nodes.clear();
        if rounding {
            pool.tree.enable_rounding();
        } else {
            pool.tree.disable_rounding();
        }
        let result = f(&mut pool.tree, &mut pool.child_nodes);
        pool.tree.clear();
        pool.child_nodes.clear();
        result
    };

    TAFFY_POOL.with(|cell| {
        if let Ok(mut pool) = cell.try_borrow_mut() {
            run(&mut pool)
        } else {
            let mut fallback = PooledTaffy::new();
            run(&mut fallback)
        }
    })
}
