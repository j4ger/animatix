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

// Temporary re-exports kept until Wave 5B deletes `modifier_runtime/`;
// internal callers import directly from `crate::timeline::modifiers`.
#[allow(unused_imports)]
pub(crate) use crate::timeline::modifiers::geometry::{
    FrameGeometry, GeometryLookup, ModifierGeometry, load_env,
};
#[allow(unused_imports)]
pub(crate) use crate::timeline::modifiers::overrides::hot_property_ids;
pub use crate::timeline::modifiers::overrides::{ModifierOverrides, NodeOverrides};
