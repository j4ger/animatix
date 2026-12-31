//! Tests for text properties, split-text actions, counters, and hardware glyph runs.

use super::support::build_output;

use super::*;
use crate::timeline::TrackAccessor;

#[test]
fn test_text_fill_gradient_build() {
    let source = r##"
#0s
heading: Text, text: "Delightful", fill_gradient: linear(135, {hex_color("ff0000"), hex_color("0000ff")}), at: (100, 100)
"##;
    let timeline = build_output(source);
    assert!(!timeline.world.tracks.is_empty());
    let track = timeline.world.tracks.get_id("heading").expect("heading track");
    assert!(
        timeline.world.style(track).extras().is_some_and(|e| e.fill_gradient.is_some()),
        "Text actor should accept fill_gradient"
    );
}

#[test]
fn test_split_text_declaration_properties() {
    let source = r#"
#0s
title: Text, text: "Hello World", at: (100, 100), split_by: "word", split_stagger: 0.05, split_offset_y: 24.0, split_mask: true
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("title").expect("title track");
    let text = timeline.world.text_or_default(track);
    assert_eq!(text.split_by.as_ref().map(|t| t.evaluate(0)), Some("word".to_string()));
    assert_eq!(text.split_stagger.as_ref().map(|t| t.evaluate(0)), Some(0.05));
    assert_eq!(text.split_offset_y.as_ref().map(|t| t.evaluate(0)), Some(24.0));
    assert_eq!(text.split_mask.as_ref().map(|t| t.evaluate(0)), Some(true));
}

#[test]
fn test_split_text_action_modifiers_and_evaluation() {
    let source = r#"
#0s
title: Text, text: "Hello Beautiful World", at: (200, 200)

#1s
draw_in(target: title, duration: 1s, by: word, offset_y: 30, mask: baseline, stagger: 0.1s)
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("title").expect("title track");
    let text = timeline.world.text_or_default(track);
    let style = timeline.world.style(track);

    assert!(text.char_progress.is_some());
    assert_eq!(text.char_progress.get(1000, 1.0), 0.0);
    assert_eq!(text.char_progress.get(2000, 1.0), 1.0);

    // At t=1500, the masking action emits line-local glyph clips.
    let (paths_mid, clip_mid) = text.evaluate_paths_and_clip(style, 1500);
    assert!(!paths_mid.is_empty(), "Glyphs should be present");
    assert!(clip_mid.is_none());
    assert!(paths_mid.iter().any(|p| !p.clips.is_empty()));

    // Word 0 should have progressed further than word 2
    let word0_y = paths_mid
        .iter()
        .find(|p| p.word_idx == 0)
        .map(|p| p.glyph_center[1])
        .unwrap_or(0.0);
    let word2_y = paths_mid
        .iter()
        .find(|p| p.word_idx == 2)
        .map(|p| p.glyph_center[1])
        .unwrap_or(0.0);
    assert!(
        word0_y <= word2_y,
        "Word 0 (y={word0_y}) should rise earlier/higher than word 2 (y={word2_y})"
    );

    // At t=2000 (reveal complete):
    let (paths_end, clip_end) = text.evaluate_paths_and_clip(style, 2000);
    assert!(!paths_end.is_empty());
    assert!(clip_end.is_none(), "Baseline mask should be None once reveal is complete");
    for p in &paths_end {
        assert_eq!(p.opacity, 1.0, "All glyphs should be at full opacity at end");
        assert!(p.clips.is_empty());
    }
}

#[test]
fn test_reveal_in_on_text_target() {
    let source = r#"
#0s
sub: Text, text: "Split line reveal", at: (100, 150)

#0.5s
reveal_in(target: sub, duration: 500ms, by: line, offset_y: 15, mask: baseline)
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("sub").expect("sub track");
    let text = timeline.world.text_or_default(track);
    let style = timeline.world.style(track);

    assert!(text.char_progress.is_some());
    assert_eq!(text.char_progress.get(500, 1.0), 0.0);
    assert_eq!(text.char_progress.get(1000, 1.0), 1.0);

    let (paths_mid, clip_mid) = text.evaluate_paths_and_clip(style, 750);
    assert!(!paths_mid.is_empty());
    assert!(clip_mid.is_none());
    assert!(paths_mid.iter().any(|p| !p.clips.is_empty()));
}

