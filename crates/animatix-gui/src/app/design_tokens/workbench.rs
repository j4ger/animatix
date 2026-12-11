//! Native workbench colors layered over the shared Editorial theme.

use eparts::{AppThemeChoice, Theme};

pub(crate) fn theme(choice: AppThemeChoice, system_is_dark: Option<bool>) -> Theme {
    let dark = choice.is_dark(system_is_dark);
    let mut theme = super::editor_theme::default_theme(dark);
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
    primary.normal.fg = palette.text.on_accent;
    primary.hover.fg = palette.text.on_accent;
    primary.active.fg = palette.text.on_accent;
    primary.selected.fg = palette.text.on_accent;

    // Keep selected ghost actions legible on the panel.
    let ghost = &mut theme.components.button.ghost;
    ghost.active.fg = palette.text.primary;
    ghost.selected.fg = palette.text.primary;
    theme
}
