//! Give Escape and outside clicks to one overlay. egui's [`Area`]/[`Order`]
//! do the painting; this [`egui::Memory`] registry owns dismissal priority:
//! foreground `Dialog` < foreground `Popover` < `Tooltip`.
//!
//! ```ignore
//! overlay::push_overlay(ctx, id, OverlayLayer::Dialog);
//! if overlay::is_topmost(ctx, id) && overlay::escape_pressed(ctx, id) { close(); }
//! overlay::remove_overlay(ctx, id);
//! ```
//!
//! [`Area`]: egui::Area
//! [`Order`]: egui::Order

use egui::{Context, Id, Order, Rect, Response, Ui};

fn native_popup_active(ctx: &Context) -> bool {
    // `any_popup_open` observes popups registered during the current pass and
    // remains true after a Popup handles Escape. `Popup::is_any_open` observes
    // the memory-backed toggle before a popup has been shown in this pass.
    ctx.any_popup_open() || egui::Popup::is_any_open(ctx)
}

/// Whether a native egui popup owns dismissal for this pass.
///
/// This remains true for the pass on which a popup closes, allowing an
/// eparts overlay behind it to leave Escape and outside clicks alone.
pub fn native_popup_open(ctx: &Context) -> bool {
    native_popup_active(ctx)
}

/// Dismissal priority: `Dialog` < `Popover` < `Tooltip`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OverlayLayer {
    /// Full-viewport modal dialogs (lowest priority — never steal from popovers/tooltips).
    Dialog = 0,
    /// Anchored popovers / dropdowns / menus (mid priority).
    Popover = 1,
    /// Transient tooltip popups (highest priority).
    Tooltip = 2,
}

impl OverlayLayer {
    /// Map to an [`egui::Order`]. Dialogs and popovers share the foreground
    /// plane and need a relative z offset; tooltips paint above it.
    pub fn to_order(self) -> Order {
        match self {
            Self::Dialog | Self::Popover => Order::Foreground,
            Self::Tooltip => Order::Tooltip,
        }
    }
}

/// Registry key in `ctx.data`; `Id::unique` is computed per call because it is not const.
fn overlay_registry_key() -> Id {
    Id::unique("eparts_overlay_registry")
}

#[derive(Clone, Copy)]
struct OverlayEntry {
    id: Id,
    layer: OverlayLayer,
    last_seen: Option<u64>,
}

impl OverlayEntry {
    fn active(self, frame: u64) -> bool {
        // Previous-frame overlays can still own input before they are redrawn.
        self.last_seen.is_none_or(|last_seen| frame.saturating_sub(last_seen) <= 1)
    }
}

fn active_registry(ctx: &Context) -> Vec<OverlayEntry> {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|data| {
        let key = overlay_registry_key();
        let mut entries: Vec<OverlayEntry> = data.get_temp(key).unwrap_or_default();
        let previous_count = entries.len();
        entries.retain(|entry| entry.active(frame));
        if entries.len() != previous_count {
            data.insert_temp(key, entries.clone());
        }
        entries
    })
}

/// Register an app-managed overlay until it calls [`remove_overlay`].
/// Re-registering moves it to the end so it wins ties at the same layer.
pub fn push_overlay(ctx: &Context, id: Id, layer: OverlayLayer) {
    register_overlay(
        ctx,
        OverlayEntry {
            id,
            layer,
            last_seen: None,
        },
    );
}

/// Track an eparts overlay for as long as its host renders it.
pub(crate) fn touch_overlay(ctx: &Context, id: Id, layer: OverlayLayer) {
    register_overlay(
        ctx,
        OverlayEntry {
            id,
            layer,
            last_seen: Some(ctx.cumulative_frame_nr()),
        },
    );
}

pub(crate) fn is_registered(ctx: &Context, id: Id) -> bool {
    active_registry(ctx).iter().any(|entry| entry.id == id)
}

fn register_overlay(ctx: &Context, entry: OverlayEntry) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|data| {
        let key = overlay_registry_key();
        let mut entries: Vec<OverlayEntry> = data.get_temp(key).unwrap_or_default();
        entries.retain(|existing| existing.active(frame));
        if let Some(index) = entries.iter().position(|existing| existing.id == entry.id) {
            if entry.last_seen.is_some() {
                entries[index] = entry;
                data.insert_temp(key, entries);
                return;
            }
            entries.remove(index);
        }
        entries.push(entry);
        data.insert_temp(key, entries);
    });
}