#[test]
fn test_counter_declaration_and_prebaked_data() {
    let source = r#"
#0s
c: Counter, value: 1234, font_family: "Open Sans", font_size: 72, prefix: "$", suffix: " 次", decimals: 2, comma: true, at: (300, 200)
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("c").expect("counter track");
    let text = timeline.world.text_or_default(track);
    let geometry = timeline.world.geometry(track);

    let data = text.counter_data.as_ref().expect("prebaked counter data");
    assert_eq!(data.digits.len(), 10, "Should prebake digits 0..=9");
    assert!(data.col_width > 0.0, "Column width should be positive");
    assert!(data.slot_height > 0.0, "Slot height should be positive");
    assert!(data.prefix.1 > 0.0, "Prefix width should be non-empty");
    assert!(data.suffix.1 > 0.0, "Suffix width should be non-empty");
    assert!(data.comma.1 > 0.0, "Comma width should be non-empty");
    assert!(data.dot.1 > 0.0, "Dot width should be non-empty");
    assert!(data.ascent > 0.0, "Counter ascent should be positive");
    assert!(data.descent < 0.0, "Counter descent should retain its negative sign");
    assert!(
        (data.slot_height - (data.ascent - data.descent)).abs() < 0.01,
        "Slot should span the positive ascent and negative descent"
    );

    use kurbo::Shape;

    let (_, clip) = crate::primitives::counter::render_counter_columns(data, 1234.0, 0, true);
    assert!(clip.y0 < 0.0 && clip.y1 > 0.0);
    for (value, decimals) in [(1234.0, 0), (-1234.5, 2)] {
        let (paths, static_clip) =
            crate::primitives::counter::render_counter_columns(data, value, decimals, true);
        for path in paths {
            let bounds = path.path.bounding_box();
            assert!(
                bounds.y0 >= static_clip.y0,
                "static value {value} path starts above clip: {bounds:?} vs {static_clip:?}"
            );
            assert!(
                bounds.y1 <= static_clip.y1,
                "static value {value} path ends below clip: {bounds:?} vs {static_clip:?}"
            );
        }
    }

    // At a half-step, outgoing and incoming glyphs both intersect the
    // one-slot viewport, while each complete outline extends beyond it.
    let mut rolling_data = data.clone();
    rolling_data.prefix.1 = 0.0;
    rolling_data.suffix.1 = 0.0;
    let (rolling, rolling_clip) =
        crate::primitives::counter::render_counter_columns(&rolling_data, 4.5, 0, false);
    let current_len = rolling_data.digits[4].len();
    let next_len = rolling_data.digits[5].len();
    assert_eq!(rolling.len(), current_len + next_len);
    for group in [&rolling[..current_len], &rolling[current_len..]] {
        let bounds = group
            .iter()
            .map(|path| path.path.bounding_box())
            .reduce(|a, b| a.union(b))
            .expect("rolling glyph outline");
        assert!(bounds.y1 > rolling_clip.y0 && bounds.y0 < rolling_clip.y1);
        assert!(bounds.y0 < rolling_clip.y0 || bounds.y1 > rolling_clip.y1);
    }

    let size = geometry.size.get(0, [0.0, 0.0]);
    assert!(size[0] > 0.0 && size[1] > 0.0, "Initial half size should be non-zero");
}

#[test]
fn test_counter_evaluation_and_keyframing() {
    let source = r#"
#0s
cnt: Counter, value: 0, prefix: "$", suffix: "k", at: (400, 300)

#1s
cnt.value = 100 [1s]
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("cnt").expect("cnt track");

    let asset_cache = crate::timeline::assets::AssetCache::default();

    let highlight = crate::timeline::animation_track::HighlightTracks::default();
    let make_ctx = |time_ms: u64| crate::primitives::EvaluateCtx {
        id: track,
        label: "cnt",
        caps: timeline.world.caps(track),
        time_ms,
        time_s: time_ms as f64 / 1000.0,
        local_transform: kurbo::Affine::IDENTITY,
        opacity: 1.0,
        scene_dimensions: SceneDimensions {
            width: 1920,
            height: 1080,
        },
        background_color: [0.0, 0.0, 0.0, 1.0],
        overrides: None,
        vector_paths: &[],
        asset_cache: &asset_cache,
        highlight: Some(&highlight),
        property_plan: timeline.world.property_plan(track),
        world: None,
        shape: timeline.world.shape(track),
        text: timeline.world.text(track),
        geometry: timeline.world.geometry(track),
        style: timeline.world.style(track),
        payload: None,
        target_resolver: None,
        legend: None,
        shape_bounds_hint: std::cell::Cell::new(None),
    };
    // ... rest of the test remains the same
    let ctx0 = make_ctx(0);
    let cmds0 = timeline
        .behavior_for_node(track, 0)
        .expect("counter behavior")
        .evaluate(&ctx0, None)
        .expect("eval success")
        .expect("render commands");
    assert_eq!(cmds0.len(), 1);
    match &cmds0[0] {
        crate::primitives::RenderCommand::Text {
            paths, clip_path, ..
        } => {
            assert!(!paths.is_empty(), "Paths should be generated for counter at t=0");
            assert!(clip_path.is_some(), "Clip path should be present for slot clipping");
        },
        other => panic!("Expected RenderCommand::Text, got {other:?}"),
    }

    let ctx_mid = make_ctx(1500);
    let cmds_mid = timeline
        .behavior_for_node(track, 1500)
        .expect("counter behavior")
        .evaluate(&ctx_mid, None)
        .expect("eval success")
        .expect("render commands");
    match &cmds_mid[0] {
        crate::primitives::RenderCommand::Text { paths, .. } => {
            assert!(!paths.is_empty(), "Paths should be generated at midpoint");
        },
        other => panic!("Expected RenderCommand::Text, got {other:?}"),
    }

    let ctx_end = make_ctx(2000);
    let cmds_end = timeline
        .behavior_for_node(track, 2000)
        .expect("counter behavior")
        .evaluate(&ctx_end, None)
        .expect("eval success")
        .expect("render commands");
    match &cmds_end[0] {
        crate::primitives::RenderCommand::Text { paths, .. } => {
            assert!(!paths.is_empty(), "Paths should be generated at end");
        },
        other => panic!("Expected RenderCommand::Text, got {other:?}"),
    }
}

