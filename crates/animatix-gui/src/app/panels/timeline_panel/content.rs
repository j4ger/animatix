//! Timeline content layout, wheel navigation, and actor/property track painting.

use crate::app::preview::actor_selection::ActorSelection;
use std::collections::HashSet;

use animatix::composition::Composition;
use animatix::timeline::Timeline;
use egui::{Pos2, Rect, Stroke, Vec2};

use super::lanes::{TimelineRowCtx, actor_rows, has_open_curve};
use super::narration::ScriptReview;
use super::ruler::{render_playhead, render_range_slider, render_ruler};
use super::toolbar::review_controls;
use super::track_lanes::{render_speech_track, speech_row_count};
use super::{audio, curves, markers, review};
use crate::app::PreviewPaneState;
use crate::app::commands::{ActionQueue, Command};
use crate::app::design_tokens::semantic::timeline;
use crate::app::design_tokens::spatial::{STROKE_WIDTH, Spatial};
use crate::app::design_tokens::typography::TextRole;
use crate::app::document::timeline_diff::KeyframeId;

/// Coordinate mapping between time (seconds) and timeline horizontal pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TimelineCoords {
    pub bar_origin_x: f32,
    pub bar_width: f32,
    pub scroll_s: f64,
    pub visible_s: f64,
}

impl TimelineCoords {
    pub fn time_to_x(&self, t: f64) -> f32 {
        let frac = ((t - self.scroll_s) / self.visible_s) as f32;
        self.bar_origin_x + frac * self.bar_width
    }

    pub fn x_to_time(&self, x: f32) -> f64 {
        let frac = ((x - self.bar_origin_x) / self.bar_width).clamp(0.0, 1.0) as f64;
        self.scroll_s + frac * self.visible_s
    }
}

/// Draw loop region overlay across the given vertical bounds.
pub(crate) fn draw_loop_region(
    p: &egui::Painter,
    y_top: f32,
    y_bot: f32,
    preview: &PreviewPaneState,
    coords: &TimelineCoords,
) {
    if let (Some(ls), Some(le)) = (preview.playback.loop_start_s, preview.playback.loop_end_s)
        && le > ls
    {
        let lx = coords.time_to_x(ls);
        let rx = coords.time_to_x(le);
        if (rx - lx).abs() > 2.0 {
            p.rect_filled(
                Rect::from_min_max(Pos2::new(lx, y_top), Pos2::new(rx, y_bot)),
                0.0,
                timeline::loop_region(),
            );
        }
    }
}

pub(crate) struct TimelineContext<'a> {
    pub(crate) voiceover_history: &'a crate::app::document::narration::VoiceoverHistory,
    pub(crate) anchor_changes: &'a [Vec<crate::editor::narration::AnchorChange>],
    pub preview: &'a mut PreviewPaneState,
    pub statements: &'a [animatix_syntax::ast::Stmt],
    pub source_current: bool,
    pub named_cues: &'a [markers::TimingMarker],
    pub diagnostics: &'a [animatix_syntax::diagnostics::Diagnostic],
    pub source_epoch: crate::app::document::version::SourceEpoch,
    pub source_text: &'a str,
    pub audio_segments: &'a [animatix::timeline::AudioSegment],
    pub audio_revision: u64,
    pub timeline: Option<&'a Timeline>,
    pub composition: Option<&'a Composition>,
    pub active_scene: Option<&'a str>,
    pub commands: &'a mut ActionQueue,
    pub collapsed_actors: &'a mut HashSet<String>,
    pub expanded_properties: &'a mut HashSet<String>,
    pub selected_actors: &'a mut ActorSelection,
    /// Scene-qualified keyframe selection for read-only track inspection.
    pub selected_keyframes: &'a mut Vec<KeyframeId>,
    /// Whether the read-only actor/property track rows are expanded.
    pub tracks_expanded: &'a mut bool,
}

impl TimelineContext<'_> {
    fn authored_markers(&self, ui: &egui::Ui) -> Vec<markers::TimingMarker> {
        let mut markers = markers::review_markers(
            self.statements,
            self.timeline,
            self.composition,
            self.diagnostics,
        );
        if self.source_current {
            super::marker_source::locate_cached(ui, self.source_text, &mut markers);
        } else {
            markers.iter_mut().for_each(|marker| marker.line = None);
        }
        markers
    }
}

