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
    let popup_id = ui.scope_id().with(("icon_menu_popup", icon, label));
    let popup_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let button = if popup_open {
        Button::icon(icon)
    } else {
        Button::icon(icon).with_tooltip(label.to_owned())
    };
    let response = ui.add(button);
    if popup_open {
        let accessible_label = label.to_owned();
        let enabled = response.enabled();
        response.widget_info(move || {
            egui::WidgetInfo::labeled(egui::Role::Button, enabled, accessible_label.clone())
        });
    }
    egui::Popup::menu(&response).id(popup_id).accessible_name(label).show(contents);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_text_shape(output: &egui::FullOutput, needle: &str) -> bool {
        output.shapes.iter().any(|shape| match &shape.shape {
            egui::Shape::Text(text) => text.galley.job.text == needle,
            _ => false,
        })
    }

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

    #[test]
    fn icon_menu_suppresses_trigger_tooltip_while_popup_is_open() {
        let context = egui::Context::default();
        let label = "Workspace layout";
        let menu_item = "Review";
        let render = |ui: &mut Ui| {
            icon_menu(ui, egui_phosphor::regular::SQUARES_FOUR, label, |ui| {
                ui.label(menu_item);
            })
        };

        let screen_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 200.0));
        let mut center = egui::Pos2::ZERO;
        let _ = crate::run_ui(
            &context,
            egui::RawInput {
                screen_rect: Some(screen_rect),
                time: Some(0.0),
                ..Default::default()
            },
            |ui| {
                center = render(ui).rect.center();
            },
        );

        let hover_at = |time: f64| egui::RawInput {
            screen_rect: Some(screen_rect),
            time: Some(time),
            events: vec![egui::Event::PointerMoved(center)],
            ..Default::default()
        };

        // Hover past the 400ms delay while closed: tooltip is shown (two frames
        // past the delay so egui's Area finishes its initial sizing pass).
        let _ = crate::run_ui(&context, hover_at(0.1), |ui| {
            render(ui);
        });
        let _ = crate::run_ui(&context, hover_at(0.6), |ui| {
            render(ui);
        });
        let closed_hover = crate::run_ui(&context, hover_at(0.65), |ui| {
            render(ui);
        });
        assert!(has_text_shape(&closed_hover, label), "tooltip should appear while closed");

        // Click the trigger to open the popup.
        let pointer_at = |time: f64, pressed: bool| egui::RawInput {
            screen_rect: Some(screen_rect),
            time: Some(time),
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
        let _ = crate::run_ui(&context, pointer_at(0.7, true), |ui| {
            render(ui);
        });
        let _ = crate::run_ui(&context, pointer_at(0.75, false), |ui| {
            render(ui);
        });

        // Hovering the trigger while the popup is open must not paint the tooltip.
        let open_hover_immediate = crate::run_ui(&context, hover_at(0.8), |ui| {
            render(ui);
        });
        assert!(has_text_shape(&open_hover_immediate, menu_item), "menu popup should be open");
        assert!(
            !has_text_shape(&open_hover_immediate, label),
            "trigger tooltip must not render while menu is open"
        );

        let open_hover_delayed = crate::run_ui(&context, hover_at(1.4), |ui| {
            render(ui);
        });
        assert!(has_text_shape(&open_hover_delayed, menu_item), "menu popup should stay open");
        assert!(
            !has_text_shape(&open_hover_delayed, label),
            "trigger tooltip must stay suppressed past delay while menu is open"
        );
    }
}