#[test]
fn test_text_color_animation_tint_and_cache() {
    let source = r#"
#0s
label: Text, text: "Dynamic Color Text", color: (1.0, 0.0, 0.0, 1.0), at: (100, 100)

#1s
label.color = (0.0, 1.0, 0.0, 1.0) [1s]
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("label").expect("label track");
    let text = timeline.world.text_or_default(track);
    assert!(text.static_paths.is_some(), "Static text paths should be pre-cached");

    let asset_cache = crate::timeline::assets::AssetCache::default();
    let highlight = crate::timeline::animation_track::HighlightTracks::default();
    let make_ctx = |time_ms: u64| crate::primitives::EvaluateCtx {
        id: track,
        label: "label",
        caps: timeline.world.caps(track),
        time_ms,
        time_s: time_ms as f64 / 1000.0,
        local_transform: kurbo::Affine::IDENTITY,
        opacity: 1.0,
        scene_dimensions: SceneDimensions {
            width: 1920,
            height: 1080,
        },
        background_color: [0.0, 0.0, 0.0, 1.0],
        overrides: None,
        vector_paths: &[],
        asset_cache: &asset_cache,
        highlight: Some(&highlight),
        property_plan: timeline.world.property_plan(track),
        world: None,
        shape: timeline.world.shape(track),
        text: timeline.world.text(track),
        geometry: timeline.world.geometry(track),
        style: timeline.world.style(track),
        payload: None,
        target_resolver: None,
        legend: None,
        shape_bounds_hint: std::cell::Cell::new(None),
    };

    // Evaluate at t=0 (red)
    let ctx_t0 = make_ctx(0);
    let cmds_t0 = timeline
        .behavior_for_node(track, 0)
        .expect("text behavior")
        .evaluate(&ctx_t0, None)
        .unwrap()
        .unwrap();
    match &cmds_t0[0] {
        crate::primitives::RenderCommand::Text { tint_color, .. } => {
            assert_eq!(tint_color, &Some([255, 0, 0, 255]), "t=0 should tint red");
        },
        other => panic!("Expected RenderCommand::Text, got {other:?}"),
    }

    // Evaluate at t=2000 (green)
    let ctx_t2 = make_ctx(2000);
    let cmds_t2 = timeline
        .behavior_for_node(track, 2000)
        .expect("text behavior")
        .evaluate(&ctx_t2, None)
        .unwrap()
        .unwrap();
    match &cmds_t2[0] {
        crate::primitives::RenderCommand::Text { tint_color, .. } => {
            assert_eq!(tint_color, &Some([0, 255, 0, 255]), "t=2000 should tint green");
        },
        other => panic!("Expected RenderCommand::Text, got {other:?}"),
    }
}

#[test]
fn test_split_text_cjk_word_reveal() {
    let source = r#"
#0s
title: Text, text: "你好 世界 动效", at: (200, 200)

#1s
draw_in(target: title, duration: 1s, by: word, offset_y: 30, mask: baseline, stagger: 0.1s)
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("title").expect("title track");
    let text = timeline.world.text_or_default(track);
    let style = timeline.world.style(track);

    let (paths_mid, clip_mid) = text.evaluate_paths_and_clip(style, 1500);
    assert!(!paths_mid.is_empty(), "CJK glyphs should be generated");
    assert!(clip_mid.is_none());
    assert!(
        paths_mid.iter().any(|p| !p.clips.is_empty()),
        "Mask should be generated for CJK"
    );

    // Word indices should span across CJK words
    let distinct_words: std::collections::HashSet<u16> =
        paths_mid.iter().map(|p| p.word_idx).collect();
    assert!(
        distinct_words.len() >= 2,
        "CJK text with spaces should produce multiple words, got {:?}",
        distinct_words
    );
}

