pub mod diagnostics;

pub use eparts::widget::{
    Alert, AlertLevel, Badge, TabBar, Tag, anim, button, context_menu, row, text_tooltip, toast,
};

pub(crate) mod dialog {
    pub use eparts::widget::dialog::{DialogSpec, modal};

    pub fn title_row(ui: &mut egui::Ui, title: &str) -> bool {
        let close = crate::app::i18n::text(ui, "gui-action-close-esc");
        eparts::widget::dialog::title_row_with_close_label(ui, title, &close)
    }
}

mod icon_menu;
pub(crate) use icon_menu::icon_menu;
