//! Actor and property track rows inside the timeline panel.

use std::collections::HashSet;

use animatix::timeline::{EntityId, Timeline};
use egui::{Pos2, Rect, Stroke};

use super::content::{TimelineCoords, draw_loop_region};
use super::curves;
use super::keyframes::{self, KeyframeRenderCtx};
use super::track_lanes::{property_group_color, property_group_for_prop, render_action_blocks};
use super::track_tree::{
    ActorRowHeaderLayout, build_actor_tree, render_actor_row_header, render_property_row_header,
};
use crate::app::PreviewPaneState;
use crate::app::commands::ActionQueue;
use crate::app::design_tokens::spatial::{STROKE_WIDTH, Spatial};
use crate::app::document::timeline_diff::{KeyframeId, collect_property_lanes};
use crate::app::preview::actor_selection::ActorSelection;

/// Per-frame state shared by actor rows and property lanes.
pub(super) struct TimelineRowCtx<'a> {
    pub(super) timeline: Option<&'a Timeline>,
    pub(super) coords: &'a TimelineCoords,
    pub(super) scroll_rect: Rect,
    pub(super) bar_origin_x: f32,
    pub(super) playhead_x: f32,
    pub(super) scene_offset: f64,
    pub(super) active_scene: Option<&'a str>,
    pub(super) scene_for_selection: Option<String>,
    pub(super) shift_held: bool,
    pub(super) theme: eparts::Theme,
    pub(super) sp: &'a Spatial,
    pub(super) preview: &'a PreviewPaneState,
    pub(super) collapsed_actors: &'a mut HashSet<String>,
    pub(super) expanded_properties: &'a mut HashSet<String>,
    pub(super) selected_actors: &'a mut ActorSelection,
    pub(super) selected_keyframes: &'a mut Vec<KeyframeId>,
    pub(super) curve: &'a curves::Control<'a>,
    pub(super) curve_height: f32,
    pub(super) commands: &'a mut ActionQueue,
}

impl TimelineRowCtx<'_> {
    fn keyframe_ctx(&mut self) -> KeyframeRenderCtx<'_> {
        KeyframeRenderCtx {
            coords: self.coords,
            preview: self.preview,
            active_scene: self.active_scene,
            scene_offset: self.scene_offset,
            scene_for_selection: self.scene_for_selection.clone(),
            selected_keyframes: &mut *self.selected_keyframes,
            shift_held: self.shift_held,
            theme: self.theme,
        }
    }

    /// Draw one actor's header, action blocks, keyframe row, and property
    /// lanes. Returns the y coordinate immediately below the last lane.
    pub(super) fn render_actor_row(
        &mut self,
        ui: &mut egui::Ui,
        actor_label: &str,
        depth: usize,
        track_idx: usize,
        at_top: f32,
    ) -> f32 {
        let timeline = self.timeline;
        let at_bot = at_top + self.sp.timeline.track_row_height;
        let is_collapsed = self.collapsed_actors.contains(actor_label);
        let has_children = timeline.is_some_and(|tl| tl.child_labels(actor_label).next().is_some());
        let is_selected = self.selected_actors.contains(self.active_scene, actor_label);
        let prop_expanded = self.expanded_properties.contains(actor_label);

        let header_layout = ActorRowHeaderLayout {
            scene: self.active_scene,
            actor_label,
            depth,
            track_idx,
            at_top,
            at_bot,
            scroll_rect: self.scroll_rect,
            bar_origin_x: self.bar_origin_x,
            is_selected,
            is_collapsed,
            has_children,
            prop_expanded,
        };
        render_actor_row_header(
            ui,
            &header_layout,
            &mut *self.collapsed_actors,
            &mut *self.expanded_properties,
            &mut *self.selected_actors,
            self.theme,
            self.sp,
        );

        let bar_area = Rect::from_min_max(
            Pos2::new(self.bar_origin_x, at_top),
            Pos2::new(self.scroll_rect.right(), at_bot),
        );

        if let Some(tl) = timeline {
            render_action_blocks(
                ui,
                tl,
                actor_label,
                track_idx,
                bar_area,
                self.coords,
                self.scene_offset,
                self.theme,
            );
        }

        if let Some(tl) = timeline
            && let Some(id) = tl.get_entity_id(actor_label)
        {
            let mut kf_ctx = self.keyframe_ctx();
            keyframes::render_actor_keyframes(
                ui,
                tl.world().geometry(id),
                tl.world().style(id),
                tl.world().shape_or_default(id),
                tl.world().text_or_default(id),
                actor_label,
                track_idx,
                bar_area,
                &mut kf_ctx,
            );
        }

        draw_loop_region(
            ui.painter(),
            bar_area.top(),
            bar_area.bottom(),
            self.preview,
            self.coords,
        );

        self.draw_track_guides(ui, bar_area, at_bot);
        let mut current_y = at_bot;

        if self.expanded_properties.contains(actor_label)
            && let Some(tl) = timeline
            && let Some(id) = tl.get_entity_id(actor_label)
        {
            current_y =
                self.render_property_lanes(ui, tl, id, actor_label, depth, track_idx, current_y);
        }

        current_y
    }

    /// Per-property lanes for one expanded actor. Returns the y below the last lane.
    fn render_property_lanes(
        &mut self,
        ui: &mut egui::Ui,
        timeline: &Timeline,
        id: EntityId,
        actor_label: &str,
        depth: usize,
        track_idx: usize,
        start_y: f32,
    ) -> f32 {
        let prop_lanes = collect_actor_lanes(timeline, id);
        let mut current_y = start_y;
        let channels = curves::collect(timeline, actor_label, self.theme);

        for (prop_name, kf_times) in &prop_lanes {
            let prop_top = current_y;
            let prop_bot = prop_top + self.sp.timeline.track_row_height;
            let group = property_group_for_prop(prop_name);
            let group_col = group
                .map(|g| property_group_color(g, self.theme))
                .unwrap_or(self.theme.palette.status.warning);

            let options = curves::property_channels(&channels, prop_name);
            let open = self.curve.active(actor_label, prop_name);
            if render_property_row_header(
                ui,
                prop_name,
                depth,
                track_idx,
                prop_top,
                prop_bot,
                self.scroll_rect,
                self.bar_origin_x,
                group_col,
                self.theme,
                self.sp,
                (!options.is_empty()).then_some(open.is_some()),
            ) && let Some(first) = options.first()
            {
                self.curve.toggle(ui, actor_label, prop_name, &first.base_label);
            }

            let prop_bar_area = Rect::from_min_max(
                Pos2::new(self.bar_origin_x, prop_top),
                Pos2::new(self.scroll_rect.right(), prop_bot),
            );

            if !kf_times.is_empty() {
                let mut kf_ctx = self.keyframe_ctx();
                keyframes::render_property_keyframes(
                    ui,
                    kf_times,
                    actor_label,
                    prop_name,
                    track_idx,
                    prop_bar_area,
                    group,
                    &mut kf_ctx,
                );
            }

            draw_loop_region(
                ui.painter(),
                prop_bar_area.top(),
                prop_bar_area.bottom(),
                self.preview,
                self.coords,
            );
            self.draw_track_guides(ui, prop_bar_area, prop_bot);
            current_y = prop_bot;
            if let Some(active) = open
                && let Some(channel) = options
                    .iter()
                    .copied()
                    .find(|c| c.base_label == active)
                    .or_else(|| options.first().copied())
            {
                current_y += self
                    .draw_curve_row(ui, timeline, prop_top, prop_bot, prop_name, channel, &options);
            }
        }

        current_y
    }

    fn draw_curve_row(
        &mut self,
        ui: &mut egui::Ui,
        timeline: &Timeline,
        prop_top: f32,
        prop_bot: f32,
        property: &str,
        channel: &crate::app::panels::curve_plot::CurveChannel,
        options: &[&crate::app::panels::curve_plot::CurveChannel],
    ) -> f32 {
        let rect = Rect::from_min_max(
            Pos2::new(self.scroll_rect.left(), prop_bot),
            Pos2::new(self.scroll_rect.right(), prop_bot + self.curve_height),
        );
        let gutter = Rect::from_min_max(rect.min, Pos2::new(self.bar_origin_x, rect.bottom()));
        curves::lane(
            ui,
            rect,
            self.coords,
            &channel.trace(timeline),
            self.scene_offset,
            self.preview,
            self.commands,
            options.len() > 1 && gutter.width() >= 28.0,
        );
        if ui.is_rect_visible(rect) {
            self.curve.choose_channel(ui, gutter, property, channel, options);
        }
        let with_header = Rect::from_min_max(Pos2::new(rect.left(), prop_top), rect.max);
        self.curve.reveal(ui, with_header);
        self.curve_height
    }

    /// Per-row playhead tick and the separator below the row.
    fn draw_track_guides(&self, ui: &egui::Ui, bar_area: Rect, separator_y: f32) {
        ui.painter().line_segment(
            [
                Pos2::new(self.playhead_x, bar_area.top()),
                Pos2::new(self.playhead_x, bar_area.bottom()),
            ],
            Stroke::new(STROKE_WIDTH, self.theme.palette.text.faint),
        );
        ui.painter().line_segment(
            [
                Pos2::new(self.scroll_rect.left(), separator_y),
                Pos2::new(self.scroll_rect.right(), separator_y),
            ],
            Stroke::new(STROKE_WIDTH, self.theme.palette.border.default),
        );
    }
}