#[test]
fn test_hardware_glyph_run_execution() {
    let source = r#"
#0s
t: Text, text: "Hardware Stream", at: (300, 200), font_size: 32
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("t").expect("track t exists");

    let text = timeline.world.text_or_default(track);
    assert!(text.hardware_layout.is_some(), "Hardware text layout should be populated");
    let hw = text.hardware_layout.as_ref().unwrap();
    assert!(!hw.runs.is_empty(), "Should contain at least one glyph run");
    assert!(!hw.runs[0].glyphs.is_empty(), "Glyph run should contain positioned glyphs");

    let asset_cache = crate::timeline::assets::AssetCache::default();
    let highlight = crate::timeline::animation_track::HighlightTracks::default();
    let ctx = crate::primitives::EvaluateCtx {
        id: track,
        label: "t",
        caps: timeline.world.caps(track),
        time_ms: 0,
        time_s: 0.0,
        local_transform: kurbo::Affine::IDENTITY,
        opacity: 1.0,
        scene_dimensions: SceneDimensions {
            width: 1920,
            height: 1080,
        },
        background_color: [0.0, 0.0, 0.0, 1.0],
        overrides: None,
        vector_paths: &[],
        asset_cache: &asset_cache,
        highlight: Some(&highlight),
        property_plan: timeline.world.property_plan(track),
        world: None,
        shape: timeline.world.shape(track),
        text: timeline.world.text(track),
        geometry: timeline.world.geometry(track),
        style: timeline.world.style(track),
        payload: None,
        target_resolver: None,
        legend: None,
        shape_bounds_hint: std::cell::Cell::new(None),
    };

    let cmds = timeline
        .behavior_for_node(track, 0)
        .expect("text behavior")
        .evaluate(&ctx, None)
        .unwrap()
        .unwrap();
    let crate::primitives::RenderCommand::Text {
        hardware_layout, ..
    } = &cmds[0]
    else {
        panic!("expected RenderCommand::Text");
    };
    assert!(
        hardware_layout.is_some(),
        "Hardware layout should be attached to RenderCommand::Text"
    );

    // Execute into a vello Scene
    let mut scene = crate::scene::Scene::new();
    cmds[0].execute(&mut scene, &kurbo::Affine::IDENTITY, 1.0);
}

#[test]
fn non_center_static_text_keeps_shifted_hardware_layout_and_invalidates_on_change() {
    let source = r#"
#0s
left_lbl: Text, text: "LEFT ANCHOR", at: (100, 100), font_size: 32, anchor: "left"
right_lbl: Text, text: "RIGHT ANCHOR", at: (500, 100), font_size: 32, anchor: "right"
center_lbl: Text, text: "LEFT ANCHOR", at: (100, 200), font_size: 32, anchor: "center"
dyn_anchor: Text, text: "DYNAMIC", at: (100, 300), font_size: 32, anchor: "left"
#1s
dyn_anchor.anchor = "right"
"#;
    let timeline = build_output(source);
    let dims = SceneDimensions {
        width: 800,
        height: 400,
    };

    let left_id = timeline.world.tracks.get_id("left_lbl").unwrap();
    let right_id = timeline.world.tracks.get_id("right_lbl").unwrap();
    let center_id = timeline.world.tracks.get_id("center_lbl").unwrap();
    let dyn_id = timeline.world.tracks.get_id("dyn_anchor").unwrap();

    let left_hw = timeline.world.text_or_default(left_id).hardware_layout.as_ref().unwrap();
    let center_hw = timeline.world.text_or_default(center_id).hardware_layout.as_ref().unwrap();
    let right_hw = timeline.world.text_or_default(right_id).hardware_layout.as_ref().unwrap();
    assert!(
        left_hw.runs[0].glyphs[0].x > center_hw.runs[0].glyphs[0].x,
        "left-anchored glyphs must shift right relative to center"
    );
    assert!(
        right_hw.runs[0].glyphs[0].x < 0.0,
        "right-anchored glyphs must shift left of origin"
    );
    assert!(
        timeline.world.text_or_default(dyn_id).hardware_layout.is_none(),
        "keyframed text_anchor assignment must clear hardware_layout"
    );

    let scene = timeline.evaluate_with_debug(0.0, dims, Default::default(), &mut None);
    let glyph_runs = scene
        .draws()
        .iter()
        .filter(|d| matches!(d, crate::scene::Draw::Glyphs(_)))
        .count();
    assert!(
        glyph_runs >= 3,
        "expected left, right, and center static texts to emit Draw::Glyphs, got {glyph_runs}"
    );

    let override_tl = build_output(
        r#"
#0s
lbl: Text, text: "ALWAYS", at: (100, 100), font_size: 32, text_anchor: "left"
always {
  lbl.text_anchor = "right"
}
"#,
    );
    let override_scene = override_tl.evaluate_with_debug(0.5, dims, Default::default(), &mut None);
    assert!(
        !override_scene
            .draws()
            .iter()
            .any(|d| matches!(d, crate::scene::Draw::Glyphs(_))),
        "runtime text_anchor override must fall back from static hardware_layout"
    );
}