/// Horizontal geometry shared by every lane in one frame.
struct TimelineViewport {
    scroll_rect: Rect,
    coords: TimelineCoords,
}

impl TimelineViewport {
    fn new(ui: &egui::Ui, preview: &PreviewPaneState, sp: &Spatial, duration_s: f64) -> Self {
        let scroll_rect = ui.available_rect_before_wrap();
        let available = scroll_rect.width();
        let label_col_w = sp.timeline.label_col_width.min(available * 0.3);
        let bar_origin_x = scroll_rect.left() + label_col_w;
        let bar_width = (available - label_col_w).max(80.0);

        let zoom = preview.timeline_zoom.max(0.1);
        let visible_s = duration_s / zoom as f64;
        let max_context_s = duration_s / 0.25;
        let max_scroll = (max_context_s - visible_s).max(0.0);
        let scroll_s = preview.timeline_scroll_offset.clamp(0.0, max_scroll);

        Self {
            scroll_rect,
            coords: TimelineCoords {
                bar_origin_x,
                bar_width,
                scroll_s,
                visible_s,
            },
        }
    }
}

/// Vertical placement of the ruler, optional tracks, actor rows, and range slider.
const AUDIO_ROW_HEIGHT: f32 = 56.0;

struct TimelineSections {
    ruler_top: f32,
    ruler_bot: f32,
    scene_track_top: f32,
    scene_track_bot: f32,
    audio_top: f32,
    audio_bot: f32,
    speech_controls_top: f32,
    speech_track_top: f32,
    speech_track_bot: f32,
    actor_first_top: f32,
    range_top: f32,
    range_bot: f32,
    content_bottom: f32,
}

fn layout_sections(
    content_top: f32,
    sp: &Spatial,
    has_composition: bool,
    speech_controls_height: f32,
    transcript_rows: usize,
    has_audio: bool,
    total_track_rows: usize,
    has_loop: bool,
    curve_height: f32,
) -> TimelineSections {
    let ruler_top = content_top;
    let ruler_bot = ruler_top + sp.timeline.ruler_height;

    let scene_track_top = ruler_bot;
    let scene_track_bot = scene_track_top + sp.timeline.track_row_height;

    let audio_bot = content_top + pre_speech_height(sp, has_composition, has_audio);
    let audio_top = audio_bot - if has_audio { AUDIO_ROW_HEIGHT } else { 0.0 };
    let speech_track_top = audio_bot + speech_controls_height;
    let speech_track_bot = speech_track_top + transcript_rows as f32 * sp.timeline.track_row_height;

    let actor_first_top = speech_track_bot;
    let actor_last_bot =
        actor_first_top + total_track_rows as f32 * sp.timeline.track_row_height + curve_height;

    let range_top = actor_last_bot;
    let range_bot = range_top
        + if has_loop {
            sp.timeline.range_height
        } else {
            0.0
        };

    TimelineSections {
        ruler_top,
        ruler_bot,
        scene_track_top,
        scene_track_bot,
        audio_top,
        audio_bot,
        speech_controls_top: audio_bot,
        speech_track_top,
        speech_track_bot,
        actor_first_top,
        range_top,
        range_bot,
        content_bottom: range_bot,
    }
}

fn pre_speech_height(sp: &Spatial, has_composition: bool, has_audio: bool) -> f32 {
    sp.timeline.ruler_height
        + if has_composition {
            sp.timeline.track_row_height
        } else {
            0.0
        }
        + if has_audio { AUDIO_ROW_HEIGHT } else { 0.0 }
}

