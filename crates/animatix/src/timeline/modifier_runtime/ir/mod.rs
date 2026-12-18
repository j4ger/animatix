mod cache;
mod display;
mod eval;
#[allow(unused_imports)]
pub(crate) use eval::builtin_name;
mod exec;
pub use cache::ModifierIrCache;
mod lower;
pub mod opt;
mod types;

// display module provides `impl Display for` IR types; re-export is not needed
// because the trait implementations are used via `.to_string()` calls.
pub(crate) use eval::*;
pub use exec::*;
pub use lower::*;
pub use opt::{OptStats, optimize_expr, optimize_program};
pub use types::*;

// Temporary re-exports from `timeline::modifiers::overrides` until Phase 4 cleanup.
#[allow(unused_imports)]
pub(crate) use crate::timeline::modifiers::overrides::{
    EntityOverrides, FrameOverrides, FrameOverridesRef, OverrideSink, hot_property_ids,
    property_name_by_id, resolve_property_id,
};
pub use crate::timeline::modifiers::overrides::{ModifierOverrides, NodeOverrides};