#[test]
fn math_highlight_emits_a_highlight_layer() {
    let source = r#"
#0s
t: Math, text: "x^2", at: (100, 100)

#1s
highlight(target: t, blend: normal, duration: 1s)
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("t").expect("math track");
    let asset_cache = crate::timeline::assets::AssetCache::default();
    let ctx = crate::primitives::EvaluateCtx {
        id: track,
        label: "t",
        caps: timeline.world.caps(track),
        time_ms: 2000,
        time_s: 2.0,
        local_transform: kurbo::Affine::IDENTITY,
        opacity: 1.0,
        scene_dimensions: SceneDimensions {
            width: 1920,
            height: 1080,
        },
        background_color: [0.0, 0.0, 0.0, 1.0],
        overrides: None,
        vector_paths: &[],
        asset_cache: &asset_cache,
        highlight: timeline.world.highlight(track),
        property_plan: timeline.world.property_plan(track),
        world: Some(&timeline.world),
        shape: timeline.world.shape(track),
        text: timeline.world.text(track),
        geometry: timeline.world.geometry(track),
        style: timeline.world.style(track),
        payload: None,
        target_resolver: None,
        legend: None,
        shape_bounds_hint: std::cell::Cell::new(None),
    };

    let behavior = timeline.behavior_for_node(track, 2000).expect("math behavior");
    let cmds = behavior.evaluate(&ctx, None).expect("eval success").expect("render commands");

    assert_eq!(cmds.len(), 2, "Expected HighlightLayer followed by Text command");
    match (&cmds[0], &cmds[1]) {
        (
            crate::primitives::RenderCommand::HighlightLayer { alpha, .. },
            crate::primitives::RenderCommand::Text { paths, .. },
        ) => {
            assert!(*alpha > 0.001, "Highlight opacity should be positive");
            assert!(!paths.is_empty(), "Text paths should not be empty");
        },
        _ => panic!("Expected [HighlightLayer, Text], got: {cmds:?}"),
    }
}

#[test]
fn text_cursor_follows_proportional_clusters_across_wrapped_lines() {
    use crate::primitives::RenderCommand;
    use crate::timeline::{DebugRenderOptions, SceneDimensions};
    use kurbo::Shape;

    // The first W is wide, i is narrow, and e + combining acute is one cluster.
    // Both words fit separately but together they wrap to a second visual line.
    let timeline = super::support::build_timeline(
        r#"
#0s
prompt: Text, text: "iWié Wide\nHi", text_cursor: true, text_anchor: "left",
  max_width: 100, font_size: 36, at: (60, 80)
#100ms
draw_in(target: prompt, by: char, duration: 1s, ease: linear)
"#,
    );
    let dims = SceneDimensions {
        width: 320,
        height: 180,
    };
    let mut stops = std::collections::BTreeMap::new();
    for ms in (120..=1100).step_by(20) {
        let program = timeline.evaluate_program_with_debug(
            f64::from(ms) / 1000.0,
            dims,
            DebugRenderOptions::default(),
            &mut None,
        );
        let paths = program
            .items
            .iter()
            .find(|item| item.label == "prompt")
            .and_then(|item| {
                item.commands.iter().find_map(|command| match command {
                    RenderCommand::Text { paths, .. } => Some(paths),
                    _ => None,
                })
            })
            .expect("revealed Text emits an observable text command");
        let caret = paths
            .iter()
            .find(|path| path.source_range.is_none())
            .expect("Text emits one separate caret path");
        let bounds = caret.path.bounding_box();
        let last = paths
            .iter()
            .filter_map(|path| Some((path.source_range?, path.caret?.0, path.baseline_y)))
            .max_by(|a, b| a.0[1].cmp(&b.0[1]).then(a.1.total_cmp(&b.1)));
        let ([_, end], x, baseline) = last.expect("a positive reveal has visible glyphs");
        assert!((bounds.x0 - x).abs() < 0.01, "caret x at {ms}ms");
        assert!((bounds.y0 - (baseline - 36.0 * 0.8)).abs() < 0.01, "caret y at {ms}ms");
        stops.insert(end, (bounds.x0, bounds.y0));
    }
    let start = stops[&1];
    let wide = stops[&2];
    let narrow = stops[&3];
    assert!(wide.0 - start.0 > narrow.0 - wide.0, "{stops:?}");
    assert!(stops.contains_key(&5) && !stops.contains_key(&4), "{stops:?}");
    let second_line = stops[&7];
    assert!(second_line.0 < stops[&5].0 && second_line.1 > stops[&5].1, "{stops:?}");
    let explicit_break = stops[&12];
    assert!(explicit_break.0 < stops[&10].0 && explicit_break.1 > stops[&10].1, "{stops:?}");
    assert!(stops.contains_key(&13), "{stops:?}");
}