pub(crate) fn render_timeline_content(ctx: &mut TimelineContext<'_>, ui: &mut egui::Ui) {
    // Empty state when no timeline is loaded
    if ctx.timeline.is_none() && ctx.composition.is_none() {
        ctx.preview.timeline_content_height = Some(120.0);
        ui.strong(crate::app::i18n::text(ui, "gui-panel-timeline"));
        crate::app::i18n::empty_state(
            ui,
            egui_phosphor::regular::FILM_STRIP,
            "gui-timeline-empty",
            "gui-timeline-empty-help",
        );
        return;
    }

    let mut source_markers = ctx.authored_markers(ui);
    let keyframe_count = source_markers.len();
    if ctx.source_current {
        source_markers.extend_from_slice(ctx.named_cues);
    }
    let panel_id = egui::Id::unique("workbench_timeline");
    let toolbar_height = review_controls(
        ui,
        ctx.preview,
        ctx.commands,
        &source_markers,
        ctx.source_current,
        ctx.tracks_expanded,
    );
    let show_tracks = *ctx.tracks_expanded;
    egui::ScrollArea::vertical().id_salt("timeline_scroll").show(ui, |ui| {
        render_timeline_lanes(
            ctx,
            ui,
            &source_markers[..keyframe_count],
            show_tracks,
            toolbar_height,
            panel_id,
        );
    });
}

fn render_timeline_lanes(
    ctx: &mut TimelineContext<'_>,
    ui: &mut egui::Ui,
    source_markers: &[markers::TimingMarker],
    show_tracks: bool,
    toolbar_height: f32,
    panel_id: egui::Id,
) {
    let theme = eparts::theme(ui);
    let sp = crate::app::design_tokens::spatial::spatial(ui);
    let duration_s = ctx.preview.playback.duration_s.max(0.1);
    let active_scene = ctx.active_scene;
    let scene_for_selection = active_scene.map(ToOwned::to_owned);
    let shift_held = ui.input(|i| i.modifiers.shift);
    let timeline = ctx.timeline;
    let composition = ctx.composition;
    let scene_offset = composition
        .and_then(|c| active_scene.and_then(|s| c.scene_start_times.get(s)))
        .copied()
        .unwrap_or(0.0);
    let curve = curves::Control::new(ui, panel_id, active_scene);
    let viewport = TimelineViewport::new(ui, ctx.preview, &sp, duration_s);
    handle_timeline_navigation(ui, ctx.preview, &viewport.coords, duration_s);

    let has_audio = !ctx.audio_segments.is_empty();
    let controls_top =
        viewport.scroll_rect.top() + pre_speech_height(&sp, composition.is_some(), has_audio);
    let (script_track, controls_height) = show_script_controls(
        ui,
        ctx,
        source_markers,
        scene_offset,
        controls_top,
        viewport.scroll_rect,
        panel_id,
    );
    let word_rows = match script_track.detail {
        super::narration::SpeechDetail::Paragraphs => 0,
        _ => speech_row_count(timeline, script_track.detail),
    };
    let transcript_rows = word_rows + usize::from(script_track.has_script());
    let (actor_tree, extra_prop_lanes) =
        actor_rows(timeline, ctx.collapsed_actors, ctx.expanded_properties);
    let empty_tracks_note = show_tracks && actor_tree.is_empty();
    let total_track_rows = if show_tracks {
        if empty_tracks_note {
            1
        } else {
            actor_tree.len() + extra_prop_lanes
        }
    } else {
        0
    };
    let curve_height = curves::lane_height(ui.clip_rect().height() * 0.4);
    let curve_lane_h = if show_tracks
        && has_open_curve(timeline, &actor_tree, ctx.expanded_properties, &curve, theme)
    {
        curve_height
    } else {
        0.0
    };
    let sections = layout_sections(
        viewport.scroll_rect.top(),
        &sp,
        composition.is_some(),
        controls_height,
        transcript_rows,
        has_audio,
        total_track_rows,
        ctx.preview.playback.loop_start_s.is_some() && ctx.preview.playback.loop_end_s.is_some(),
        curve_lane_h,
    );

    let bottom_clearance = if script_track.has_script() || show_tracks {
        sp.base.space_4
    } else {
        0.0
    };
    let sections_height = sections.content_bottom - viewport.scroll_rect.top() + bottom_clearance;
    let min_height = if show_tracks { 120.0 } else { 72.0 };
    ctx.preview.timeline_content_height = Some(
        (toolbar_height + sections_height + sp.base.space_2)
            .ceil()
            .clamp(min_height, 420.0),
    );
    ui.allocate_space(Vec2::new(
        viewport.scroll_rect.width(),
        (sections.content_bottom + bottom_clearance - ui.cursor().min.y).max(0.0),
    ));

    render_ruler(
        ui.painter(),
        viewport.scroll_rect,
        sections.ruler_top,
        sections.ruler_bot,
        &viewport.coords,
        theme,
        &sp,
    );
    let bar = ruler_bar(&viewport, &sections);
    super::ruler::scrub_ruler(ui, bar, &viewport.coords, ctx.preview, ctx.commands, || {
        crate::app::document::timeline_keyframe_times_s(
            if composition.is_some() {
                None
            } else {
                timeline
            },
            composition,
        )
    });
    let playhead_x = viewport.coords.time_to_x(ctx.preview.playback.current_time_s());
    let env = TimelineRenderEnv {
        viewport: &viewport,
        sections: &sections,
        scene_offset,
        playhead_x,
        theme,
        sp: &sp,
    };

    render_review_tracks(
        ui,
        &env,
        composition,
        ctx.audio_segments,
        ctx.audio_revision,
        ctx.commands,
    );

    render_speech_review(
        ui,
        &env,
        &SpeechReviewInput {
            script_track: &script_track,
            timeline,
            word_rows,
            panel_id,
        },
        ctx.preview,
        ctx.commands,
    );

    if show_tracks {
        let tracks = ActorTracksView {
            actor_tree: &actor_tree,
            empty_tracks_note,
            active_scene,
            scene_for_selection: &scene_for_selection,
            shift_held,
            curve: &curve,
            curve_height,
        };
        render_actor_tracks_section(ctx, ui, &env, &tracks);
    }

    // Keep the range handles available only while looping.
    if sections.range_bot > sections.range_top {
        render_range_slider(
            ui,
            sections.range_top,
            sections.range_bot,
            viewport.scroll_rect,
            &viewport.coords,
            duration_s,
            ctx.preview,
            theme,
            &sp,
        );
    }

    render_timeline_overlays(ui, &env, source_markers, ctx.commands);
}

