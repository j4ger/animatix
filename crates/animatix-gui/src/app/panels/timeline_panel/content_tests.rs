use super::*;
use crate::app::document::narration::VoiceoverHistory;
use crate::app::document::version::SourceEpoch;
use animatix::timeline::{SceneDimensions, Timeline};

#[test]
fn timeline_height_is_compact_when_collapsed_and_expands_with_tracks() {
    let timeline = crate::app::panels::curve_plot::two_actor_timeline();
    let ctx = egui::Context::default();
    crate::fonts::install_fonts(&ctx);
    let theme = eparts::Theme::dark();
    eparts::HostSetup::new(theme, true, eparts::Density::Default, eparts::MotionPreference::Full)
        .apply(&ctx);

    let mut preview = PreviewPaneState::new(
        2.0,
        SceneDimensions {
            width: 640,
            height: 360,
        },
    );
    let voiceover = VoiceoverHistory::default();
    let mut collapsed = HashSet::new();
    let mut expanded = HashSet::new();
    let mut selected_actors = ActorSelection::default();
    let mut selected_keyframes = Vec::new();
    let mut commands = ActionQueue::new();
    let mut tracks_expanded = false;

    let mut run = |tracks: &mut bool| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 220.0))),
                ..Default::default()
            },
            |ui| {
                let mut tl_ctx = TimelineContext {
                    voiceover_history: &voiceover,
                    anchor_changes: &[],
                    preview: &mut preview,
                    statements: &[],
                    source_current: true,
                    named_cues: &[],
                    diagnostics: &[],
                    source_epoch: SourceEpoch::initial(),
                    source_text: "",
                    audio_segments: &[],
                    audio_revision: 0,
                    timeline: Some(&timeline),
                    composition: None,
                    active_scene: None,
                    commands: &mut commands,
                    collapsed_actors: &mut collapsed,
                    expanded_properties: &mut expanded,
                    selected_actors: &mut selected_actors,
                    selected_keyframes: &mut selected_keyframes,
                    tracks_expanded: tracks,
                };
                render_timeline_content(&mut tl_ctx, ui);
            },
        );
        out.textures_delta.clear();
        preview.timeline_content_height.unwrap()
    };

    let collapsed_h = run(&mut tracks_expanded);
    assert!(collapsed_h <= 80.0, "collapsed timeline should stay compact: {collapsed_h}");

    tracks_expanded = true;
    let expanded_h = run(&mut tracks_expanded);
    assert!(
        expanded_h >= 120.0 && expanded_h > collapsed_h,
        "expanded timeline ({expanded_h}) should grow beyond collapsed ({collapsed_h})"
    );
}

#[test]
fn expanded_empty_scene_renders_empty_tracks_note() {
    let timeline = Timeline::new();
    let ctx = egui::Context::default();
    crate::fonts::install_fonts(&ctx);
    eparts::HostSetup::new(
        eparts::Theme::dark(),
        true,
        eparts::Density::Default,
        eparts::MotionPreference::Full,
    )
    .apply(&ctx);

    let mut preview = PreviewPaneState::new(
        2.0,
        SceneDimensions {
            width: 640,
            height: 360,
        },
    );
    let voiceover = VoiceoverHistory::default();
    let mut collapsed = HashSet::new();
    let mut expanded = HashSet::new();
    let mut selected_actors = ActorSelection::default();
    let mut selected_keyframes = Vec::new();
    let mut commands = ActionQueue::new();
    let mut tracks_expanded = true;

    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 220.0))),
            ..Default::default()
        },
        |ui| {
            let mut tl_ctx = TimelineContext {
                voiceover_history: &voiceover,
                anchor_changes: &[],
                preview: &mut preview,
                statements: &[],
                source_current: true,
                named_cues: &[],
                diagnostics: &[],
                source_epoch: SourceEpoch::initial(),
                source_text: "",
                audio_segments: &[],
                audio_revision: 0,
                timeline: Some(&timeline),
                composition: None,
                active_scene: None,
                commands: &mut commands,
                collapsed_actors: &mut collapsed,
                expanded_properties: &mut expanded,
                selected_actors: &mut selected_actors,
                selected_keyframes: &mut selected_keyframes,
                tracks_expanded: &mut tracks_expanded,
            };
            render_timeline_content(&mut tl_ctx, ui);
        },
    );
    out.textures_delta.clear();
    assert_eq!(preview.timeline_content_height, Some(120.0));
    let empty_text = crate::app::i18n::text_for(
        crate::app::i18n::Language::English,
        "gui-timeline-tracks-empty",
    );
    let has_note = out.shapes.iter().any(|clipped| match &clipped.shape {
        egui::Shape::Text(t) => t.galley.text().contains(&empty_text),
        egui::Shape::Vec(v) => v
            .iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text().contains(&empty_text))),
        _ => false,
    });
    assert!(has_note, "expected empty tracks hint `{empty_text}`");
}