#[test]
fn counter_roll_false_rounds_cleanly_without_mid_roll_overlap() {
    use kurbo::Shape;
    let source = r#"
#0s
c: Counter, value: 4.6, decimals: 0, roll: false, at: (300, 200)
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("c").expect("counter track");
    let text = timeline.world.text_or_default(track);
    let data = text.counter_data.as_ref().expect("counter data");
    let (snapped, clip) = crate::primitives::counter::render_counter_columns_with_options(
        data, 4.6, 0, false, false, None, None,
    );
    // Single rounded digit '5' (no outgoing '4' + incoming '5' pair).
    assert_eq!(snapped.len(), data.digits[5].len());
    for path in &snapped {
        let bounds = path.path.bounding_box();
        assert!(bounds.y0 >= clip.y0 && bounds.y1 <= clip.y1);
    }

    // Verify always-driven Counter with roll: false evaluates without errors.
    let live_source = r#"
#0s
let phase = 0
c: Counter, value: 0, decimals: 1, roll: false, at: (300, 200)
always {
    c.value = 12.34 + t * 0.5
}
#1s
phase = 1 [1s]
"#;
    let live_tl = build_output(live_source);
    let _scene = live_tl.evaluate(0.5, crate::timeline::SceneDimensions::default());
}

#[test]
fn test_sketch_roughness_and_hachure_fill_end_to_end() {
    let source = r##"
#0s
box1: Rect, size: (160, 100), color: hex_color("3b82f6"), stroke: hex_color("1e293b"), stroke_width: 3, sketch_roughness: 1.5, sketch_seed: 42, sketch_passes: 2, fill_style: hachure, at: (0, 0)
box2: Rect, size: (160, 100), color: hex_color("ef4444"), stroke: hex_color("1e293b"), stroke_width: 3, sketch_roughness: 1.5, sketch_seed: 42, sketch_passes: 2, fill_style: cross_hatch, boil_fps: 8, at: (220, 0)
#1s
"##;
    let timeline = build_output(source);
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };
    let cmds_t0 = timeline
        .evaluate_program_with_debug(0.0, dims, DebugRenderOptions::default(), &mut None)
        .items;
    let cmds_t500 = timeline
        .evaluate_program_with_debug(0.5, dims, DebugRenderOptions::default(), &mut None)
        .items;
    assert!(!cmds_t0.is_empty());
    assert!(!cmds_t500.is_empty());

    // Count emitted VelloPaths for box1 (1 hachure fill + 2 sketch stroke passes = 3 paths).
    let box1_paths_count: usize = cmds_t0
        .iter()
        .filter(|c| c.label == "box1")
        .flat_map(|c| c.commands.iter())
        .map(|cmd| match cmd {
            crate::primitives::RenderCommand::Paths { paths } => paths.len(),
            _ => 0,
        })
        .sum();
    assert_eq!(box1_paths_count, 3, "expected 1 hachure fill + 2 sketch stroke passes");

    // box2 has boil_fps: 8 -> t=0 and t=500 are in different boil buckets, so geometry differs.
    let box2_t0: Vec<_> = cmds_t0.iter().filter(|c| c.label == "box2").collect();
    let box2_t500: Vec<_> = cmds_t500.iter().filter(|c| c.label == "box2").collect();
    assert_ne!(
        format!("{box2_t0:?}"),
        format!("{box2_t500:?}"),
        "boil_fps: 8 should perturb geometry across buckets"
    );
}

#[test]
fn test_text_on_path_wave_circle_and_self_ref_guard() {
    let source = r##"
#0s
wave: Path, commands: { move_to(-200, 0), curve_to(-100, -120, 100, 120, 200, 0) }, stroke: hex_color("64748b"), stroke_width: 2, at: (0, 0)
lbl: Text, text: "Hello Curve", font_size: 32, text_path: wave, path_align: center, path_offset: 0.0, at: (0, 0)
ring: Ellipse, size: (140, 140), stroke: hex_color("38bdf8"), stroke_width: 2, fill_opacity: 0, at: (0, 0)
orbit: Text, text: "ORBIT", font_size: 24, text_path: ring, path_upright: true, at: (0, 0)
self_ref: Text, text: "Safe", font_size: 24, text_path: self_ref, at: (0, 0)

#1s
lbl.path_offset = 0.25 [500ms]

#2s
lbl.text_path = ring
"##;
    let timeline = build_output(source);
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };
    let cmds_t0 = timeline
        .evaluate_program_with_debug(0.0, dims, DebugRenderOptions::default(), &mut None)
        .items;
    let cmds_t1500 = timeline
        .evaluate_program_with_debug(1.5, dims, DebugRenderOptions::default(), &mut None)
        .items;

    // lbl must bypass hardware_layout and curve along wave (non-constant glyph Y).
    let lbl_cmd_t0 = cmds_t0
        .iter()
        .find(|c| c.label == "lbl")
        .and_then(|c| c.commands.first())
        .expect("lbl command at t=0");
    let (y_span_t0, first_x_t0) = match lbl_cmd_t0 {
        crate::primitives::RenderCommand::Text {
            paths,
            hardware_layout,
            ..
        } => {
            assert!(hardware_layout.is_none(), "text_path must disable hardware_layout fast path");
            assert!(!paths.is_empty(), "curved text should emit glyph paths");
            let min_y = paths.iter().map(|p| p.glyph_center[1]).fold(f32::INFINITY, f32::min);
            let max_y = paths.iter().map(|p| p.glyph_center[1]).fold(f32::NEG_INFINITY, f32::max);
            (max_y - min_y, paths[0].glyph_center[0])
        },
        other => panic!("expected RenderCommand::Text, got {other:?}"),
    };
    assert!(
        y_span_t0 > 8.0,
        "glyphs on S-curve should span vertical Y, got y_span={y_span_t0}"
    );

    // At t=1500, path_offset moved to 0.25 -> first glyph shifted right along the curve.
    let lbl_cmd_t1500 = cmds_t1500
        .iter()
        .find(|c| c.label == "lbl")
        .and_then(|c| c.commands.first())
        .expect("lbl command at t=1500");
    if let crate::primitives::RenderCommand::Text { paths, .. } = lbl_cmd_t1500 {
        assert!(
            paths[0].glyph_center[0] > first_x_t0 + 20.0,
            "path_offset=0.25 should advance glyphs along path"
        );
    }

    // At t=2s, unquoted assignment `lbl.text_path = ring` switches target cleanly.
    let lbl_id = timeline.world.get_id("lbl").unwrap();
    assert_eq!(
        timeline.world.read_property_value(
            lbl_id,
            crate::timeline::ActorField::Tagged("text_path"),
            2000
        ),
        Some(crate::timeline::property_engine::PropertyValue::String("ring".to_string()))
    );

    // orbit on Ellipse & self_ref both evaluate cleanly without panic or cycle.
    assert!(cmds_t0.iter().any(|c| c.label == "orbit"));
    assert!(cmds_t0.iter().any(|c| c.label == "self_ref"));
}

