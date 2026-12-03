//! Centered modal with backdrop and title-row helper. Each open dialog needs
//! a unique egui window ID.

use egui::{Align2, Margin, Stroke, Ui};

use crate::density;
use crate::tokens::motion;
use crate::tokens::spatial::{self, RADIUS_XL, STROKE_WIDTH, dialog as dialog_token};
use crate::tokens::theme::theme;
use crate::tokens::typography::TextRole;
use crate::widget::anim;
use crate::widget::button::Button;
use crate::widget::overlay::{
    OverlayLayer, escape_pressed, is_registered, is_topmost, native_popup_open, remove_overlay,
    touch_overlay,
};

/// Context passed to the dialog body on each frame.
pub struct DialogCtx {
    /// True on the very first frame the dialog is rendered (for initial focus).
    pub first_frame: bool,
    /// Current eased visibility, in the range `0..=1`.
    pub progress: f32,
    /// True while the dialog is animating out.
    pub is_closing: bool,
}

/// Result from a caller-owned modal render.
#[derive(Clone, Copy, Debug, Default)]
pub struct DialogResponse {
    /// Whether the dialog is still visible, including its exit animation.
    pub visible: bool,
    /// Whether Escape, the backdrop, or the body requested dismissal this
    /// frame. The caller can clear its `open` flag while `visible` remains
    /// true for the exit transition.
    pub close_requested: bool,
}

/// Configuration for a centered modal dialog.
pub struct DialogSpec<'a> {
    /// Used as the `egui::Window` id seed — must be unique per open dialog.
    pub id: &'a str,
    pub default_size: [f32; 2],
    pub min_size: [f32; 2],
    pub max_size: Option<[f32; 2]>,
    pub resizable: bool,
    pub max_viewport_frac: [f32; 2],
    /// Anchor offset from `Align2::CENTER_CENTER`; default `[0.0, 0.0]`.
    pub anchor_offset: [f32; 2],
    /// Use egui's native modal layer instead of a Window plus painted backdrop.
    /// Native modality blocks the rest of the UI and composes with nested
    /// egui modals/popups.
    pub native_modality: bool,
    /// Override the standard inner margin. `Some(0.0)` is useful when the body
    /// owns an exact layout rectangle, as the export dialog does.
    pub inner_margin: Option<f32>,
    /// Optional accessible name for native modal surfaces.
    pub accessible_name: Option<String>,
}

impl<'a> DialogSpec<'a> {
    pub fn new(id: &'a str, default_size: [f32; 2]) -> Self {
        Self {
            id,
            default_size,
            min_size: default_size,
            max_size: None,
            resizable: false,
            max_viewport_frac: crate::tokens::spatial::dialog::MAX_VIEWPORT_FRAC,
            anchor_offset: [0.0, 0.0],
            native_modality: false,
            inner_margin: None,
            accessible_name: None,
        }
    }

    /// Set a smaller minimum size than the default.
    pub fn with_min_size(mut self, min_size: [f32; 2]) -> Self {
        self.min_size = min_size;
        self
    }

    /// Allow the window-backed dialog to be resized by the user.
    pub fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Cap the maximum size of the dialog.
    pub fn with_max_size(mut self, max_size: [f32; 2]) -> Self {
        self.max_size = Some(max_size);
        self
    }

    /// Set custom viewport-relative sizing fractions (width, height).
    pub fn with_max_viewport_frac(mut self, frac: [f32; 2]) -> Self {
        self.max_viewport_frac = frac;
        self
    }

    /// Offset from screen center (e.g. `[0.0, -80.0]` for command palette).
    pub fn with_anchor_offset(mut self, offset: [f32; 2]) -> Self {
        self.anchor_offset = offset;
        self
    }

    /// Render through egui's native modal layer, preserving the shared eparts
    /// frame and animation tokens.
    pub fn with_native_modality(mut self, native: bool) -> Self {
        self.native_modality = native;
        self
    }

    /// Override the dialog frame's inner margin in points.
    pub fn with_inner_margin(mut self, margin: f32) -> Self {
        self.inner_margin = Some(margin);
        self
    }

