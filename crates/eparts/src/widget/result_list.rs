//! Keyboard-navigable results for hosts that retain focus in a text field.

use std::borrow::Cow;

use egui::{Align2, Color32, Event, InputState, Key, ScrollArea, Sense, Ui, WidgetInfo};

use crate::tokens::typography::TextRole;
use crate::widget::IntoWidgetId;

/// A keyboard action handled by a result list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResultListAction {
    None,
    Navigated,
    Activated(usize),
}

/// Selection and scroll position for results in the order provided by the host.
#[derive(Debug)]
pub struct ResultListState {
    selected: usize,
    scroll_offset: f32,
    reveal_selected: bool,
}

impl Default for ResultListState {
    fn default() -> Self {
        Self {
            selected: 0,
            scroll_offset: 0.0,
            reveal_selected: true,
        }
    }
}

impl ResultListState {
    /// Reset to the first result, for example when a new search begins.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Get the selected index within the current results.
    pub fn selected(&self, len: usize) -> Option<usize> {
        (len > 0).then(|| self.selected.min(len - 1))
    }

    fn sync(&mut self, len: usize) {
        let selected = self.selected(len).unwrap_or_default();
        self.reveal_selected |= self.selected != selected;
        self.selected = selected;
    }

    /// Consume list keys while the host's input is active. Call before the
    /// focused editor handles its input when navigation should take priority.
    /// Tab activates a result only when `accept_tab` is enabled by the host.
    pub fn handle_input(
        &mut self,
        input: &mut InputState,
        len: usize,
        accept_tab: bool,
    ) -> ResultListAction {
        self.sync(len);
        if len == 0 {
            return ResultListAction::None;
        }
        let mut action = ResultListAction::None;
        input.events.retain(|event| {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if !modifiers.is_none() {
                return true;
            }
            let next = match key {
                Key::ArrowDown => (self.selected + 1) % len,
                Key::ArrowUp => self.selected.checked_sub(1).unwrap_or(len - 1),
                Key::Enter | Key::Tab if *key == Key::Enter || accept_tab => {
                    action = ResultListAction::Activated(self.selected);
                    return false;
                },
                _ => return true,
            };
            if !matches!(action, ResultListAction::Activated(_)) {
                self.selected = next;
                self.reveal_selected = true;
                action = ResultListAction::Navigated;
            }
            false
        });
        action
    }
}

/// Display data for one result. Icons use the host's registered icon font.
pub struct ResultListItem<'a> {
    label: &'a str,
    detail: Option<Cow<'a, str>>,
    icon: Option<(&'a str, Option<Color32>)>,
}

impl<'a> ResultListItem<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            detail: None,
            icon: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<Cow<'a, str>>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn with_icon(mut self, icon: &'a str, color: impl Into<Option<Color32>>) -> Self {
        self.icon = Some((icon, color.into()));
        self
    }
}

/// A themed, scrollable list of results. The host supplies filtering, focus,
/// keyboard bindings outside the list, and the action for an activated index.
pub struct ResultList<'a> {
    id: egui::Id,
    state: &'a mut ResultListState,
    len: usize,
    max_height: f32,
}

/// Pointer interaction from rendering a result list.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ResultListResponse {
    /// Index in the host's result order, if a row was clicked this frame.
    pub activated: Option<usize>,
}

impl<'a> ResultList<'a> {
    pub fn new(id: impl IntoWidgetId, state: &'a mut ResultListState, len: usize) -> Self {
        Self {
            id: id.into_widget_id(),
            state,
            len,
            max_height: f32::INFINITY,
        }
    }

    pub fn with_max_height(mut self, max_height: f32) -> Self {
        self.max_height = max_height;
        self
    }

    /// Render the visible rows and return an index activated by the pointer.
    pub fn show<'item>(
        self,
        ui: &mut Ui,
        mut item: impl FnMut(usize) -> ResultListItem<'item>,
    ) -> ResultListResponse {
        self.state.sync(self.len);
        if self.len == 0 {
            self.state.reset();
            return ResultListResponse::default();
        }

        let sp = crate::spatial(ui);
        let row_height = sp.row_m;
        let viewport_height = self.max_height.min(ui.available_height()).max(1.0);
        let mut scroll = ScrollArea::vertical()
            .id_salt(self.id)
            .auto_shrink([false, true])
            .content_margin(0)
            .min_scrolled_height(0.0)
            .max_height(viewport_height);
        if self.state.reveal_selected {
            let raw_top = self.state.selected as f32 * row_height;
            let top = if raw_top.is_finite() {
                raw_top.max(0.0)
            } else {
                0.0
            };
            let min_offset = top + row_height - viewport_height;
            let min_offset = if min_offset.is_finite() {
                min_offset.clamp(0.0, top)
            } else {
                0.0
            };
            let offset = self.state.scroll_offset.clamp(min_offset, top);
            scroll = scroll.vertical_scroll_offset(offset);
            self.state.reveal_selected = false;
        }

        let output = ui
            .scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                scroll.show_rows(ui, row_height, self.len, |ui, rows| {
                    let mut activated = None;
                    for index in rows {
                        let row = ui.allocate_response(
                            egui::vec2(ui.available_width(), row_height),
                            Sense::CLICK,
                        );
                        if ui.is_rect_visible(row.rect) {
                            paint_row(ui, &row, item(index), index == self.state.selected);
                        }
                        if row.clicked() {
                            activated = Some(index);
                        }
                    }
                    activated
                })
            })
            .inner;
        self.state.scroll_offset = output.state.clamped_offset().y;
        if let Some(index) = output.inner {
            self.state.selected = index;
        }
        ResultListResponse {
            activated: output.inner,
        }
    }
}

