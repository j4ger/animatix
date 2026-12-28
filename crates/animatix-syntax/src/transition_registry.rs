//! Registry-driven transition definitions.
//!
//! New transitions are added here; parser, renderer, and GUI auto-generate from
//! this single source of truth.

/// Metadata for a single transition type.
pub struct TransitionDef {
    /// Machine-readable identifier used in source text (e.g. `"fade"`).
    pub id: &'static str,
    /// Human-readable name shown in the GUI inspector.
    pub display_name: &'static str,
    /// Default duration in milliseconds when no explicit duration is given.
    pub default_duration_ms: u64,
    /// Shader dispatch case index (must match the switch arms in transition.wgsl).
    pub shader_case: u32,
    /// True when the transition composites both scenes simultaneously across the full frame.
    pub full_frame_blend: bool,
}

/// Global registry of all supported transitions.
pub static REGISTRY: &[TransitionDef] = &[
    TransitionDef {
        id: "cut",
        display_name: "Cut",
        default_duration_ms: 0,
        shader_case: 0,
        full_frame_blend: false,
    },
    TransitionDef {
        id: "fade",
        display_name: "Fade",
        default_duration_ms: 300,
        shader_case: 1,
        full_frame_blend: true,
    },
    TransitionDef {
        id: "wipe_left",
        display_name: "Wipe Left",
        default_duration_ms: 300,
        shader_case: 2,
        full_frame_blend: false,
    },
    TransitionDef {
        id: "wipe_right",
        display_name: "Wipe Right",
        default_duration_ms: 300,
        shader_case: 3,
        full_frame_blend: false,
    },
    TransitionDef {
        id: "wipe_up",
        display_name: "Wipe Up",
        default_duration_ms: 300,
        shader_case: 4,
        full_frame_blend: false,
    },
    TransitionDef {
        id: "wipe_down",
        display_name: "Wipe Down",
        default_duration_ms: 300,
        shader_case: 5,
        full_frame_blend: false,
    },
    TransitionDef {
        id: "push_left",
        display_name: "Push Left",
        default_duration_ms: 300,
        shader_case: 6,
        full_frame_blend: false,
    },
    TransitionDef {
        id: "push_right",
        display_name: "Push Right",
        default_duration_ms: 300,
        shader_case: 7,
        full_frame_blend: false,
    },
    TransitionDef {
        id: "push_up",
        display_name: "Push Up",
        default_duration_ms: 300,
        shader_case: 8,
        full_frame_blend: false,
    },
    TransitionDef {
        id: "push_down",
        display_name: "Push Down",
        default_duration_ms: 300,
        shader_case: 9,
        full_frame_blend: false,
    },
    TransitionDef {
        id: "iris",
        display_name: "Iris",
        default_duration_ms: 600,
        shader_case: 10,
        full_frame_blend: false,
    },
    TransitionDef {
        id: "clock_wipe",
        display_name: "Clock Wipe",
        default_duration_ms: 600,
        shader_case: 11,
        full_frame_blend: false,
    },
    TransitionDef {
        id: "zoom_through",
        display_name: "Zoom Through",
        default_duration_ms: 700,
        shader_case: 12,
        full_frame_blend: true,
    },
    TransitionDef {
        id: "dip",
        display_name: "Dip",
        default_duration_ms: 600,
        shader_case: 13,
        full_frame_blend: false,
    },
];

/// Look up a transition definition by its ID.
pub fn find(id: &str) -> Option<&'static TransitionDef> {
    REGISTRY.iter().find(|def| def.id == id)
}

/// Get the shader case for a transition ID, or `None` if unknown.
pub fn shader_case(id: &str) -> Option<u32> {
    find(id).map(|d| d.shader_case)
}

/// Get the display name for a transition ID, or `None` if unknown.
pub fn display_name(id: &str) -> Option<&'static str> {
    find(id).map(|d| d.display_name)
}

/// Returns `true` for transitions that composite both scenes across the full frame simultaneously.
pub fn is_full_frame_blend(id: &str) -> bool {
    find(id).is_some_and(|d| d.full_frame_blend)
}

/// All registered transition IDs, derived from [`REGISTRY`].
pub fn all_ids() -> &'static [&'static str] {
    static IDS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    IDS.get_or_init(|| REGISTRY.iter().map(|def| def.id).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_push_transitions_in_registry() {
        for name in ["push_left", "push_right", "push_up", "push_down"] {
            let def = find(name);
            assert!(def.is_some(), "Expected transition '{name}' to be recognized");
        }
    }

    #[test]
    fn test_iris_clock_wipe_and_zoom_through_transitions_in_registry() {
        for (name, shader_case) in [("iris", 10), ("clock_wipe", 11), ("zoom_through", 12)] {
            let def = find(name)
                .unwrap_or_else(|| panic!("Expected transition '{name}' to be recognized"));
            assert_eq!(def.shader_case, shader_case, "'{name}' must use its own shader arm");
            assert!(
                (500..=700).contains(&def.default_duration_ms),
                "'{name}' default duration should be in the 500-700ms band, got {}",
                def.default_duration_ms
            );
            assert!(!def.display_name.is_empty(), "'{name}' needs a display name");
            assert!(all_ids().contains(&name), "'{name}' must be part of the generated id list");
        }

        let dip = find("dip").expect("Expected transition 'dip' to be recognized");
        assert_eq!(dip.shader_case, 13);
        assert_eq!(dip.default_duration_ms, 600);
        assert!(all_ids().contains(&"dip"));

        // FLIP is a `shared_id` overlay, not a transition id.
        assert!(find("flip").is_none(), "FLIP must not be registered as a `play` transition");
    }
}