    /// Set the accessible name used by a native modal's accessibility tree.
    pub fn with_accessible_name(mut self, name: impl Into<String>) -> Self {
        self.accessible_name = Some(name.into());
        self
    }
}

/// Show the modal and return whether it should remain open. Only the topmost overlay
/// handles Escape and backdrop clicks; `body` can request dismissal with `true`.
pub fn modal(
    ui: &mut Ui,
    spec: &DialogSpec,
    body: impl FnOnce(&mut Ui, &DialogCtx) -> bool,
) -> bool {
    let id = egui::Id::unique(spec.id);
    let closing_id = id.with("closing");
    let is_closing = is_registered(ui.ctx(), id)
        && ui.ctx().data(|data| data.get_temp::<bool>(closing_id).unwrap_or(false));
    let response = modal_with_state(ui, spec, !is_closing, true, body);
    if response.close_requested {
        ui.ctx().data_mut(|data| data.insert_temp(closing_id, true));
    }
    response.visible
}

/// Show a modal with caller-owned open state and a dismissal policy.
///
/// `open` controls the shared entrance/exit animation. The function keeps
/// rendering while `open` is `false` until the exit transition completes, so
/// callers can safely clear their state immediately after requesting close.
/// Set `allow_dismiss` to `false` for busy workflows: Escape, backdrop clicks,
/// and body close requests are ignored while the body remains interactive (or
/// disabled by the caller).
pub fn modal_with_state(
    ui: &mut Ui,
    spec: &DialogSpec,
    open: bool,
    allow_dismiss: bool,
    body: impl FnOnce(&mut Ui, &DialogCtx) -> bool,
) -> DialogResponse {
    let t = theme(ui);
    let ctx = ui.ctx();
    let screen_rect = ctx.viewport_rect();

    let dialog_id = egui::Id::unique(spec.id);
    let anim_id = dialog_id.with("anim");
    let first_frame = !is_registered(ctx, dialog_id);
    if !open && first_frame {
        return DialogResponse::default();
    }

    let is_closing = !open;
    touch_overlay(ctx, dialog_id, OverlayLayer::Dialog);

    // Seed new animation IDs at zero; egui would otherwise snap to the target.
    let prev_focus_id = dialog_id.with("prev_focus");
    if first_frame {
        anim::animate_toward_eased(
            ctx,
            anim_id,
            0.0,
            motion::Transition {
                duration: motion::INSTANT,
                ..motion::MODAL
            },
        );
        ctx.data_mut(|data| data.remove::<bool>(dialog_id.with("closing")));
        save_focus(ctx, prev_focus_id);
    }

    // Open uses MODAL (fast rise, gentle settle); close uses the shorter
    // MODAL_EXIT, whose symmetric exit avoids DECELERATE's ghost-tail stall.
    let progress = dialog_progress(ctx, anim_id, is_closing);
    let backdrop_color = t.palette.overlay.backdrop.gamma_multiply(progress);
    let backdrop_clicked = render_backdrop(
        ui,
        ctx,
        spec,
        dialog_id,
        screen_rect,
        progress,
        backdrop_color,
        open,
        allow_dismiss,
    );

    let border_color = t.palette.border.default.gamma_multiply(progress);
    let window_bg = t.palette.surface.base.gamma_multiply(progress);
    let mut shadow = t.elevation_overlay();
    shadow.color = shadow.color.gamma_multiply(progress);

    let slide_offset = dialog_token::SLIDE_PX * (1.0 - progress);

    let effective_size = effective_size(ctx, spec);

    let inner_margin = density(ui).scale(spatial::dialog::INNER_MARGIN);
    let screen_margin = density(ui).scale(spatial::dialog::SCREEN_MARGIN);
    let frame = egui::Frame::new()
        .fill(window_bg)
        .stroke(Stroke::new(STROKE_WIDTH, border_color))
        .corner_radius(RADIUS_XL)
        .inner_margin(Margin::same(spec.inner_margin.unwrap_or(inner_margin) as i8))
        .shadow(shadow);

    let dc = DialogCtx {
        first_frame,
        progress,
        is_closing,
    };

    let (body_close, native_close) = if spec.native_modality {
        show_native_modal(
            ctx,
            spec,
            dialog_id,
            slide_offset,
            progress,
            backdrop_color,
            frame,
            effective_size,
            open,
            allow_dismiss,
            &dc,
            body,
        )
    } else {
        show_window(
            ctx,
            spec,
            effective_size,
            slide_offset,
            progress,
            frame,
            screen_margin,
            &dc,
            body,
        )
    };

    let escape_dismissed =
        !spec.native_modality && open && allow_dismiss && escape_pressed(ctx, dialog_id);
    let close_requested = open
        && allow_dismiss
        && (escape_dismissed || native_close || backdrop_clicked || body_close);

    if close_requested {
        ctx.request_repaint();
    }
    let fully_closed = is_closing && progress <= 0.0;
    if fully_closed {
        finish_close(ctx, dialog_id, prev_focus_id);
    }

    DialogResponse {
        visible: !fully_closed,
        close_requested,
    }
}

