//! Generic egui widgets — the domain-free half of the Animatix component library.
//!
//! These widgets carry no animatix-domain semantics (no scene graph, no timeline,
//! no diagnostic phases). They depend only on `egui`, `egui-phosphor`, and the
//! generic `eparts::tokens` design-token system.

pub mod anim;
pub mod button;
pub mod color_picker;
pub mod context_menu;
pub mod diagnostics;
pub mod dialog;
pub mod easing_curve_editor;
pub mod feedback;
pub mod form;
pub mod icon_menu;
pub mod input;
pub mod kbd;
pub mod label;
pub mod layout;
pub mod overlay;
pub mod popover;
pub mod result_list;
pub mod row;
pub mod select;
pub mod slider;
pub mod spinner;
pub mod styled_ext;
pub mod tabs;
pub mod timeline;
pub mod toast;
pub mod toggle;
pub mod tooltip;
pub mod traits;

#[cfg(test)]
mod test_support;

/// A source accepted wherever a widget takes an identifier.
///
/// egui 0.37 removed `impl From<&str> for egui::Id`, so widget constructors
/// cannot take `impl Into<Id>` and still accept string literals. This trait
/// fills that gap: strings are hashed into a fresh root [`egui::Id`] with
/// [`egui::Id::unique`], while an existing [`egui::Id`] is passed through
/// unchanged — re-hashing it would silently change widget identity.
pub trait IntoWidgetId {
    /// Resolve this source into an [`egui::Id`].
    fn into_widget_id(self) -> egui::Id;
}

impl IntoWidgetId for egui::Id {
    fn into_widget_id(self) -> egui::Id {
        self
    }
}

impl IntoWidgetId for &str {
    fn into_widget_id(self) -> egui::Id {
        egui::Id::unique(self)
    }
}

impl IntoWidgetId for String {
    fn into_widget_id(self) -> egui::Id {
        egui::Id::unique(self)
    }
}

impl IntoWidgetId for &String {
    fn into_widget_id(self) -> egui::Id {
        egui::Id::unique(self)
    }
}

pub use color_picker::{
    ColorPicker, ColorPickerResponse, color_to_hex_rgb, color_to_hex_rgba, parse_hex_color,
};
pub use feedback::{Alert, AlertLevel, Badge, ProgressBar, Tag};
pub use form::{Field, Form};
pub use icon_menu::icon_menu;
pub use input::{NumberField, TextField};
pub use kbd::{Kbd, format_shortcut};
pub use label::Label;
pub use popover::Popover;
pub use row::Row;
pub use select::Select;
pub use slider::Slider;
pub use spinner::Spinner;
pub use styled_ext::UiExt;
pub use tabs::TabBar;
pub use toggle::{Checkbox, Side, Switch};
pub use tooltip::{Tooltip, text_tooltip};
pub use traits::{Disableable, Selectable, Sizable, Size};
