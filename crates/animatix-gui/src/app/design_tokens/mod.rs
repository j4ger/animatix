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

pub use util::{lerp_color, multiply_alpha};

/// Native workbench colors layered over the shared Editorial theme.
pub(crate) fn workbench_theme(
    choice: eparts::AppThemeChoice,
    system_is_dark: Option<bool>,
) -> eparts::Theme {
    let dark = choice.is_dark(system_is_dark);
    let mut theme = editor_theme::default_theme(dark);
    let palette = theme.palette;

    // Recess the switcher track and elevate active tabs cleanly on both palettes.
    let tabs = &mut theme.components.tab;
    tabs.inactive.bg = palette.surface.base;
    tabs.inactive.fg = palette.text.muted;
    tabs.active.bg = palette.surface.widget;
    tabs.active.indicator = palette.accent.primary;
    tabs.active.fg = palette.text.primary;
    tabs.hover.bg = palette.surface.hover;

    let primary = &mut theme.components.button.primary;
    primary.normal.bg = palette.accent.primary;
    primary.normal.fg = palette.text.on_accent;
    primary.hover.bg = palette.accent.primary_hover;
    primary.hover.fg = palette.text.on_accent;
    primary.active.bg = palette.accent.primary_active;
    primary.active.fg = palette.text.on_accent;
    primary.selected.bg = palette.accent.primary_active;
    primary.selected.fg = palette.text.on_accent;

    // Keep selected ghost actions legible on the panel.
    let ghost = &mut theme.components.button.ghost;
    ghost.active.fg = palette.text.primary;
    ghost.selected.fg = palette.text.primary;
    theme
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workbench_theme_syncs_primary_button_bg_and_fg_with_accent() {
        for dark in [true, false] {
            let theme = workbench_theme(eparts::AppThemeChoice::Auto, Some(dark));
            let primary = theme.components.button.primary;
            assert_eq!(primary.normal.bg, theme.palette.accent.primary);
            assert_eq!(primary.hover.bg, theme.palette.accent.primary_hover);
            assert_eq!(primary.active.bg, theme.palette.accent.primary_active);
            assert_eq!(primary.normal.fg, theme.palette.text.on_accent);
        }
    }
}