fn render_backdrop(
    ui: &Ui,
    ctx: &egui::Context,
    spec: &DialogSpec,
    dialog_id: egui::Id,
    screen_rect: egui::Rect,
    progress: f32,
    color: egui::Color32,
    open: bool,
    allow_dismiss: bool,
) -> bool {
    // Native egui modals paint and interact with their own backdrop. A manual
    // backdrop here would both double-dim the frame and compete for clicks.
    if spec.native_modality {
        return false;
    }
    ui.painter().rect_filled(screen_rect, 0.0, color);
    let backdrop_id = egui::Id::unique(spec.id).with("backdrop");
    let backdrop = ui.interact(screen_rect, backdrop_id, egui::Sense::click());
    open && allow_dismiss
        && is_topmost(ctx, dialog_id)
        && !native_popup_open(ctx)
        && backdrop.clicked()
        && progress > 0.05
}

fn show_native_modal(
    ctx: &egui::Context,
    spec: &DialogSpec,
    dialog_id: egui::Id,
    slide_offset: f32,
    progress: f32,
    backdrop_color: egui::Color32,
    frame: egui::Frame,
    effective_size: [f32; 2],
    open: bool,
    allow_dismiss: bool,
    dc: &DialogCtx,
    body: impl FnOnce(&mut Ui, &DialogCtx) -> bool,
) -> (bool, bool) {
    // Snapshot ownership before rendering the body. A child eparts popover
    // may close itself from the same pointer event; the parent must not then
    // reinterpret that event as its own backdrop dismissal.
    let overlay_topmost = is_topmost(ctx, dialog_id);
    let native_popup_before = native_popup_open(ctx);
    let mut area = egui::Modal::default_area(dialog_id).fade_in(false).anchor(
        Align2::CENTER_CENTER,
        [spec.anchor_offset[0], spec.anchor_offset[1] + slide_offset],
    );
    if let Some(name) = &spec.accessible_name {
        area = area.accessible_name(name);
    }
    let modal = egui::Modal::new(dialog_id)
        .area(area)
        .frame(frame)
        .backdrop_color(backdrop_color)
        .show(ctx, |window_ui| {
            window_ui.set_opacity(progress);
            window_ui.set_min_size(egui::vec2(effective_size[0], effective_size[1]));
            body(window_ui, dc)
        });
    let body_close = modal.inner;
    // `ModalResponse::should_close` consumes Escape. Only ask it when the
    // caller allows dismissal and no native popup owns this frame.
    let native_close = open
        && allow_dismiss
        && overlay_topmost
        && !native_popup_before
        && !native_popup_open(ctx)
        && modal.should_close();
    (body_close, native_close)
}

fn show_window(
    ctx: &egui::Context,
    spec: &DialogSpec,
    effective_size: [f32; 2],
    slide_offset: f32,
    progress: f32,
    frame: egui::Frame,
    screen_margin: f32,
    dc: &DialogCtx,
    body: impl FnOnce(&mut Ui, &DialogCtx) -> bool,
) -> (bool, bool) {
    let window = egui::Window::new(spec.id)
        .fade_in(false)
        .anchor(
            Align2::CENTER_CENTER,
            [spec.anchor_offset[0], spec.anchor_offset[1] + slide_offset],
        )
        .default_size(effective_size)
        .min_size(if spec.resizable {
            spec.min_size
        } else {
            effective_size
        })
        .resizable(spec.resizable)
        .collapsible(false)
        .title_bar(false)
        .frame(frame);
    let window = if spec.resizable {
        if let Some(max) = spec.max_size {
            window.max_size(max)
        } else {
            window
        }
    } else {
        window.max_size(effective_size)
    };
    let resp = window.show(ctx, |window_ui| {
        window_ui.set_opacity(progress);
        window_ui.set_min_width(spec.min_size[0] - 2.0 * screen_margin);
        body(window_ui, dc)
    });
    // Inner is None if the window was not shown (e.g., collapsed by area system).
    (resp.map(|r| r.inner.unwrap_or(true)).unwrap_or(true), false)
}