#[test]
fn test_render_style_presets_inheritance_opt_out_and_static_subtree() {
    let source = r##"
config { render_style: risograph }

#0s
inherited_box: Rect, size: (140, 90), color: hex_color("f43f5e"), stroke: hex_color("0f172a"), stroke_width: 3, at: (180, 360)
opt_out_box: Rect, size: (140, 90), color: hex_color("3b82f6"), stroke: hex_color("0f172a"), stroke_width: 3, render_style: none, at: (380, 360)

bp_group: Group, render_style: blueprint, at: (580, 360) {
    bp_rect: Rect, size: (140, 90), color: hex_color("38bdf8"), stroke: hex_color("e0f2fe"), stroke_width: 2, at: (0, 0)
}

ink_box: Rect, size: (140, 90), color: hex_color("10b981"), stroke: hex_color("064e3b"), stroke_width: 3, render_style: ink, at: (780, 360)
chalk_box: Rect, size: (140, 90), color: hex_color("f59e0b"), stroke: hex_color("fef3c7"), stroke_width: 3, render_style: chalk, at: (980, 360)
#1s
"##;
    let timeline = build_output(source);
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };
    let items_t0 = timeline
        .evaluate_program_with_debug(0.0, dims, DebugRenderOptions::default(), &mut None)
        .items;
    let items_t500 = timeline
        .evaluate_program_with_debug(0.5, dims, DebugRenderOptions::default(), &mut None)
        .items;

    let count_paths = |label: &str| -> usize {
        items_t0
            .iter()
            .filter(|c| c.label == label)
            .flat_map(|c| c.commands.iter())
            .map(|cmd| match cmd {
                crate::primitives::RenderCommand::Paths { paths } => paths.len(),
                _ => 0,
            })
            .sum()
    };

    // Risograph emits 1 compound dots fill + 1 stroke = 2 paths.
    assert_eq!(count_paths("inherited_box"), 2);
    // Opt-out stays unstylized (1 single combined VelloPath).
    assert_eq!(count_paths("opt_out_box"), 1);
    // Blueprint inherited via Group emits 1 hachure fill + 1 overshoot stroke = 2 paths.
    assert_eq!(count_paths("bp_rect"), 2);
    // Ink emits 3 translucent wash layers + 1 tapered ribbon = 4 paths.
    assert_eq!(count_paths("ink_box"), 4);
    // Chalk emits 1 hachure fill + 1 chalk ribbon = 2 paths, and boils across t=0 vs t=500.
    assert_eq!(count_paths("chalk_box"), 2);
    let chalk_t0: Vec<_> = items_t0.iter().filter(|c| c.label == "chalk_box").collect();
    let chalk_t500: Vec<_> = items_t500.iter().filter(|c| c.label == "chalk_box").collect();
    assert_ne!(
        format!("{chalk_t0:?}"),
        format!("{chalk_t500:?}"),
        "chalk preset should boil at 6fps"
    );

    // Static subtree classification: static risograph is cacheable, boiling chalk is NOT.
    let riso_id = timeline.world.get_id("inherited_box").expect("inherited_box id");
    let chalk_id = timeline.world.get_id("chalk_box").expect("chalk_box id");
    assert!(
        timeline.compute_static_subtree(riso_id),
        "static risograph should remain static-cacheable"
    );
    assert!(
        !timeline.compute_static_subtree(chalk_id),
        "chalk preset default boil_fps=6 must opt out of static_subtree"
    );
}

