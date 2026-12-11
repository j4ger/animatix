//! Studio-specific semantic/spatial roles plus eparts tokens at their
//! existing `crate::app::design_tokens::…` paths.
//!
//! ## Import convention
//!
//! UI code imports from the semantic/spatial/typography submodules directly:
//!
//! ```ignore
//! use crate::app::design_tokens::semantic::{accent, surface, text};
//! use crate::app::design_tokens::spatial;
//! use crate::app::design_tokens::typography::TextRole;
//! ```

// Shared eparts tokens

/// Raw palette — re-exported from `eparts::tokens::primitive`.
/// Also provides the `p::*` alias used by semantic.rs app-specific submodules.
pub use eparts::tokens::primitive;
pub use eparts::tokens::{motion, typography, util};
pub(crate) mod editor_theme;
pub mod semantic;
pub mod spatial;
pub(crate) mod workbench;

pub use util::{lerp_color, multiply_alpha};
