//! Compact icon-only trigger for an egui menu popup.
//!
//! The trigger keeps the square eparts button treatment while the menu uses
//! egui's native popup state and keyboard behavior. The caller supplies the
//! localized label once; it is used for the tooltip, accessibility tree, and
//! widget fixture output.
//!
//! ```ignore
//! eparts::icon_menu(ui, egui_phosphor::regular::DOTS_THREE, "More", |ui| {
//!     if ui.button("Settings").clicked() {
//!         ui.close();
//!     }
//! });
//! ```

use egui::{Response, Ui};

use crate::widget::button::Button;

/// Show an icon-only menu trigger and its native egui menu popup.
///
/// `label` is caller-supplied so applications can localize the trigger's
/// tooltip and accessibility name. The returned response is the trigger's
/// response; menu items are handled in `contents`.
pub fn icon_menu<R>(
    ui: &mut Ui,
    icon: &'static str,
    label: &str,
    contents: impl FnOnce(&mut Ui) -> R,
) -> Response {
    let response = ui.add(Button::icon(icon).with_tooltip(label.to_owned()));
    egui::Popup::menu(&response).accessible_name(label).show(contents);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click_output(render: impl Fn(&mut Ui) -> Response) -> egui::FullOutput {
        let context = egui::Context::default();
        let mut center = egui::Pos2::ZERO;
        let _ = crate::run_ui(&context, egui::RawInput::default(), |ui| {
            center = render(ui).rect.center();
        });
        let input = |pressed| egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton {
                    pos: center,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = crate::run_ui(&context, input(true), |ui| {
            render(ui);
        });
        crate::run_ui(&context, input(false), |ui| {
            render(ui);
        })
    }

    #[test]
    fn icon_menu_click_reports_localized_accessible_name() {
        let output = click_output(|ui| {
            icon_menu(ui, egui_phosphor::regular::SQUARES_FOUR, "Workspace layout", |ui| {
                ui.label("Review");
            })
        });
        assert!(output.platform_output.events.iter().any(|event| matches!(
            event,
            egui::output::OutputEvent::Clicked(info)
                if info.label.as_deref() == Some("Workspace layout")
        )));
    }

    #[test]
    fn icon_button_click_reports_its_tooltip_instead_of_its_glyph() {
        let label = "Set loop to visible interval · preview only";
        let output = click_output(|ui| {
            ui.add(Button::icon(egui_phosphor::regular::REPEAT).with_tooltip(label))
        });
        assert!(output.platform_output.events.iter().any(|event| matches!(
            event,
            egui::output::OutputEvent::Clicked(info) if info.label.as_deref() == Some(label)
        )));
    }

    #[test]
    fn disabled_icon_button_does_not_emit_clicks() {
        let output = click_output(|ui| {
            ui.add_enabled(
                false,
                Button::icon(egui_phosphor::regular::X).with_tooltip("Clear review loop"),
            )
        });
        assert!(
            !output
                .platform_output
                .events
                .iter()
                .any(|event| matches!(event, egui::output::OutputEvent::Clicked(_)))
        );
    }
}
