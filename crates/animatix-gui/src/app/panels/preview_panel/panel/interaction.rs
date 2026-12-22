//! Preview panel body.

use super::hud::*;
use super::*;

#[derive(Clone, Copy)]
pub(super) enum GuideLine {
    Horizontal(f32),
    Vertical(f32),
}

pub(super) fn draw_guides(
    ctx: &PreviewContext<'_>,
    ui: &egui::Ui,
    preview_rect: egui::Rect,
    theme: &eparts::Theme,
    in_progress: Option<GuideLine>,
) {
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(preview_rect));
    let stroke = egui::Stroke::new(STROKE_WIDTH, theme.palette.status.warning);
    let paint = |guide| {
        use egui::pos2;
        match guide {
            GuideLine::Horizontal(y) => {
                let p = ctx.preview_scene_to_screen(preview_rect, kurbo::Point::new(0.0, y as f64));
                if preview_rect.y_range().contains(p.y) {
                    painter.line_segment(
                        [
                            pos2(preview_rect.left(), p.y),
                            pos2(preview_rect.right(), p.y),
                        ],
                        stroke,
                    );
                }
            },
            GuideLine::Vertical(x) => {
                let p = ctx.preview_scene_to_screen(preview_rect, kurbo::Point::new(x as f64, 0.0));
                if preview_rect.x_range().contains(p.x) {
                    painter.line_segment(
                        [
                            pos2(p.x, preview_rect.top()),
                            pos2(p.x, preview_rect.bottom()),
                        ],
                        stroke,
                    );
                }
            },
        }
    };
    if ctx.preview.overlay.show_guides {
        for &y in &ctx.preview.guides.horizontal_guides {
            paint(GuideLine::Horizontal(y));
        }
        for &x in &ctx.preview.guides.vertical_guides {
            paint(GuideLine::Vertical(x));
        }
    }
    // A ruler drag previews its placement even when existing guides are hidden.
    if let Some(guide) = in_progress {
        paint(guide);
    }
}

pub(super) fn handle_scroll_zoom(
    ctx: &mut PreviewContext<'_>,
    ui: &mut egui::Ui,
    preview_rect: egui::Rect,
    response: &egui::Response,
) {
    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta);
        if scroll.y != 0.0 {
            let zoom_factor = (scroll.y * 0.001).clamp(-4.0, 4.0).exp();
            let prev_zoom = ctx.preview.viewport.preview_zoom;
            let new_zoom = (prev_zoom * zoom_factor).clamp(preview_spatial::MIN_ZOOM, 10.0);
            if new_zoom == prev_zoom {
                return;
            }
            if let Some(cursor) = ui.ctx().input(|i| i.pointer.latest_pos()) {
                if preview_rect.contains(cursor) {
                    let scene_at_cursor = ctx.preview_screen_to_scene(preview_rect, cursor);
                    let rel = cursor - preview_rect.center();
                    ctx.preview.viewport.preview_zoom = new_zoom;
                    let tx = preview::PreviewTransform::new(
                        ctx.scene_dimensions,
                        preview_rect,
                        new_zoom,
                        Vec2::ZERO,
                    );
                    let (new_scale, _) = tx.scale();
                    let new_pan = Vec2::new(
                        (scene_at_cursor.x - rel.x as f64 * new_scale) as f32,
                        (scene_at_cursor.y - rel.y as f64 * new_scale) as f32,
                    );
                    ctx.preview.viewport.preview_pan = ctx.clamp_pan(new_pan, preview_rect);
                    ctx.preview.status = crate::app::i18n::StatusText::message(
                        "gui-preview-zoom-percent",
                        [("zoom", format!("{:.0}", ctx.preview.viewport.preview_zoom * 100.0))],
                    );
                }
            } else {
                ctx.preview.viewport.preview_zoom = new_zoom;
                ctx.preview.status = crate::app::i18n::StatusText::message(
                    "gui-preview-zoom-percent",
                    [("zoom", format!("{:.0}", ctx.preview.viewport.preview_zoom * 100.0))],
                );
            }
        }
    }
}

pub(super) fn handle_middle_click_pan(
    ctx: &mut PreviewContext<'_>,
    ui: &mut egui::Ui,
    preview_rect: egui::Rect,
) {
    if ui.input(|i| i.pointer.middle_down())
        && let Some(mouse) = ui.ctx().input(|i| i.pointer.latest_pos())
        && preview_rect.contains(mouse)
    {
        let delta = ui.input(|i| i.pointer.delta());
        if delta != Vec2::ZERO {
            let tx = preview::PreviewTransform::new(
                ctx.scene_dimensions,
                preview_rect,
                ctx.preview.viewport.preview_zoom,
                Vec2::ZERO,
            );
            let (scale, _) = tx.scale();
            let new_pan = Vec2::new(
                ctx.preview.viewport.preview_pan.x - delta.x * scale as f32,
                ctx.preview.viewport.preview_pan.y - delta.y * scale as f32,
            );
            ctx.preview.viewport.preview_pan = ctx.clamp_pan(new_pan, preview_rect);
        }
    }

    // Clear snap lines from previous frame
}