#[test]
fn narration_controls_align_left_gutter_and_add_bottom_clearance() {
    let timeline = crate::app::panels::curve_plot::two_actor_timeline();
    let ctx = egui::Context::default();
    crate::fonts::install_fonts(&ctx);
    eparts::HostSetup::new(
        eparts::Theme::dark(),
        true,
        eparts::Density::Default,
        eparts::MotionPreference::Full,
    )
    .apply(&ctx);

    let mut preview = PreviewPaneState::new(
        2.0,
        SceneDimensions {
            width: 640,
            height: 360,
        },
    );
    let voiceover = VoiceoverHistory::default();
    let mut collapsed = HashSet::new();
    let mut expanded = HashSet::new();
    let mut selected_actors = ActorSelection::default();
    let mut selected_keyframes = Vec::new();
    let mut commands = ActionQueue::new();
    let mut tracks_expanded = false;
    let source = "/// Opening narration paragraph.
#0s
  box: Rect
";

    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 220.0))),
            ..Default::default()
        },
        |ui| {
            let mut tl_ctx = TimelineContext {
                voiceover_history: &voiceover,
                anchor_changes: &[],
                preview: &mut preview,
                statements: &[],
                source_current: true,
                named_cues: &[],
                diagnostics: &[],
                source_epoch: SourceEpoch::initial(),
                source_text: source,
                audio_segments: &[],
                audio_revision: 0,
                timeline: Some(&timeline),
                composition: None,
                active_scene: None,
                commands: &mut commands,
                collapsed_actors: &mut collapsed,
                expanded_properties: &mut expanded,
                selected_actors: &mut selected_actors,
                selected_keyframes: &mut selected_keyframes,
                tracks_expanded: &mut tracks_expanded,
            };
            render_timeline_content(&mut tl_ctx, ui);
        },
    );
    out.textures_delta.clear();

    let narration_title =
        crate::app::i18n::text_for(crate::app::i18n::Language::English, "gui-narration-title");
    let paragraphs_label =
        crate::app::i18n::text_for(crate::app::i18n::Language::English, "gui-timeline-paragraphs");
    let mut narration_x = None;
    let mut paragraphs_x = None;
    fn scan(
        shape: &egui::Shape,
        narration_title: &str,
        paragraphs_label: &str,
        narration_x: &mut Option<f32>,
        paragraphs_x: &mut Option<f32>,
    ) {
        match shape {
            egui::Shape::Text(t) => {
                if t.galley.text() == narration_title {
                    *narration_x = Some(t.pos.x);
                } else if t.galley.text() == paragraphs_label {
                    *paragraphs_x = Some(t.pos.x);
                }
            },
            egui::Shape::Vec(v) => {
                for s in v {
                    scan(s, narration_title, paragraphs_label, narration_x, paragraphs_x);
                }
            },
            _ => {},
        }
    }
    for clipped in &out.shapes {
        scan(
            &clipped.shape,
            &narration_title,
            &paragraphs_label,
            &mut narration_x,
            &mut paragraphs_x,
        );
    }
    let nx = narration_x.expect("Narration label painted");
    let px = paragraphs_x.expect("Paragraphs label painted");
    assert!((nx - px).abs() <= 1.0, "Narration ({nx}) should align with Paragraphs ({px})");
    assert!(nx >= 7.5, "Narration label should have left gutter padding: {nx}");
}

#[test]
fn timeline_height_reports_docked_height_and_zero_when_hidden() {
    let mut tree =
        crate::app::persistence::build_tree_for(crate::app::LayoutPreset::Animate, 900.0, 700.0);
    let h = crate::app::persistence::timeline_height(&tree, 630.0);
    assert!(h > 50.0 && h < 630.0, "expected visible timeline height, got {h}");

    crate::app::persistence::set_pane_visible(&mut tree, crate::app::WorkspaceTab::Timeline, false);
    assert_eq!(crate::app::persistence::timeline_height(&tree, 630.0), 0.0);
}