fn show_script_controls(
    ui: &mut egui::Ui,
    ctx: &mut TimelineContext<'_>,
    source_markers: &[markers::TimingMarker],
    scene_offset: f64,
    controls_top: f32,
    scroll_rect: Rect,
    panel_id: egui::Id,
) -> (super::narration::ReviewTrack, f32) {
    let script = ScriptReview {
        history: ctx.voiceover_history,
        source: ctx.source_text,
        anchor_changes: ctx.anchor_changes,
        current: ctx.source_current,
        epoch: ctx.source_epoch,
        revision: ctx.audio_revision,
        scene: ctx.active_scene,
        timeline: ctx.timeline,
        markers: source_markers,
        offset: scene_offset,
    };
    let mut speech_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("paragraph_controls")
            .max_rect(
                scroll_rect
                    .with_max_y(scroll_rect.bottom().max(controls_top))
                    .with_min_y(controls_top),
            )
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let script_track = script.show(&mut speech_ui, ctx.commands, panel_id);
    let controls_height = (speech_ui.min_rect().bottom() - controls_top).max(0.0);
    (script_track, controls_height)
}

struct TimelineRenderEnv<'a> {
    viewport: &'a TimelineViewport,
    sections: &'a TimelineSections,
    scene_offset: f64,
    playhead_x: f32,
    theme: eparts::Theme,
    sp: &'a Spatial,
}

struct ActorTracksView<'a> {
    actor_tree: &'a [(String, usize)],
    empty_tracks_note: bool,
    active_scene: Option<&'a str>,
    scene_for_selection: &'a Option<String>,
    shift_held: bool,
    curve: &'a curves::Control<'a>,
    curve_height: f32,
}