/// Remove an overlay after dismissal, including any exit animation.
pub fn remove_overlay(ctx: &Context, id: Id) {
    ctx.data_mut(|data| {
        let key = overlay_registry_key();
        if let Some(mut entries) = data.get_temp::<Vec<OverlayEntry>>(key) {
            entries.retain(|entry| entry.id != id);
            data.insert_temp(key, entries);
        }
    });
}

/// Whether an interactive overlay should get Escape before its page.
pub fn has_open_overlay(ctx: &Context) -> bool {
    active_registry(ctx).iter().any(|entry| entry.layer != OverlayLayer::Tooltip)
        || native_popup_active(ctx)
}

/// True if `id` is topmost. The most recently registered entry wins ties at
/// the same layer.
pub fn is_topmost(ctx: &Context, id: Id) -> bool {
    active_registry(ctx)
        .iter()
        .max_by_key(|entry| entry.layer)
        .is_some_and(|entry| entry.id == id)
}

/// True on the frame Escape is pressed and `id` is the topmost overlay;
/// lower overlays get `false`, leaving the event for the topmost one.
///
/// ```ignore
/// if overlay::is_topmost(ctx, my_id) && overlay::escape_pressed(ctx, my_id) { close(); }
/// ```
pub fn escape_pressed(ctx: &Context, id: Id) -> bool {
    if !is_topmost(ctx, id) {
        return false;
    }
    // Native egui menus/popups own Escape. Their close path does not consume
    // the key event, therefore this check also covers the frame immediately
    // after the popup has cleared its own open state.
    if native_popup_active(ctx) {
        return false;
    }
    ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
}

/// True if a primary click (press + release) completed this frame outside
/// `content_rect`. `response` is accepted for API symmetry only; it does not
/// gate the check.
pub fn clicked_outside(_ui: &Ui, content_rect: Rect, _response: &Response) -> bool {
    // A click outside a native popup closes that popup first. Do not let the
    // same pointer event dismiss the eparts overlay behind it.
    if native_popup_active(_ui.ctx()) {
        return false;
    }

    let Some(pointer) = _ui.ctx().input(|i| Some(i.pointer.clone())) else {
        return false;
    };

    if !pointer.primary_clicked() {
        return false;
    }

    let click_pos = match pointer.interact_pos() {
        Some(pos) => pos,
        None => return false,
    };

    !content_rect.contains(click_pos)
}

#[cfg(test)]
mod tests {
    use egui::{Pos2, Sense};

    use super::*;

    #[test]
    fn layer_ordering_is_correct() {
        assert!(OverlayLayer::Tooltip > OverlayLayer::Popover);
        assert!(OverlayLayer::Popover > OverlayLayer::Dialog);
    }

    #[test]
    fn layer_to_order_maps_correctly() {
        assert_eq!(OverlayLayer::Dialog.to_order(), Order::Foreground);
        assert_eq!(OverlayLayer::Popover.to_order(), Order::Foreground);
        assert_eq!(OverlayLayer::Tooltip.to_order(), Order::Tooltip);
    }

    #[test]
    fn empty_registry_no_topmost() {
        let ctx = Context::default();
        let id = Id::unique("nonexistent");
        assert!(!is_topmost(&ctx, id));
    }

    #[test]
    fn single_overlay_is_topmost() {
        let ctx = Context::default();
        let id = Id::unique("d1");
        push_overlay(&ctx, id, OverlayLayer::Dialog);
        assert!(is_topmost(&ctx, id));
    }

    #[test]
    fn higher_priority_layer_is_topmost() {
        let ctx = Context::default();
        let dialog = Id::unique("dialog");
        let tooltip = Id::unique("tooltip");

        push_overlay(&ctx, dialog, OverlayLayer::Dialog);
        push_overlay(&ctx, tooltip, OverlayLayer::Tooltip);

        assert!(!is_topmost(&ctx, dialog));
        assert!(is_topmost(&ctx, tooltip));
    }

