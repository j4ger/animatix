//! Themed `Select` / Combobox widget.
//!
//! A searchable, clearable, optionally grouped dropdown. Selection state is
//! app-owned (`&mut Option<usize>`), while transient UI state (open/closed,
//! search filter, keyboard highlight) lives in `egui::Memory` per the framework
//! contract.
//!
//! The trigger is painted from `theme.components.input.*` slots so it matches
//! [`crate::widget::input::TextField`], and supports keyboard navigation
//! (arrows / Home / End / Enter / Escape) while focused.
//!
//! The dropdown panel is rendered with [`crate::widget::popover::Popover`]
//! so it participates in the overlay coordination layer (Escape, click-outside).

use std::fmt;

use egui::{Align, Key, Rect, Response, Role, Sense, Vec2, Widget, WidgetInfo};

use crate::tokens::spatial::{RADIUS_M, ROW_M, STROKE_WIDTH, density};
use crate::tokens::theme::theme;
use crate::tokens::typography::TextRole;
use crate::widget::button::Button;
use crate::widget::input::TextField;
use crate::widget::popover::Popover;

/// A single option entry in the flat list.
#[derive(Debug)]
enum FlatOption {
    Item { label: String, index: usize },
    Header(String),
}

type OptionTooltip<'a> = dyn Fn(&egui::Ui, usize) -> String + 'a;

/// A themed searchable/clearable select dropdown.
///
/// ## Flat usage
/// ```ignore
/// # let selected = &mut None;
/// Select::new("my_select", selected, &["Red", "Green", "Blue"])
///     .placeholder("Pick a color")
///     .searchable(true)
///     .clearable(true);
/// ```
///
/// ## Grouped usage
/// ```ignore
/// # let selected = &mut None;
/// Select::grouped("my_grouped", selected, &[
///     ("Fruits", &["Apple", "Banana"]),
///     ("Veg", &["Carrot"]),
/// ])
///     .placeholder("Pick food")
///     .searchable(true);
/// ```
pub struct Select<'a> {
    id: egui::Id,
    selected: &'a mut Option<usize>,
    flat_options: Vec<FlatOption>,
    placeholder: &'a str,
    width: Option<f32>,
    searchable: bool,
    search_placeholder: &'a str,
    clearable: bool,
    clear_label: &'a str,
    option_tooltip: Option<&'a OptionTooltip<'a>>,
    on_select: Option<&'a mut dyn FnMut(usize)>,
}

impl fmt::Debug for Select<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Select")
            .field("id", &self.id)
            .field("selected", &self.selected)
            .field("options", &self.flat_options)
            .field("width", &self.width)
            .field("searchable", &self.searchable)
            .field("clearable", &self.clearable)
            .finish_non_exhaustive()
    }
}

mod core;
mod flat_option;
mod options;
#[cfg(test)]
mod tests;
mod widget_impl;