/// Actor tree plus the number of expanded property lanes beneath it.
pub(super) fn actor_rows(
    timeline: Option<&Timeline>,
    collapsed_actors: &HashSet<String>,
    expanded_properties: &HashSet<String>,
) -> (Vec<(String, usize)>, usize) {
    let actor_tree: Vec<(String, usize)> =
        timeline.map(|tl| build_actor_tree(tl, collapsed_actors)).unwrap_or_default();

    let mut extra_prop_lanes = 0usize;
    if let Some(tl) = timeline {
        for (actor_label, _) in &actor_tree {
            if expanded_properties.contains(actor_label)
                && let Some(id) = tl.get_entity_id(actor_label)
            {
                extra_prop_lanes += collect_actor_lanes(tl, id).len();
            }
        }
    }

    (actor_tree, extra_prop_lanes)
}

pub(super) fn has_open_curve(
    timeline: Option<&Timeline>,
    actors: &[(String, usize)],
    expanded: &HashSet<String>,
    control: &curves::Control<'_>,
    theme: eparts::Theme,
) -> bool {
    let Some((actor, property)) = control.owner() else {
        return false;
    };
    let Some(timeline) = timeline else {
        return false;
    };
    if !expanded.contains(actor) || !actors.iter().any(|(label, _)| label == actor) {
        return false;
    }
    let Some(id) = timeline.get_entity_id(actor) else {
        return false;
    };
    collect_actor_lanes(timeline, id).iter().any(|(name, _)| name == property)
        && !curves::property_channels(&curves::collect(timeline, actor, theme), property).is_empty()
}

pub(super) fn collect_actor_lanes(timeline: &Timeline, id: EntityId) -> Vec<(String, Vec<u64>)> {
    collect_property_lanes(
        timeline.world(),
        id,
        timeline.world().geometry(id),
        timeline.world().style(id),
        timeline.world().shape_or_default(id),
        timeline.world().text_or_default(id),
        None,
    )
}

#[cfg(test)]
#[path = "row_tests.rs"]
mod row_tests;