    #[test]
    fn higher_priority_wins_even_if_pushed_first() {
        let ctx = Context::default();
        let tooltip = Id::unique("tooltip");
        let dialog = Id::unique("dialog");

        push_overlay(&ctx, tooltip, OverlayLayer::Tooltip);
        push_overlay(&ctx, dialog, OverlayLayer::Dialog);

        assert!(is_topmost(&ctx, tooltip));
        assert!(!is_topmost(&ctx, dialog));
    }

    #[test]
    fn popover_above_dialog() {
        let ctx = Context::default();
        let dialog = Id::unique("dialog");
        let popover = Id::unique("popover");

        push_overlay(&ctx, dialog, OverlayLayer::Dialog);
        push_overlay(&ctx, popover, OverlayLayer::Popover);

        assert!(!is_topmost(&ctx, dialog));
        assert!(is_topmost(&ctx, popover));
    }

    #[test]
    fn remove_overlay_updates_topmost() {
        let ctx = Context::default();
        let dialog = Id::unique("dialog");
        let tooltip = Id::unique("tooltip");

        push_overlay(&ctx, dialog, OverlayLayer::Dialog);
        push_overlay(&ctx, tooltip, OverlayLayer::Tooltip);
        assert!(is_topmost(&ctx, tooltip));

        remove_overlay(&ctx, tooltip);
        assert!(is_topmost(&ctx, dialog));
        assert!(!is_topmost(&ctx, tooltip));
    }

    #[test]
    fn remove_overlay_unknown_id_is_noop() {
        let ctx = Context::default();
        let id = Id::unique("exists");
        push_overlay(&ctx, id, OverlayLayer::Dialog);
        remove_overlay(&ctx, Id::unique("unknown"));
        assert!(is_topmost(&ctx, id));
    }

    #[test]
    fn missing_overlay_is_pruned_after_one_grace_frame() {
        let ctx = Context::default();
        let id = Id::unique("stale");
        touch_overlay(&ctx, id, OverlayLayer::Dialog);

        let _ = crate::run_ui(&ctx, egui::RawInput::default(), |_| {});
        assert!(has_open_overlay(&ctx), "one skipped frame is a grace period");

        let _ = crate::run_ui(&ctx, egui::RawInput::default(), |_| {});
        assert!(!has_open_overlay(&ctx), "unrendered overlays must not block Escape forever");
    }

    #[test]
    fn app_managed_registration_lasts_until_removed() {
        let ctx = Context::default();
        let id = Id::unique("app_managed");
        push_overlay(&ctx, id, OverlayLayer::Dialog);

        for _ in 0..3 {
            let _ = crate::run_ui(&ctx, egui::RawInput::default(), |_| {});
        }
        assert!(is_topmost(&ctx, id));
        remove_overlay(&ctx, id);
        assert!(!has_open_overlay(&ctx));
    }

    #[test]
    fn re_push_overlay_moves_to_end() {
        let ctx = Context::default();
        let d1 = Id::unique("d1");
        let d2 = Id::unique("d2");
        push_overlay(&ctx, d1, OverlayLayer::Dialog);
        push_overlay(&ctx, d2, OverlayLayer::Dialog);
        assert!(is_topmost(&ctx, d2));

        push_overlay(&ctx, d1, OverlayLayer::Dialog);
        assert!(is_topmost(&ctx, d1));
        assert!(!is_topmost(&ctx, d2));
    }