fn paint_row(ui: &Ui, row: &egui::Response, item: ResultListItem<'_>, selected: bool) {
    let theme = crate::theme(ui);
    let sp = crate::spatial(ui);
    let rect = row.rect;
    let painter = ui.painter().with_clip_rect(rect);
    let fill = if selected {
        theme.components.list.selected.bg
    } else if row.hovered() {
        theme.components.list.hover.bg
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, crate::tokens::spatial::RADIUS_S, fill);
    }

    let mut label_rect = rect.shrink2(egui::vec2(sp.space_2, 0.0));
    if let Some((icon, color)) = item.icon {
        painter.text(
            label_rect.left_center(),
            Align2::LEFT_CENTER,
            icon,
            TextRole::BodyS.font_id(),
            color.unwrap_or(theme.palette.text.secondary),
        );
        label_rect.min.x += TextRole::BodyS.size() + sp.space_2;
    }
    if let Some(detail) = &item.detail {
        let detail_rect = label_rect.with_min_x(label_rect.left() + label_rect.width() * 0.55);
        painter.with_clip_rect(detail_rect).text(
            detail_rect.right_center(),
            Align2::RIGHT_CENTER,
            detail,
            TextRole::Micro.font_id(),
            theme.palette.text.secondary,
        );
        label_rect.max.x = detail_rect.left() - sp.space_1;
    }
    painter.with_clip_rect(label_rect).text(
        label_rect.left_center(),
        Align2::LEFT_CENTER,
        item.label,
        TextRole::BodyS.font_id(),
        theme.palette.text.primary,
    );

    let accessible = item
        .detail
        .map_or_else(|| item.label.to_owned(), |detail| format!("{} · {detail}", item.label));
    row.widget_info(|| {
        WidgetInfo::selected(egui::Role::ListItem, row.enabled(), selected, &accessible)
    });
    row.clone().on_hover_text(accessible);
}

#[cfg(test)]
mod tests {
    use egui::{Context, Modifiers};

    use super::*;
    use crate::{run_ui, widget::test_support::base_input};

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            pressed: true,
            modifiers,
            repeat: false,
            physical_key: None,
        }
    }

    #[test]
    fn navigation_wraps_and_keeps_the_selected_row_visible() {
        let ctx = Context::default();
        let mut state = ResultListState::default();
        let mut visible = Vec::new();
        let mut input = base_input();
        input.events.push(press(Key::ArrowUp, Modifiers::NONE));
        run_ui(&ctx, input, |ui| {
            assert_eq!(
                ui.input_mut(|i| state.handle_input(i, 100, false)),
                ResultListAction::Navigated
            );
            ResultList::new("results", &mut state, 100)
                .with_max_height(72.0)
                .show(ui, |index| {
                    visible.push(index);
                    ResultListItem::new("Result")
                });
        });
        assert_eq!(state.selected(100), Some(99));
        assert!(visible.contains(&99));
        assert!(!visible.contains(&0));

        let mut input = base_input();
        input.events.push(press(Key::ArrowDown, Modifiers::NONE));
        run_ui(&ctx, input, |ui| {
            assert_eq!(
                ui.input_mut(|i| state.handle_input(i, 100, false)),
                ResultListAction::Navigated
            );
            assert_eq!(state.selected(100), Some(0));
        });
    }

    #[test]
    fn activation_clamps_shrinking_results_and_preserves_other_keys() {
        let ctx = Context::default();
        let mut state = ResultListState {
            selected: 9,
            ..ResultListState::default()
        };
        let mut input = base_input();
        input.events = vec![
            press(Key::Tab, Modifiers::SHIFT),
            press(Key::Tab, Modifiers::NONE),
        ];
        run_ui(&ctx, input, |ui| {
            ui.input_mut(|i| {
                assert_eq!(state.handle_input(i, 0, true), ResultListAction::None);
                assert_eq!(state.handle_input(i, 2, false), ResultListAction::None);
                assert_eq!(i.events.len(), 2);
                assert_eq!(state.handle_input(i, 2, true), ResultListAction::Activated(0));
                assert_eq!(i.events, [press(Key::Tab, Modifiers::SHIFT)]);
            });
        });

        state.selected = 9;
        let mut input = base_input();
        input.events.push(press(Key::Enter, Modifiers::NONE));
        run_ui(&ctx, input, |ui| {
            assert_eq!(
                ui.input_mut(|i| state.handle_input(i, 2, false)),
                ResultListAction::Activated(1)
            );
        });
    }
}