fn finish_close(ctx: &egui::Context, dialog_id: egui::Id, prev_focus_id: egui::Id) {
    remove_overlay(ctx, dialog_id);
    // Release the Memory lock before requesting focus.
    let saved = ctx.data_mut(|d| {
        let saved = d.get_temp::<Option<egui::Id>>(prev_focus_id).and_then(|o| o);
        d.remove::<Option<egui::Id>>(prev_focus_id);
        d.remove::<bool>(dialog_id.with("closing"));
        saved
    });
    if let Some(saved) = saved {
        ctx.memory_mut(|m| m.request_focus(saved));
    }
}

fn save_focus(ctx: &egui::Context, key: egui::Id) {
    // Read focus before writing data: both live in Memory's same RwLock.
    let focused = ctx.memory(|m| m.focused());
    ctx.data_mut(|d| d.insert_temp(key, focused));
}

fn dialog_progress(ctx: &egui::Context, anim_id: egui::Id, is_closing: bool) -> f32 {
    let transition = if is_closing {
        motion::MODAL_EXIT
    } else {
        motion::MODAL
    };
    let target = if is_closing { 0.0 } else { 1.0 };
    anim::animate_toward_eased(ctx, anim_id, target, transition)
}

fn effective_size(ctx: &egui::Context, spec: &DialogSpec<'_>) -> [f32; 2] {
    let viewport = ctx.viewport_rect().size();
    [
        spec.default_size[0]
            .min((viewport.x * spec.max_viewport_frac[0]).max(spec.min_size[0]))
            .max(spec.min_size[0]),
        spec.default_size[1]
            .min((viewport.y * spec.max_viewport_frac[1]).max(spec.min_size[1]))
            .max(spec.min_size[1]),
    ]
}

/// Renders the standard title row: heading on the left, X close button on the right.
///
/// Returns `true` if the close button was clicked.
pub fn title_row(ui: &mut Ui, title: &str) -> bool {
    title_row_with_close_label(ui, title, "Close (Esc)")
}