    #[test]
    fn escape_pressed_topmost_consumes() {
        let ctx = Context::default();
        let id = Id::unique("top");
        push_overlay(&ctx, id, OverlayLayer::Dialog);

        ctx.input_mut(|i| {
            i.events.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            });
        });

        let triggered = escape_pressed(&ctx, id);
        assert!(triggered, "topmost overlay should see Escape press");
        assert!(!escape_pressed(&ctx, id), "Escape should be consumed once");
    }

    #[test]
    fn escape_pressed_non_topmost_does_not_consume() {
        let ctx = Context::default();
        let low = Id::unique("low");
        let high = Id::unique("high");

        push_overlay(&ctx, low, OverlayLayer::Dialog);
        push_overlay(&ctx, high, OverlayLayer::Tooltip);

        ctx.input_mut(|i| {
            i.events.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            });
        });

        let low_triggered = escape_pressed(&ctx, low);
        assert!(!low_triggered, "non-topmost overlay must not consume Escape");
    }

    #[test]
    fn escape_pressed_no_overlay_noop() {
        let ctx = Context::default();
        ctx.input_mut(|i| {
            i.events.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            });
        });
        let none_id = Id::unique("none");
        assert!(!escape_pressed(&ctx, none_id));
    }

    #[test]
    fn native_popup_gets_escape_before_eparts_overlay() {
        let ctx = Context::default();
        let overlay = Id::unique("dialog");
        let popup = Id::unique("native_popup");
        push_overlay(&ctx, overlay, OverlayLayer::Dialog);
        egui::Popup::open_id(&ctx, popup);
        ctx.input_mut(|i| {
            i.events.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
        });

        assert!(!escape_pressed(&ctx, overlay));

        egui::Popup::close_all(&ctx);
    }

    #[test]
    fn native_popup_protection_expires_after_the_close_pass() {
        let ctx = Context::default();
        let overlay = Id::unique("dialog_expiry");
        let popup = Id::unique("native_popup_expiry");
        push_overlay(&ctx, overlay, OverlayLayer::Dialog);
        egui::Popup::open_id(&ctx, popup);

        let escape_input = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut parent_closed = false;
        let _ = crate::run_ui(&ctx, escape_input(), |ui| {
            parent_closed = escape_pressed(ui.ctx(), overlay);
        });
        assert!(!parent_closed, "open native popup owns the first Escape");

        egui::Popup::close_all(&ctx);
        let _ = crate::run_ui(&ctx, escape_input(), |ui| {
            parent_closed = escape_pressed(ui.ctx(), overlay);
        });
        assert!(parent_closed, "the next pass reaches the parent overlay");
    }

    #[test]
    fn native_popup_escape_does_not_bubble_to_parent_in_same_pass() {
        let ctx = Context::default();
        let overlay = Id::unique("dialog_popup_pass");
        let popup = Id::unique("native_popup_pass");
        push_overlay(&ctx, overlay, OverlayLayer::Dialog);
        egui::Popup::open_id(&ctx, popup);

        let escape_input = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut parent_closed = false;
        let _ = crate::run_ui(&ctx, egui::RawInput::default(), |ui| {
            let trigger = ui.button("menu");
            egui::Popup::menu(&trigger).id(popup).show(|ui| ui.label("item"));
            touch_overlay(ui.ctx(), overlay, OverlayLayer::Dialog);
            parent_closed = escape_pressed(ui.ctx(), overlay);
        });
        assert!(!parent_closed);

        let _ = crate::run_ui(&ctx, escape_input(), |ui| {
            let trigger = ui.button("menu");
            egui::Popup::menu(&trigger).id(popup).show(|ui| ui.label("item"));
            touch_overlay(ui.ctx(), overlay, OverlayLayer::Dialog);
            parent_closed = escape_pressed(ui.ctx(), overlay);
        });
        assert!(!parent_closed, "native Popup owns Escape for its close pass");
        assert!(!egui::Popup::is_any_open(&ctx,));

        let _ = crate::run_ui(&ctx, escape_input(), |ui| {
            let trigger = ui.button("menu");
            egui::Popup::menu(&trigger).id(popup).show(|ui| ui.label("item"));
            touch_overlay(ui.ctx(), overlay, OverlayLayer::Dialog);
            parent_closed = escape_pressed(ui.ctx(), overlay);
        });
        assert!(parent_closed, "the next Escape reaches the parent overlay");
    }

    #[test]
    fn clicked_outside_no_click_returns_false() {
        let ctx = Context::default();
        let viewport_rect = egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(200.0, 200.0));
        let ui = egui::Ui::new(
            ctx,
            Id::unique("overlay_test"),
            egui::UiBuilder::new().max_rect(viewport_rect),
        );
        let content_rect = Rect::from_min_max(Pos2::new(50.0, 50.0), Pos2::new(150.0, 150.0));
        let response = ui.interact(content_rect, Id::unique("content"), Sense::hover());

        assert!(!clicked_outside(&ui, content_rect, &response));
    }
}
