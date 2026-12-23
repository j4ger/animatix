//! Host-application setup for the eparts token system.
//!
//! An eparts widget only needs the values stored in egui's immediate-mode
//! memory, but a host application also needs stock egui controls to use the
//! same theme and density. [`HostSetup`] is the one small bridge between
//! those two worlds: it updates the token accessors and the generic egui
//! style while leaving unrelated host style fields intact.

use egui::{Context, Margin, Vec2};

use super::motion::{MotionPreference, PANEL, resolve_duration, set_motion_preference};
use super::spatial::{Density, Spatial, set_density};
use super::theme::{Theme, set_theme};

/// The generic eparts state a host egui application should apply together.
///
/// Hosts may layer application-specific visuals on top of the resulting
/// style. [`HostSetup::apply`] only changes the generic eparts-owned spacing,
/// visuals, and animation duration; all other style fields remain as the host
/// configured them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HostSetup {
    /// Fully resolved runtime theme, including any JSON/theme-registry edits.
    pub theme: Theme,
    /// Whether the resolved theme is dark. This selects egui's stock baseline
    /// before the theme palette is applied.
    pub dark: bool,
    /// Current density preference.
    pub density: Density,
    /// Current reduced-motion preference.
    pub motion: MotionPreference,
}

impl HostSetup {
    /// Build a host setup from the resolved theme and user preferences.
    pub fn new(theme: Theme, dark: bool, density: Density, motion: MotionPreference) -> Self {
        Self {
            theme,
            dark,
            density,
            motion,
        }
    }

    /// Apply tokens and generic stock-egui style fields to `ctx`.
    pub fn apply(self, ctx: &Context) {
        set_theme(ctx, self.theme);
        set_density(ctx, self.density);
        set_motion_preference(ctx, self.motion);

        let spatial = Spatial::for_density(self.density);
        let mut style = (*ctx.global_style()).clone();
        style.spacing.item_spacing = Vec2::new(spatial.space_2, spatial.space_2);
        style.spacing.button_padding = Vec2::new(spatial.space_4, spatial.space_2);
        style.spacing.window_margin = Margin::same(spatial.space_4 as i8);
        style.spacing.indent = spatial.component.icon_slot_width;
        style.spacing.scroll.foreground_color = false;
        style.visuals = self.theme.to_visuals(self.dark);
        style.animation_time = resolve_duration(self.motion, PANEL);
        ctx.set_global_style(style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_setup_is_installed_before_the_first_ui_pass() {
        let ctx = Context::default();
        let setup =
            HostSetup::new(Theme::dark(), true, Density::Compact, MotionPreference::Reduced);

        setup.apply(&ctx);

        assert_eq!(super::super::spatial::density_from_ctx(&ctx), Density::Compact);
        assert_eq!(
            super::super::motion::motion_preference_from_ctx(&ctx),
            MotionPreference::Reduced
        );
        let style = ctx.global_style();
        assert_eq!(style.spacing.item_spacing.x, Density::Compact.scale(4.0));
        assert_eq!(style.spacing.button_padding.x, Density::Compact.scale(8.0));
        assert_eq!(style.spacing.window_margin.left, Density::Compact.scale(8.0) as i8);
        assert_eq!(style.animation_time, 0.0);
        assert!(!style.spacing.scroll.foreground_color);
        assert_eq!(ctx.global_style().visuals.panel_fill, Theme::dark().palette.surface.panel);
    }

    #[test]
    fn setup_preserves_unrelated_host_style_fields() {
        let ctx = Context::default();
        let mut style = (*ctx.global_style()).clone();
        style.spacing.interact_size.x = 123.0;
        style.interaction.selectable_labels = true;
        ctx.set_global_style(style);

        HostSetup::new(Theme::light(), false, Density::Default, MotionPreference::Full).apply(&ctx);

        let style = ctx.global_style();
        assert_eq!(style.spacing.interact_size.x, 123.0);
        assert!(style.interaction.selectable_labels);
    }
}
