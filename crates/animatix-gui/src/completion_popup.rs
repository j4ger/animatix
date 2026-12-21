//! Completion popup widget for the code editor.

use animatix_analyzer::{CompletionItem, CompletionKind};
use egui::{self, Key, Modifiers, Pos2, Rect, Stroke, Vec2};

use eparts::{ResultList, ResultListAction, ResultListItem, ResultListState};

const MAX_VISIBLE_ROWS: usize = 8;

/// State for the completion popup.
pub struct CompletionPopup {
    /// Current completion items.
    items: Vec<CompletionItem>,
    /// Whether the popup is visible.
    visible: bool,
    results: ResultListState,
    /// The text that triggered completion (for filtering).
    trigger_text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompletionInput {
    None,
    Consumed,
    Confirmed,
    Dismissed,
}

impl Default for CompletionPopup {
    fn default() -> Self {
        Self::new()
    }
}

impl CompletionPopup {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            visible: false,
            results: ResultListState::default(),
            trigger_text: String::new(),
        }
    }

    /// Show the popup with new completion items.
    pub fn show(&mut self, items: Vec<CompletionItem>, trigger_text: String) {
        self.items = items;
        self.visible = !self.items.is_empty();
        self.results.reset();
        self.trigger_text = trigger_text;
    }

    /// Refresh an open popup; keep its selection if the filter is unchanged.
    pub fn refine(&mut self, items: Vec<CompletionItem>, trigger_text: String) {
        let filter_changed = self.trigger_text != trigger_text;
        self.items = items;
        self.visible = !self.items.is_empty();
        self.trigger_text = trigger_text;
        if filter_changed || !self.visible {
            self.results.reset();
        }
    }

    /// Indices of items after applying the current trigger-text filter.
    fn filtered_indices(&self) -> Vec<usize> {
        let needle = self.trigger_text.to_lowercase();
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| needle.is_empty() || item.label.to_lowercase().starts_with(&needle))
            .map(|(i, _)| i)
            .collect()
    }

    /// Hide the popup.
    pub fn hide(&mut self) {
        self.visible = false;
        self.items.clear();
        self.results.reset();
    }

    /// Check if the popup is visible.
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Get the currently selected item.
    pub fn selected_item(&self) -> Option<&CompletionItem> {
        if !self.visible {
            return None;
        }
        let filtered = self.filtered_indices();
        let index = self.results.selected(filtered.len())?;
        self.items.get(filtered[index])
    }

    /// Handle keyboard input before the editor processes it.
    pub(crate) fn handle_input(&mut self, ctx: &egui::Context) -> CompletionInput {
        if !self.visible {
            return CompletionInput::None;
        }
        let filtered_count = self.filtered_indices().len();
        if filtered_count == 0 {
            self.hide();
            return CompletionInput::None;
        }
        ctx.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, Key::Escape) {
                self.hide();
                return CompletionInput::Dismissed;
            }
            match self.results.handle_input(input, filtered_count, true) {
                ResultListAction::None => CompletionInput::None,
                ResultListAction::Navigated => CompletionInput::Consumed,
                ResultListAction::Activated(_) => CompletionInput::Confirmed,
            }
        })
    }

    fn detail(
        language: crate::app::i18n::Language,
        item: &CompletionItem,
    ) -> Option<std::borrow::Cow<'_, str>> {
        let localized = item.detail_message.as_ref().and_then(|message| {
            let (key, name) = message.presentation();
            let args = name.map(|name| {
                let mut args = animatix_i18n::FluentArgs::new();
                args.set("name", name);
                args
            });
            language.format(key, args.as_ref())
        });
        localized
            .map(std::borrow::Cow::Owned)
            .or_else(|| item.detail.as_deref().map(std::borrow::Cow::Borrowed))
    }

    /// Render next to the caret and return an item activated by a click.
    pub fn ui(&mut self, ui: &mut egui::Ui, below_rect: Rect) -> Option<String> {
        if !self.visible {
            return None;
        }

        let filtered = self.filtered_indices();
        if filtered.is_empty() {
            self.hide();
            return None;
        }

        let sp = eparts::spatial(ui);
        let clip = ui.clip_rect();
        let padding = sp.space_1;
        let popup_width = clip.width().min(360.0);
        let desired_height = filtered.len().min(MAX_VISIBLE_ROWS) as f32 * sp.row_m + 2.0 * padding;
        let below = below_rect.bottom() + padding;
        let above = below_rect.top() - padding;
        let show_below =
            clip.bottom() - below >= desired_height || clip.bottom() - below >= above - clip.top();
        let available_height = if show_below {
            clip.bottom() - below
        } else {
            above - clip.top()
        };
        let popup_height = desired_height.min(available_height);
        if popup_height <= 2.0 * padding || popup_width <= 2.0 * padding {
            return None;
        }

        let popup_pos = Pos2::new(
            below_rect
                .left()
                .clamp(clip.left(), (clip.right() - popup_width).max(clip.left())),
            if show_below {
                below
            } else {
                above - popup_height
            },
        );
        let popup_rect = Rect::from_min_size(popup_pos, Vec2::new(popup_width, popup_height));
        let theme = eparts::theme(ui);
        let radius = eparts::tokens::spatial::RADIUS_M as u8;

        ui.painter().add(theme.elevation.raised.as_shape(popup_rect, f32::from(radius)));
        ui.painter().rect_filled(popup_rect, radius, theme.palette.surface.surface);
        ui.painter().rect_stroke(
            popup_rect,
            radius,
            Stroke::new(1.0, theme.palette.border.default),
            egui::StrokeKind::Outside,
        );

        let body_rect = popup_rect.shrink(padding);
        let mut body = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("completion_popup")
                .max_rect(body_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        body.set_clip_rect(clip.intersect(body_rect));
        let language = crate::app::i18n::current_language(ui.ctx());
        let selected = ResultList::new("completion_results", &mut self.results, filtered.len())
            .with_max_height(body_rect.height())
            .show(&mut body, |index| {
                let item = &self.items[filtered[index]];
                let (icon, color) = match item.kind {
                    CompletionKind::Keyword => {
                        (egui_phosphor::regular::HASH, theme.palette.status.warning)
                    },
                    CompletionKind::Type => {
                        (egui_phosphor::regular::CUBE, theme.palette.accent.cyan)
                    },
                    CompletionKind::Property => {
                        (egui_phosphor::regular::WRENCH, theme.palette.accent.primary)
                    },
                    CompletionKind::Label => {
                        (egui_phosphor::regular::TAG, theme.palette.status.success)
                    },
                    CompletionKind::Callable | CompletionKind::Parameter => {
                        (egui_phosphor::regular::LIGHTNING, theme.palette.status.info)
                    },
                    CompletionKind::Value => {
                        (egui_phosphor::regular::HASH, theme.palette.text.secondary)
                    },
                    CompletionKind::Snippet => {
                        (egui_phosphor::regular::CODE, theme.palette.accent.primary_hover)
                    },
                };
                let row = ResultListItem::new(&item.label).with_icon(icon, color);
                match Self::detail(language, item) {
                    Some(detail) => row.with_detail(detail),
                    None => row,
                }
            });
        let result = selected.activated.map(|index| {
            let item = &self.items[filtered[index]];
            item.insert_text.as_deref().unwrap_or(&item.label).to_owned()
        });

        let clicked_outside = ui.input(|input| {
            input.pointer.any_pressed()
                && input.pointer.interact_pos().is_some_and(|pos| !popup_rect.contains(pos))
        });
        if result.is_some() || clicked_outside {
            self.hide();
        }

        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_starts_hidden() {
        let popup = CompletionPopup::new();
        assert!(!popup.is_visible());
    }

    #[test]
    fn popup_shows_with_items() {
        let mut popup = CompletionPopup::new();
        popup.show(
            vec![CompletionItem {
                label: "test".to_string(),
                kind: CompletionKind::Keyword,
                detail: None,
                detail_message: None,
                documentation: None,
                insert_text: None,
            }],
            String::new(),
        );
        assert!(popup.is_visible());
    }

    #[test]
    fn popup_hides_on_empty_items() {
        let mut popup = CompletionPopup::new();
        popup.show(vec![], String::new());
        assert!(!popup.is_visible());
    }

    #[test]
    fn popup_navigation() {
        let mut popup = CompletionPopup::new();
        popup.show(
            vec![
                CompletionItem {
                    label: "a".to_string(),
                    kind: CompletionKind::Keyword,
                    detail: None,
                    detail_message: None,
                    documentation: None,
                    insert_text: None,
                },
                CompletionItem {
                    label: "b".to_string(),
                    kind: CompletionKind::Keyword,
                    detail: None,
                    detail_message: None,
                    documentation: None,
                    insert_text: None,
                },
            ],
            String::new(),
        );

        assert_eq!(popup.selected_item().unwrap().label, "a");
        assert_eq!(navigate(&mut popup), CompletionInput::Consumed);
        assert_eq!(popup.selected_item().unwrap().label, "b");
    }

    fn navigate(popup: &mut CompletionPopup) -> CompletionInput {
        let ctx = egui::Context::default();
        let mut handled = CompletionInput::None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::ArrowDown,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| handled = popup.handle_input(ui.ctx()),
        );
        output.textures_delta.clear();
        handled
    }

    fn item(label: &str) -> CompletionItem {
        CompletionItem {
            label: label.to_string(),
            kind: CompletionKind::Keyword,
            detail: None,
            detail_message: None,
            documentation: None,
            insert_text: None,
        }
    }

    #[test]
    fn selected_item_respects_active_filter() {
        let mut popup = CompletionPopup::new();
        popup.show(vec![item("beta"), item("alpha"), item("alphabet")], "al".to_string());
        // Filtered order is [alpha, alphabet]; selection index 1 must resolve
        // to the second filtered item, not the second raw item.
        assert_eq!(navigate(&mut popup), CompletionInput::Consumed);
        assert_eq!(popup.selected_item().map(|i| i.label.as_str()), Some("alphabet"));
    }

    #[test]
    fn refine_keeps_selection_when_filter_text_is_unchanged() {
        let mut popup = CompletionPopup::new();
        popup.show(vec![item("alpha"), item("alphabet")], "a".to_string());
        assert_eq!(navigate(&mut popup), CompletionInput::Consumed);
        popup.refine(vec![item("alpha"), item("alphabet")], "a".to_string());
        assert_eq!(popup.selected_item().unwrap().label, "alphabet");
        popup.refine(vec![item("alpha"), item("alphabet")], "al".to_string());
        assert_eq!(popup.selected_item().unwrap().label, "alpha");
    }
}
