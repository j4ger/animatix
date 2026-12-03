pub mod diagnostics;

pub(crate) fn dialog_title_row(ui: &mut egui::Ui, title: &str) -> bool {
    let close = crate::app::i18n::text(ui, "gui-action-close-esc");
    eparts::widget::dialog::title_row_with_close_label(ui, title, &close)
}