fn render_actor_tracks_section(
    ctx: &mut TimelineContext<'_>,
    ui: &mut egui::Ui,
    env: &TimelineRenderEnv<'_>,
    tracks: &ActorTracksView<'_>,
) {
    if tracks.empty_tracks_note {
        let note_pos = Pos2::new(
            env.viewport.scroll_rect.left() + env.sp.base.space_4,
            env.sections.actor_first_top + env.sp.timeline.track_row_height * 0.5,
        );
        ui.painter().text(
            note_pos,
            egui::Align2::LEFT_CENTER,
            crate::app::i18n::text(ui, "gui-timeline-tracks-empty"),
            TextRole::BodyS.font_id(),
            env.theme.palette.text.muted,
        );
        return;
    }

    let mut rows = TimelineRowCtx {
        timeline: ctx.timeline,
        coords: &env.viewport.coords,
        scroll_rect: env.viewport.scroll_rect,
        bar_origin_x: env.viewport.coords.bar_origin_x,
        playhead_x: env.playhead_x,
        scene_offset: env.scene_offset,
        active_scene: tracks.active_scene,
        scene_for_selection: tracks.scene_for_selection.clone(),
        shift_held: tracks.shift_held,
        theme: env.theme,
        sp: env.sp,
        preview: ctx.preview,
        collapsed_actors: ctx.collapsed_actors,
        expanded_properties: ctx.expanded_properties,
        selected_actors: ctx.selected_actors,
        selected_keyframes: ctx.selected_keyframes,
        curve: tracks.curve,
        curve_height: tracks.curve_height,
        commands: ctx.commands,
    };
    let mut current_y = env.sections.actor_first_top;
    for (track_idx, (actor_label, depth)) in tracks.actor_tree.iter().enumerate() {
        current_y = rows.render_actor_row(ui, actor_label, *depth, track_idx, current_y);
    }
}

fn render_timeline_overlays(
    ui: &mut egui::Ui,
    env: &TimelineRenderEnv<'_>,
    source_markers: &[markers::TimingMarker],
    commands: &mut ActionQueue,
) {
    render_playhead(
        ui.painter(),
        env.playhead_x,
        env.sections.ruler_top,
        env.sections.speech_controls_top,
        env.sections.speech_track_top..env.sections.content_bottom,
        &env.viewport.coords,
        env.theme,
    );

    // At coincident times, the lower-band marker hit target takes priority over scrubbing.
    markers::render_ruler_markers(
        ui,
        ruler_bar(env.viewport, env.sections),
        &env.viewport.coords,
        source_markers,
        commands,
    );

    // Continue the track-name gutter below the final track.
    if env.sections.content_bottom < env.viewport.scroll_rect.bottom() {
        let gutter = Rect::from_min_max(
            Pos2::new(env.viewport.scroll_rect.left(), env.sections.content_bottom),
            Pos2::new(env.viewport.coords.bar_origin_x, env.viewport.scroll_rect.bottom()),
        );
        ui.painter().rect_filled(gutter, 0.0, env.theme.palette.surface.base);
        let edge = gutter.right();
        ui.painter().line_segment(
            [
                Pos2::new(edge, gutter.top()),
                Pos2::new(edge, gutter.bottom()),
            ],
            Stroke::new(STROKE_WIDTH, env.theme.palette.border.default),
        );
    }
}

struct SpeechReviewInput<'a> {
    script_track: &'a super::narration::ReviewTrack,
    timeline: Option<&'a Timeline>,
    word_rows: usize,
    panel_id: egui::Id,
}

fn render_speech_review(
    ui: &mut egui::Ui,
    env: &TimelineRenderEnv<'_>,
    speech: &SpeechReviewInput<'_>,
    preview: &mut PreviewPaneState,
    commands: &mut ActionQueue,
) {
    let word_top = if speech.script_track.has_script() {
        let bottom = env.sections.speech_track_top + env.sp.timeline.track_row_height;
        let rect = Rect::from_min_max(
            Pos2::new(env.viewport.scroll_rect.left(), env.sections.speech_track_top),
            Pos2::new(env.viewport.scroll_rect.right(), bottom),
        );
        speech
            .script_track
            .draw(ui, rect, &env.viewport.coords, env.scene_offset, commands);
        bottom
    } else {
        env.sections.speech_track_top
    };
    if speech.word_rows > 0 {
        render_speech_track(
            ui,
            speech.timeline,
            speech.script_track.detail,
            word_top,
            env.sections.speech_track_bot,
            env.viewport.scroll_rect,
            &env.viewport.coords,
            preview,
            commands,
            env.scene_offset,
            speech.panel_id,
            env.theme,
            env.sp,
        );
    }
}

