//! Actor building logic: processes actor declarations, generates VelloPaths,
//! inserts keyframes, and dispatches primitive builds.

use super::*;

mod decl;
pub(super) use decl::{bind_mask_clips, bind_space_sources};
mod extensions;
mod helpers;
pub(in crate::timeline::build) use helpers::ActorKeyframeValues;
mod prepare;

/// Return the `std/*` module path for a known standard-library `pub component`,
/// so `UnknownActorType` can point directly to the missing `import`.
pub(super) fn stdlib_module_for_component(ty: &str) -> Option<&'static str> {
    match ty {
        "Node" | "Edge" | "Badge" | "CalloutCard" | "PlanarArrow3D" => Some("std/diagram"),
        "Atmosphere" | "GlassPanel" | "Backdrop" | "FlowStream" => Some("std/fx"),
        "Frame" | "Split" | "Focus" | "GridStage" | "AdaptiveFlow" | "Overlay" => {
            Some("std/layout")
        },
        "CodeFrame" | "FormulaCard" | "SubtitleBar" | "BrowserFrame" | "TerminalFrame"
        | "WindowFrame" | "SpotlightBox" => Some("std/media"),
        _ => None,
    }
}

pub(super) fn unknown_actor_type_message(ty: &str) -> String {
    if let Some(module) = stdlib_module_for_component(ty) {
        format!(
            "Unknown actor type '{ty}' (add `import \"{module}\"` to use standard component `{ty}`)"
        )
    } else {
        format!("Unknown actor type '{ty}'")
    }
}