/// Render a title row with a caller-supplied close label/tooltip.
///
/// Keeping the label at the call site lets applications use their localized
/// action text while retaining the same accessible icon-button semantics.
pub fn title_row_with_close_label(ui: &mut Ui, title: &str, close_label: &str) -> bool {
    let t = theme(ui);
    let mut close = false;
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(title)
                .size(TextRole::Heading.size())
                .color(t.palette.text.primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(Button::icon(egui_phosphor::regular::X).with_tooltip(close_label.to_owned()))
                .clicked()
            {
                close = true;
            }
        });
    });
    close
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_spec_defaults() {
        let spec = DialogSpec::new("test_id", [400.0, 300.0]);
        assert_eq!(spec.id, "test_id");
        assert_eq!(spec.default_size, [400.0, 300.0]);
        assert_eq!(spec.min_size, [400.0, 300.0]);
        assert!(spec.max_size.is_none());
        assert!(!spec.resizable);
        assert_eq!(spec.max_viewport_frac, crate::tokens::spatial::dialog::MAX_VIEWPORT_FRAC);
        assert_eq!(spec.anchor_offset, [0.0, 0.0]);
        assert!(!spec.native_modality);
        assert!(spec.inner_margin.is_none());
        assert!(spec.accessible_name.is_none());
    }

    #[test]
    fn builder_fields() {
        let spec = DialogSpec::new("test_id", [400.0, 300.0])
            .with_min_size([200.0, 150.0])
            .with_resizable(true)
            .with_max_size([800.0, 600.0])
            .with_max_viewport_frac([0.9, 0.9])
            .with_anchor_offset([0.0, -80.0])
            .with_native_modality(true)
            .with_inner_margin(0.0)
            .with_accessible_name("Export");
        assert_eq!(spec.min_size, [200.0, 150.0]);
        assert!(spec.resizable);
        assert_eq!(spec.max_size, Some([800.0, 600.0]));
        assert_eq!(spec.max_viewport_frac, [0.9, 0.9]);
        assert_eq!(spec.anchor_offset, [0.0, -80.0]);
        assert!(spec.native_modality);
        assert_eq!(spec.inner_margin, Some(0.0));
        assert_eq!(spec.accessible_name.as_deref(), Some("Export"));
    }

    fn run_modal_frame(ctx: &egui::Context, id: &str) -> bool {
        let mut open = true;
        let _ = crate::run_ui(ctx, egui::RawInput::default(), |ui| {
            let spec = DialogSpec::new(id, [200.0, 160.0]);
            open = modal(ui, &spec, |_, _| false);
        });
        open
    }

    /// A higher-priority popover must receive Escape before the dialog.
    #[test]
    fn modal_registers_with_overlay_when_open() {
        use crate::widget::overlay::{OverlayLayer, is_topmost, push_overlay};

        let ctx = egui::Context::default();
        assert!(run_modal_frame(&ctx, "overlay_dialog"));
        let dialog_id = egui::Id::unique("overlay_dialog");
        assert!(is_topmost(&ctx, dialog_id), "open dialog should be the topmost overlay");

        let popover_id = egui::Id::unique("on_top_popover");
        push_overlay(&ctx, popover_id, OverlayLayer::Popover);
        assert!(!is_topmost(&ctx, dialog_id), "popover must outrank a dialog for Escape");
        assert!(is_topmost(&ctx, popover_id));
    }

    #[test]
    fn escape_during_entry_completes_the_exit_and_removes_the_overlay() {
        let ctx = egui::Context::default();
        let id = "interrupted_dialog";
        let frame = |time, escape| {
            let mut input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            if escape {
                input.events.push(egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let mut open = true;
            let _ = crate::run_ui(&ctx, input, |ui| {
                open = modal(ui, &DialogSpec::new(id, [200., 160.]), |_, _| false);
            });
            open
        };
        assert!(frame(0.0, false));
        assert!(frame(0.04, true));
        assert!(frame(0.05, false));
        assert!(!frame(0.16, false));
        assert!(!crate::widget::overlay::is_topmost(&ctx, egui::Id::unique(id)));
    }

    #[test]
    fn busy_native_modal_stays_visible_and_reports_dismissal_once_allowed() {
        let ctx = egui::Context::default();
        crate::set_motion_preference(&ctx, crate::MotionPreference::Reduced);
        let spec = DialogSpec::new("busy_export", [200.0, 160.0]).with_native_modality(true);
        let render = |escape, allow_dismiss, body_close| {
            let mut input = egui::RawInput::default();
            if escape {
                input.events.push(egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let mut response = DialogResponse::default();
            let _ = crate::run_ui(&ctx, input, |ui| {
                response = modal_with_state(ui, &spec, true, allow_dismiss, |_, _| body_close);
            });
            response
        };
        assert!(render(false, false, false).visible);
        let busy = render(true, false, true);
        assert!(busy.visible && !busy.close_requested);
        assert!(render(false, true, false).visible);
        let ready = render(true, true, false);
        assert!(ready.visible && ready.close_requested);
    }

    /// Escape while a Popover is topmost must not be consumed by the dialog.
    #[test]
    fn escape_gate_respects_topmost() {
        use crate::widget::overlay::{OverlayLayer, escape_pressed, is_topmost, push_overlay};

        let ctx = egui::Context::default();
        assert!(run_modal_frame(&ctx, "escape_dialog"));
        let dialog_id = egui::Id::unique("escape_dialog");

        push_overlay(&ctx, egui::Id::unique("escape_popover"), OverlayLayer::Popover);
        ctx.input_mut(|i| {
            i.events.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            });
        });

        assert!(!(is_topmost(&ctx, dialog_id) && escape_pressed(&ctx, dialog_id)));
    }
}