fn render_review_tracks(
    ui: &mut egui::Ui,
    env: &TimelineRenderEnv<'_>,
    composition: Option<&Composition>,
    audio_segments: &[animatix::timeline::AudioSegment],
    audio_revision: u64,
    commands: &mut ActionQueue,
) {
    if let Some(comp) = composition {
        review::scene_track(
            ui,
            comp,
            env.viewport.scroll_rect,
            env.sections.scene_track_top,
            env.sections.scene_track_bot,
            &env.viewport.coords,
            commands,
        );
    }
    render_audio_lane(ui, env.viewport, env.sections, audio_segments, audio_revision, commands);
}

fn render_audio_lane(
    ui: &mut egui::Ui,
    viewport: &TimelineViewport,
    sections: &TimelineSections,
    segments: &[animatix::timeline::AudioSegment],
    revision: u64,
    commands: &mut ActionQueue,
) {
    if segments.is_empty() {
        return;
    }
    let rect = Rect::from_min_max(
        Pos2::new(viewport.scroll_rect.left(), sections.audio_top),
        Pos2::new(viewport.scroll_rect.right(), sections.audio_bot),
    );
    if let Some(time) = audio::render_audio_track(ui, rect, &viewport.coords, segments, revision) {
        commands.push_back(Command::ScrubTo(time).into());
    }
}

fn ruler_bar(viewport: &TimelineViewport, sections: &TimelineSections) -> Rect {
    Rect::from_min_max(
        Pos2::new(viewport.coords.bar_origin_x, sections.ruler_top),
        Pos2::new(viewport.scroll_rect.right(), sections.ruler_bot),
    )
}

/// Wheel navigation: ctrl/cmd zooms around the cursor, plain horizontal wheel pans.
fn handle_timeline_navigation(
    ui: &mut egui::Ui,
    preview: &mut PreviewPaneState,
    coords: &TimelineCoords,
    duration_s: f64,
) {
    if !ui.rect_contains_pointer(ui.clip_rect()) {
        return;
    }

    let modifiers = ui.input(|i| i.modifiers);
    let wheel = ui.input(|i| i.smooth_scroll_delta);
    let zoom_factor = ui.input(|i| i.zoom_delta());
    let ctrl_or_cmd = modifiers.ctrl || modifiers.command;
    let max_context_s = duration_s / 0.25;
    let max_scroll = (max_context_s - coords.visible_s).max(0.0);

    if ctrl_or_cmd && zoom_factor.is_finite() && zoom_factor > 0.0 && zoom_factor != 1.0 {
        let old_zoom = preview.timeline_zoom;
        let new_zoom = (old_zoom * zoom_factor).clamp(0.25, 8.0);
        if (new_zoom - old_zoom).abs() > 0.001 {
            if let Some(cursor) = ui.ctx().input(|i| i.pointer.latest_pos()) {
                let cursor_time = if cursor.x >= coords.bar_origin_x
                    && cursor.x <= coords.bar_origin_x + coords.bar_width
                {
                    let frac = ((cursor.x - coords.bar_origin_x) / coords.bar_width).clamp(0.0, 1.0)
                        as f64;
                    coords.scroll_s + frac * coords.visible_s
                } else if cursor.x < coords.bar_origin_x {
                    coords.scroll_s
                } else {
                    coords.scroll_s + coords.visible_s
                };
                let new_visible = duration_s / new_zoom as f64;
                let new_max_scroll = (max_context_s - new_visible).max(0.0);
                let frac =
                    ((cursor.x - coords.bar_origin_x) / coords.bar_width).clamp(0.0, 1.0) as f64;
                preview.timeline_scroll_offset =
                    (cursor_time - frac * new_visible).clamp(0.0, new_max_scroll);
            }
            preview.timeline_zoom = new_zoom;
        }
        ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
    } else if !ctrl_or_cmd && wheel.x.abs() > 0.0 {
        let delta_s = wheel.x as f64 / coords.bar_width as f64 * coords.visible_s;
        let new_scroll = (coords.scroll_s - delta_s).clamp(0.0, max_scroll);
        if (new_scroll - coords.scroll_s).abs() > 0.001 {
            preview.timeline_scroll_offset = new_scroll;
        }
        ui.input_mut(|i| i.smooth_scroll_delta.x = 0.0);
    }
}

#[cfg(test)]
#[path = "content_tests.rs"]
mod tests;