#[test]
fn test_render_style_nested_container_inheritance_and_group_opt_out() {
    let source = r##"
config { render_style: risograph }

#0s
outer_ink: Group, render_style: ink, at: (300, 360) {
    inner_row: Row, gap: 20 {
        nested_ink_rect: Rect, size: (120, 80), color: hex_color("10b981"), stroke: hex_color("064e3b"), stroke_width: 3
        nested_opt_out_rect: Rect, size: (120, 80), color: hex_color("3b82f6"), stroke: hex_color("0f172a"), stroke_width: 3, render_style: none
        nested_ink_sibling: Rect, size: (120, 80), color: hex_color("10b981"), stroke: hex_color("064e3b"), stroke_width: 3
    }
}

clean_group: Group, render_style: none, at: (760, 360) {
    clean_child: Rect, size: (120, 80), color: hex_color("f59e0b"), stroke: hex_color("0f172a"), stroke_width: 3, at: (0, 0)
}

resumed_riso: Rect, size: (120, 80), color: hex_color("f43f5e"), stroke: hex_color("0f172a"), stroke_width: 3, at: (1060, 360)
#1s
"##;
    let timeline = build_output(source);
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };
    let items_t0 = timeline
        .evaluate_program_with_debug(0.0, dims, DebugRenderOptions::default(), &mut None)
        .items;

    let count_paths = |label: &str| -> usize {
        items_t0
            .iter()
            .filter(|c| c.label == label)
            .flat_map(|c| c.commands.iter())
            .map(|cmd| match cmd {
                crate::primitives::RenderCommand::Paths { paths } => paths.len(),
                _ => 0,
            })
            .sum()
    };

    // Group -> Row -> Rect inherits `ink` (3 wash layers + 1 tapered ribbon = 4 paths).
    assert_eq!(count_paths("nested_ink_rect"), 4);
    // Child `render_style: none` opts out without leaking to its sibling.
    assert_eq!(count_paths("nested_opt_out_rect"), 1);
    assert_eq!(count_paths("nested_ink_sibling"), 4);
    // `Group, render_style: none` overrides scene-level `config { render_style: risograph }`.
    assert_eq!(count_paths("clean_child"), 1);
    // Subsequent top-level actor resumes scene-level `risograph` (dots fill + stroke = 2 paths).
    assert_eq!(count_paths("resumed_riso"), 2);
}

#[test]
fn text_multiline_baseline_anchors_and_math_baseline_offset() {
    let source = r#"
#0s
  t_center: Text, text: "Line 1\nLine 2", at: (200, 200), font_size: 28, anchor: center
  t_base: Text, text: "Line 1\nLine 2", at: (200, 200), font_size: 28, anchor: baseline
  t_left: Text, text: "Line 1\nLine 2", at: (200, 200), font_size: 28, anchor: baseline_left
  t_right: Text, text: "Line 1\nLine 2", at: (200, 200), font_size: 28, anchor: baseline_right
  dot: Circle(radius: 4), at: t_base.baseline
"#;
    let timeline = build_output(source);
    let center_id = timeline.world.tracks.get_id("t_center").expect("t_center");
    let base_id = timeline.world.tracks.get_id("t_base").expect("t_base");
    let left_id = timeline.world.tracks.get_id("t_left").expect("t_left");
    let right_id = timeline.world.tracks.get_id("t_right").expect("t_right");
    assert_ne!(base_id, left_id);
    assert_ne!(base_id, right_id);

    let center_bounds = timeline.world.local_bounds(center_id).expect("t_center bounds");
    let base_bounds = timeline.world.local_bounds(base_id).expect("t_base bounds");
    assert!(
        (base_bounds.y0 - center_bounds.y0).abs() > 1.0,
        "expected anchor: baseline to shift Y bounds relative to anchor: center: base={base_bounds:?} center={center_bounds:?}"
    );

    // Check that timeline's Math actor exposes a non-zero baseline offset via `.baseline` vs `.center`.
    let math_src = r#"
#0s
  eq: Math, formula: "f(x) = (x^2 + 1) / y_0", at: (200, 200), font_size: 36
  bdot: Circle(radius: 2), at: eq.baseline
  cdot: Circle(radius: 2), at: eq.center
"#;
    let math_tl = build_output(math_src);
    let dims = [800.0, 600.0];
    let bp = math_tl.resolve_actor_world_position("bdot", 0, dims).unwrap();
    let cp = math_tl.resolve_actor_world_position("cdot", 0, dims).unwrap();
    assert!(
        (bp[1] - cp[1]).abs() > 1e-2,
        "expected Math .baseline y ({}) to differ from .center y ({})",
        bp[1],
        cp[1]
    );
}
