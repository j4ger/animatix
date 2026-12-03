use super::egui;
use crate::app::stores::ui_store::ViewStore;

pub(super) fn workbench_setup(
    view: &ViewStore,
    system_is_dark: Option<bool>,
    #[cfg(feature = "theme-json")] registry: Option<&eparts::ThemeRegistry>,
) -> eparts::HostSetup {
    let dark = view.app_theme.is_dark(system_is_dark);
    let builtin = || crate::app::design_tokens::workbench::theme(view.app_theme, system_is_dark);
    #[cfg(feature = "theme-json")]
    let theme = registry
        .zip(view.theme_name.as_deref())
        .and_then(|(registry, name)| registry.resolved(name))
        .map(|theme| {
            if dark {
                theme.dark_theme()
            } else {
                theme.light_theme()
            }
        })
        .unwrap_or_else(builtin);
    #[cfg(not(feature = "theme-json"))]
    let theme = builtin();
    let motion = if view.reduce_motion {
        eparts::MotionPreference::Reduced
    } else {
        eparts::MotionPreference::Full
    };
    eparts::HostSetup::new(theme, dark, view.density, motion)
}

pub(super) fn install_theme(ctx: &egui::Context, setup: eparts::HostSetup) {
    // Keep generic eparts state and stock egui style in one path. The helper
    // preserves unrelated host style fields; the fields below are
    // Studio-specific chrome layered on top of that generic setup.
    setup.apply(ctx);
    let theme = setup.theme;

    let mut style = (*ctx.global_style()).clone();

    // Studio-specific geometry and visuals.
    use eparts::tokens::spatial::{RADIUS_M, RADIUS_XL};
    style.visuals.window_corner_radius = egui::CornerRadius::same(RADIUS_XL as u8);
    style.visuals.menu_corner_radius = egui::CornerRadius::same(RADIUS_M as u8);
    style.visuals.popup_shadow = theme.elevation_raised();
    style.visuals.window_shadow = theme.elevation_overlay();
    style.visuals.window_stroke = egui::Stroke::new(1.0, theme.palette.border.subtle);
    style.visuals.hyperlink_color = theme.palette.accent.primary;

    // Disable selectable labels globally (we handle selection manually)
    style.interaction.selectable_labels = false;

    ctx.set_global_style(style);
}

#[cfg(feature = "theme-json")]
pub(super) fn load_json_themes(
    view: &mut ViewStore,
    ctx: &egui::Context,
) -> (Option<eparts::ThemeRegistry>, Option<eparts::ThemeRegistryWatcher>) {
    view.theme_names.clear();
    view.theme_error = None;
    let Some(dir) = view.theme_dir.as_deref() else {
        return (None, None);
    };

    let registry = match eparts::ThemeRegistry::from_directory(dir) {
        Ok(registry) => {
            view.theme_names = registry.names();
            Some(registry)
        },
        Err(error) => {
            view.theme_error = Some(error.to_string());
            None
        },
    };
    let ctx = ctx.clone();
    let watcher = match eparts::ThemeRegistryWatcher::with_change_callback(dir, move || {
        ctx.request_repaint()
    }) {
        Ok(watcher) => Some(watcher),
        Err(error) => {
            view.theme_error.get_or_insert(error);
            None
        },
    };
    (registry, watcher)
}

#[cfg(all(test, feature = "theme-json"))]
mod tests {
    use super::*;

    #[test]
    fn workbench_setup_resolves_persisted_preferences_and_falls_back_without_a_json_selection() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("custom.json"),
            r##"{"name":"Custom", "light":{"surface":{"base":"#102030"}}}"##,
        )
        .unwrap();
        let mut view = crate::app::stores::UiStore::new(egui_tiles::Tree::empty(egui::Id::unique(
            "style_test",
        )))
        .view;
        view.theme_dir = Some(dir.path().to_owned());
        view.theme_name = Some("custom".to_owned());
        view.density = eparts::Density::Compact;
        view.reduce_motion = true;
        let (registry, _) = load_json_themes(&mut view, &egui::Context::default());
        let registry = registry.unwrap();
        assert_eq!(view.theme_names, ["custom"]);

        let setup = workbench_setup(&view, Some(false), Some(&registry));
        assert_eq!(setup.theme.palette.surface.base, egui::Color32::from_rgb(16, 32, 48));
        assert_eq!(setup.density, eparts::Density::Compact);
        assert_eq!(setup.motion, eparts::MotionPreference::Reduced);

        view.theme_name = None;
        let setup = workbench_setup(&view, Some(false), Some(&registry));
        assert_eq!(
            setup.theme,
            crate::app::design_tokens::workbench::theme(view.app_theme, Some(false))
        );
    }
}
