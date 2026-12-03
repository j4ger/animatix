// A tiny external-style consumer for the public `eparts` API.
//
// This is deliberately egui-only: it does not create a window or depend on
// `eframe`. `main` renders one frame into an egui context, while the test
// below runs the same frame as a headless smoke check.

use std::time::Instant;

use egui::{Id, Rect, Ui};
use eparts::tokens::spatial::Density;
use eparts::tokens::typography::register_font_families;
use eparts::widget::dialog::{self, DialogSpec};
use eparts::widget::form::FormRow;
use eparts::widget::layout::card;
use eparts::widget::popover::Popover;
use eparts::widget::toast::{Toast, ToastQueue};
use eparts::widget::tooltip::text_tooltip;
use eparts::widget::{Select, TextField};
use eparts::{
    Button, HostSetup, MotionPreference, ResultList, ResultListItem, ResultListState, Size, Theme,
    icon_menu,
};

#[derive(Debug)]
struct ConsumerState {
    text: String,
    selected: Option<usize>,
    last_activation: Option<usize>,
    results: ResultListState,
    dialog_open: bool,
    dialog_visible: bool,
    toasts: ToastQueue,
}

impl Default for ConsumerState {
    fn default() -> Self {
        let mut toasts = ToastQueue::default();
        toasts.push(Toast::info("Consumer smoke is ready"));
        Self {
            text: "egui consumer".to_owned(),
            selected: Some(1),
            last_activation: None,
            results: ResultListState::default(),
            dialog_open: false,
            dialog_visible: false,
            toasts,
        }
    }
}

/// Render the first-round integration surface using only public eparts APIs.
fn show_consumer(ui: &mut Ui, state: &mut ConsumerState) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let apply = ui.add(Button::primary("Apply").with_size(Size::Sm));
            text_tooltip(ui, Id::unique("consumer_apply_tip"), &apply, "Apply changes");
            ui.add(Button::ghost("Preview"));
            TextField::new(&mut state.text)
                .placeholder("Type something…")
                .cleanable(true)
                .desired_width(180.0)
                .show(ui);
        });

        FormRow::new("Name")
            .description("The caller owns this value.")
            .label_width(84.0)
            .separator(true)
            .show(ui, |ui| {
                ui.label("Example user");
            });
        FormRow::new("Status").trailing().show(ui, |ui| {
            TextField::new(&mut state.text)
                .placeholder("Ready")
                .desired_width(180.0)
                .show(ui);
        });
    });

    card(ui, |ui| {
        let options = ["Red", "Green", "Blue"];
        let option_tooltip = |_: &Ui, index: usize| -> String { format!("Colour option {index}") };
        let last_activation = &mut state.last_activation;
        let mut on_select = |index: usize| {
            *last_activation = Some(index);
        };
        ui.add(
            Select::new("consumer_select", &mut state.selected, &options)
                .with_width(180.0)
                .placeholder("Pick a colour")
                .searchable(true)
                .search_placeholder("Filter colours…")
                .clearable(true)
                .clear_label("Clear colour")
                .with_option_tooltip(&option_tooltip)
                .on_select(&mut on_select),
        );
        let _ = ResultList::new("consumer_results", &mut state.results, options.len())
            .with_max_height(48.0)
            .show(ui, |index| ResultListItem::new(options[index]).with_detail("Colour"));
    });

    card(ui, |ui| {
        icon_menu(ui, "⋮", "Actions", |ui| {
            let _ = ui.button("Duplicate");
            let _ = ui.button("Delete");
        });
        let trigger = ui.add(Button::secondary("Open popover"));
        Popover::new("consumer_popover")
            .below()
            .with_arrow(true)
            .show(ui, &trigger, |ui| {
                ui.label("Anchored content");
            });
    });

    state.toasts.show(ui, Instant::now());

    if state.dialog_open || state.dialog_visible {
        let response = dialog::modal_with_state(
            ui,
            &DialogSpec::new("consumer_dialog", [280.0, 150.0])
                .with_native_modality(true)
                .with_accessible_name("Consumer dialog"),
            state.dialog_open,
            true,
            |ui, _| {
                ui.label("A modal from the public API");
                false
            },
        );
        state.dialog_visible = response.visible;
        if response.close_requested {
            state.dialog_open = false;
        }
    }
}

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    register_font_families(&ctx);
    HostSetup::new(Theme::dark(), true, Density::Default, MotionPreference::Reduced).apply(&ctx);
    ctx
}

fn run_frame(ctx: &egui::Context, state: &mut ConsumerState) -> usize {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
            time: Some(0.0),
            ..Default::default()
        },
        |ui| show_consumer(ui, state),
    );
    let shape_count = output.shapes.len();
    // A headless caller does not apply the font atlas delta.
    output.textures_delta.clear();
    shape_count
}

fn main() {
    let ctx = context();
    let mut state = ConsumerState::default();
    let _ = run_frame(&ctx, &mut state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eparts::widget::overlay;

    #[test]
    fn public_consumer_surface_renders_headlessly() {
        let ctx = context();
        let mut state = ConsumerState::default();
        let shapes = run_frame(&ctx, &mut state);
        assert!(shapes > 0, "consumer frame should paint egui shapes");
        assert_eq!(state.selected, Some(1));

        state.dialog_open = true;
        let shapes_with_dialog = run_frame(&ctx, &mut state);
        assert!(shapes_with_dialog > shapes);
        assert!(overlay::has_open_overlay(&ctx));
    }
}