pub(super) fn clear_frame_snap_state(ctx: &mut PreviewContext<'_>) {
    ctx.preview.snap.snap_lines_h.clear();
    ctx.preview.snap.snap_lines_v.clear();
    ctx.preview.snap.snap_line_color = None;
    ctx.preview.snap.snap_hud_label = None;
}

pub(super) fn handle_canvas_interaction(
    ctx: &mut PreviewContext<'_>,
    ui: &mut egui::Ui,
    preview_rect: egui::Rect,
    response: &egui::Response,
    is_dragging: bool,
) {
    let wants_keyboard = ui.ctx().egui_wants_keyboard_input();
    let t_held = !wants_keyboard
        && ui.input(|i| {
            i.modifiers.is_none() && (i.key_pressed(egui::Key::T) || i.key_down(egui::Key::T))
        });

    let all_kf = if t_held {
        let scene_offset = ctx.scene_offset_s();
        let mut all_kf: Vec<f64> = if let Some(tl) = ctx.timeline {
            tl.world()
                .root_entities()
                .iter()
                .copied()
                .flat_map(|id| {
                    animatix::timeline::collect_all_keyframe_times(
                        id,
                        tl.world().effects(id),
                        tl.world(),
                    )
                })
                .map(|local_t| local_t + scene_offset)
                .collect()
        } else {
            Vec::new()
        };
        all_kf.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        all_kf.dedup_by(|a, b| (*a - *b).abs() < 0.001);
        all_kf
    } else {
        Vec::new()
    };
    if let Some(new_time) = ctx.preview.time_lens.update_and_show(
        ui,
        ctx.preview.playback.current_time_s(),
        ctx.preview.playback.duration_s,
        &all_kf,
    ) {
        ctx.commands.push_back(Command::ScrubTo(new_time).into());
    }

    crate::app::preview::gesture_router::GestureRouter::handle_review_gestures(
        ctx,
        ui,
        preview_rect,
        response,
    );

    let pointer_pos =
        ui.ctx().input(|i| i.pointer.latest_pos()).filter(|p| preview_rect.contains(*p));
    let scene_dimensions = ctx.scene_dimensions;
    let zoom = ctx.preview.viewport.preview_zoom;
    let pan = ctx.preview.viewport.preview_pan;
    let screen_to_scene = {
        let tx = preview::PreviewTransform::new(scene_dimensions, preview_rect, zoom, pan);
        move |screen: egui::Pos2| tx.screen_to_scene(screen)
    };

    // Hover a moving frame on pointer input. Click and marquee resolve their
    // own coverage against the displayed time, including during playback.
    let hover = !ctx.preview.playback.is_playing
        || ctx.hit_regions.deferred_spatial_time().is_none()
        || ui.input(|input| input.pointer.delta() != egui::Vec2::ZERO);
    if !ctx.selection.context_menu_open && hover {
        let spatial_hits = pointer_pos
            .filter(|_| !is_dragging)
            .and_then(|point| ctx.spatial_hits_at(Some(screen_to_scene(point))));
        selection::update_hover(
            ctx.selection,
            spatial_hits.as_ref().unwrap_or(ctx.hit_regions),
            pointer_pos,
            screen_to_scene,
            is_dragging,
        );
    } else {
        ctx.selection.hovered_actor = None;
    }

    ctx.handle_preview_selection(ui, preview_rect, response);
    if ctx.selection.hovered_actor.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ctx.render_preview_overlays(ui, preview_rect);
}

pub(super) fn handle_presentation_input(
    ctx: &mut PreviewContext<'_>,
    ui: &mut egui::Ui,
    preview_rect: egui::Rect,
    response: &egui::Response,
) {
    if response.clicked() {
        ctx.commands.push_back(Command::StepNext.into());
    } else if response.secondary_clicked() {
        ctx.commands.push_back(Command::StepPrevious.into());
    }
    presentation_hud_ui(ctx, ui, preview_rect);
}

pub(super) fn handle_file_drop(
    ctx: &mut PreviewContext<'_>,
    ui: &mut egui::Ui,
    _preview_rect: egui::Rect,
    response: &egui::Response,
) {
    if response.hovered() {
        for file in ui.input(|i| i.raw.dropped_files.clone()) {
            let path = file.path().to_path_buf();
            if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("amx")) {
                ctx.commands.push_back(Command::OpenFile(path).into());
            } else {
                ctx.preview.status =
                    crate::app::i18n::StatusText::message("gui-preview-add-media-source", []);
            }
        }
    }
}
