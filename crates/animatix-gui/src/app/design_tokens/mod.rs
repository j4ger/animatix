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

    sync_components_with_palette(&mut theme, &palette);

    // Recess the switcher track and elevate active tabs cleanly on both palettes.
    let tabs = &mut theme.components.tab;
    tabs.inactive.bg = palette.surface.base;
    tabs.inactive.fg = palette.text.muted;
    tabs.active.bg = palette.surface.widget;
    tabs.active.indicator = palette.accent.primary;
    tabs.active.fg = palette.text.primary;
    tabs.hover.bg = palette.surface.hover;

    // Keep selected ghost actions legible on the panel.
    let ghost = &mut theme.components.button.ghost;
    ghost.active.fg = palette.text.primary;
    ghost.selected.fg = palette.text.primary;
    theme
}

/// Rebind eparts component slots to the overridden Editorial palette so no
/// widget retains the default Amber accent or stale focus/selection colors.
fn sync_components_with_palette(
    theme: &mut eparts::Theme,
    palette: &eparts::tokens::theme::Palette,
) {
    let transparent = egui::Color32::TRANSPARENT;
    let focus_slot = eparts::tokens::theme::Slot {
        bg: transparent,
        fg: transparent,
        border: palette.border.focus,
    };

    let primary = &mut theme.components.button.primary;
    primary.normal.bg = palette.accent.primary;
    primary.normal.fg = palette.text.on_accent;
    primary.normal.border = palette.accent.primary;
    primary.hover.bg = palette.accent.primary_hover;
    primary.hover.fg = palette.text.on_accent;
    primary.hover.border = palette.accent.primary_hover;
    primary.active.bg = palette.accent.primary_active;
    primary.active.fg = palette.text.on_accent;
    primary.active.border = palette.accent.primary_active;
    primary.selected.bg = palette.accent.primary_active;
    primary.selected.fg = palette.text.on_accent;
    primary.selected.border = palette.accent.primary_active;
    primary.disabled.bg = palette.surface.widget;
    primary.disabled.fg = palette.text.disabled;
    primary.disabled.border = palette.surface.widget;
    primary.focus = focus_slot;

    let secondary = &mut theme.components.button.secondary;
    secondary.normal.bg = palette.surface.widget;
    secondary.normal.fg = palette.text.primary;
    secondary.normal.border = palette.border.default;
    secondary.hover.bg = palette.surface.hover;
    secondary.hover.fg = palette.text.primary;
    secondary.hover.border = palette.accent.primary;
    secondary.active.bg = palette.surface.active;
    secondary.active.fg = palette.text.primary;
    secondary.active.border = palette.accent.primary;
    secondary.selected.bg = palette.surface.active;
    secondary.selected.fg = palette.text.primary;
    secondary.selected.border = palette.accent.primary;
    secondary.disabled.bg = palette.surface.widget;
    secondary.disabled.fg = palette.text.disabled;
    secondary.disabled.border = palette.border.default;
    secondary.focus = focus_slot;

    let ghost = &mut theme.components.button.ghost;
    ghost.normal.fg = palette.text.secondary;
    ghost.hover.bg = palette.surface.hover;
    ghost.hover.fg = palette.text.primary;
    ghost.active.bg = palette.surface.active;
    ghost.active.fg = palette.accent.primary;
    ghost.selected.bg = palette.surface.active;
    ghost.selected.fg = palette.accent.primary;
    ghost.selected.border = palette.accent.primary;
    ghost.disabled.fg = palette.text.disabled;
    ghost.focus = focus_slot;

    let icon = &mut theme.components.button.icon;
    icon.normal.fg = palette.text.secondary;
    icon.hover.bg = palette.surface.hover;
    icon.hover.fg = palette.text.primary;
    icon.hover.border = palette.accent.primary;
    icon.active.bg = palette.surface.active;
    icon.active.fg = palette.text.primary;
    icon.active.border = palette.accent.primary;
    icon.selected.bg = palette.surface.active;
    icon.selected.fg = palette.text.primary;
    icon.selected.border = palette.accent.primary;
    icon.disabled.fg = palette.text.disabled;
    icon.focus = focus_slot;

    theme.components.button.danger.focus = focus_slot;

    let list = &mut theme.components.list;
    list.even.bg = palette.surface.surface;
    list.even.fg = palette.text.primary;
    list.odd.bg = palette.surface.widget;
    list.odd.fg = palette.text.primary;
    list.selected.bg = palette.accent.selection;
    list.selected.fg = palette.text.primary;
    list.hover.bg = palette.surface.hover;
    list.hover.fg = palette.text.primary;

    let input = &mut theme.components.input;
    input.normal.bg = palette.surface.widget;
    input.normal.fg = palette.text.primary;
    input.normal.border = palette.border.default;
    input.hover.bg = palette.surface.widget;
    input.hover.fg = palette.text.primary;
    input.hover.border = palette.border.strong;
    input.focus.bg = palette.surface.widget;
    input.focus.fg = palette.text.primary;
    input.focus.border = palette.border.focus;
    input.invalid.bg = palette.surface.widget;
    input.invalid.fg = palette.text.primary;
    input.invalid.border = palette.status.error;
    input.disabled.bg = palette.surface.widget;
    input.disabled.fg = palette.text.disabled;
    input.disabled.border = palette.border.default;

    theme.components.scrollbar.thumb = palette.border.strong;
    theme.components.scrollbar.thumb_hover = palette.text.muted;

    let toggle = &mut theme.components.toggle;
    toggle.checked.bg = palette.accent.primary;
    toggle.checked.fg = palette.text.on_accent;
    toggle.checked.border = palette.accent.primary;
    toggle.unchecked.bg = palette.surface.widget;
    toggle.unchecked.fg = palette.text.on_accent;
    toggle.unchecked.border = palette.border.default;
    toggle.hover.bg = palette.surface.hover;
    toggle.hover.fg = palette.text.on_accent;
    toggle.hover.border = palette.accent.primary;
    toggle.disabled.bg = palette.surface.widget;
    toggle.disabled.fg = palette.text.disabled;
    toggle.disabled.border = palette.border.default;
    toggle.thumb = palette.text.on_accent;
    toggle.mark = palette.text.on_accent;

    let progress = &mut theme.components.progress;
    progress.track = palette.surface.widget;
    progress.fill = palette.accent.primary;
    progress.label = palette.text.primary;
    progress.label_on_fill = palette.text.on_accent;

    theme.components.badge.fg = palette.accent.primary;
    theme.components.tag.normal.bg = palette.surface.widget;
    theme.components.tag.normal.fg = palette.text.primary;
    theme.components.tag.normal.border = palette.border.default;
    theme.components.tag.hover.bg = palette.surface.hover;
    theme.components.tag.hover.fg = palette.text.primary;
    theme.components.tag.hover.border = palette.accent.primary;

    theme.components.skeleton.base = palette.surface.widget;
    theme.components.skeleton.shimmer = palette.accent.primary;

    theme.components.easing_curve.bg = palette.surface.base;
    theme.components.easing_curve.curve = palette.accent.primary;
    theme.components.easing_curve.handle = palette.accent.primary;
    theme.components.easing_curve.handle_active = palette.status.warning;

    theme.components.alert.info.bg = palette.accent.faint;
    theme.components.alert.info.accent = palette.status.info;
    theme.components.alert.info.fg = palette.text.primary;
    theme.components.toast.info.accent = palette.accent.primary;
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
            assert_eq!(theme.components.toggle.checked.bg, theme.palette.accent.primary);
            assert_eq!(theme.components.toggle.hover.border, theme.palette.accent.primary);
            assert_eq!(theme.components.input.focus.border, theme.palette.border.focus);
            assert_eq!(theme.components.list.selected.bg, theme.palette.accent.selection);
            assert_eq!(theme.components.button.ghost.selected.border, theme.palette.accent.primary);
            assert_eq!(theme.components.tab.active.indicator, theme.palette.accent.primary);
            assert_eq!(theme.components.scrollbar.thumb, theme.palette.border.strong);
        }
    }
}
