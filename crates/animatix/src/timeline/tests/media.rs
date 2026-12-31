use std::path::PathBuf;

use super::support::build_ignoring_warnings;
use super::*;
use crate::diagnostics::DiagnosticCode;
use crate::test_support::temp_dir;
use tempfile::TempDir;

fn write_test_svg(temp_dir: &TempDir, name: &str, width: u32, rect_width: u32) -> PathBuf {
    let path = temp_dir.path().join(name);
    let source = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="20">
  <rect x="0" y="0" width="{rect_width}" height="10"/>
</svg>
"#
    );
    std::fs::write(&path, source).unwrap();
    path
}

/// only used by the `image-decode` test below
#[cfg(feature = "image-decode")]
fn write_test_png(temp_dir: &TempDir, name: &str) -> PathBuf {
    let path = temp_dir.path().join(name);
    let rgba = ::image::RgbaImage::from_raw(4, 4, vec![255; 64]).unwrap();
    rgba.save(&path).unwrap();
    path
}

#[test]
fn timed_svg_url_assignment_keyframes_paths_and_size() {
    let temp_dir = temp_dir("media-svg-url");
    let svg_a = write_test_svg(&temp_dir, "svg_url_a.svg", 40, 10);
    let svg_b = write_test_svg(&temp_dir, "svg_url_b.svg", 80, 20);
    let source = format!(
        r#"
#0s
icon: Svg {{ source: "{}" }}

#1s
icon.source = "{}" [1s]
"#,
        svg_a.display(),
        svg_b.display(),
    );

    let (timeline, diagnostics) = build_ignoring_warnings(&source);
    assert!(diagnostics.is_empty(), "Expected no build diagnostics, got: {:?}", diagnostics);

    let track = timeline.world.tracks.get_id("icon").expect("icon track should exist");
    let geometry = timeline.world.geometry(track);
    assert!(
        timeline.world.svg_paths_at(track, 0).is_some(),
        "static SVG should be available at t=0"
    );
    assert!(
        timeline.world.svg_paths_at(track, 1000).is_some(),
        "start keyframe should preserve paths"
    );
    assert!(
        timeline.world.svg_paths_at(track, 2000).is_some(),
        "assignment should provide new paths"
    );

    let size_at_0 = geometry.size.get(0, DEFAULT_LAYOUT_HALF_SIZE);
    let size_at_2000 = geometry.size.get(2000, DEFAULT_LAYOUT_HALF_SIZE);
    assert!(
        size_at_2000[0] > size_at_0[0],
        "assigned SVG should grow the measured half_size: {} -> {}",
        size_at_0[0],
        size_at_2000[0],
    );

    assert_eq!(
        timeline.world.property_keyframe_times(track, ActorField::ImageData),
        vec![1000, 2000],
        "timed Svg.url assignment should expose its keyframes through the url property"
    );
    assert!(timeline.world.property_has_keyframe_at(track, ActorField::ImageData, 1000));
    assert_eq!(timeline.world.property_keyframe_count(track, ActorField::ImageData), 2);

    let collected = collect_all_keyframe_times(track, None, &timeline.world);
    assert!(collected.iter().any(|t| (*t - 1.0).abs() < 0.001));
    assert!(collected.iter().any(|t| (*t - 2.0).abs() < 0.001));
}

#[test]
fn repeated_svg_url_assignments_are_visible_to_property_introspection() {
    let temp_dir = temp_dir("media-svg-repeat");
    let svg_a = write_test_svg(&temp_dir, "svg_url_repeat_a.svg", 40, 10);
    let svg_b = write_test_svg(&temp_dir, "svg_url_repeat_b.svg", 80, 20);
    let source = format!(
        r#"
#0s
icon: Svg {{ source: "{}" }}

#0.5s
icon.source = "{}"

#1s
icon.source = "{}" [500ms]
"#,
        svg_a.display(),
        svg_b.display(),
        svg_a.display(),
    );

    let (timeline, diagnostics) = build_ignoring_warnings(&source);
    assert!(diagnostics.is_empty(), "Expected no build diagnostics, got: {:?}", diagnostics);

    let track = timeline.world.tracks.get_id("icon").expect("icon track should exist");
    assert!(timeline.world.property_has_keyframe_at(track, ActorField::ImageData, 500));
    assert!(timeline.world.property_has_keyframes(track, ActorField::ImageData));
    assert_eq!(
        timeline.world.property_keyframe_times(track, ActorField::ImageData),
        vec![500, 1000, 1500]
    );
}

#[test]
fn invalid_svg_url_assignment_reports_media_load_failure() {
    let temp_dir = temp_dir("media-svg-invalid");
    let svg_a = write_test_svg(&temp_dir, "svg_url_bad_a.svg", 40, 10);
    let source = format!(
        r#"
#0s
icon: Svg {{ source: "{}" }}

#1s
icon.source = "/nonexistent/animatix-missing.svg"
"#,
        svg_a.display(),
    );

    let (timeline, diagnostics) = build_ignoring_warnings(&source);
    assert!(
        diagnostics.iter().any(|d| d.code == DiagnosticCode::MediaLoadFailure),
        "Expected MediaLoadFailure diagnostic, got: {:?}",
        diagnostics
    );

    let track = timeline.world.tracks.get_id("icon").expect("icon track should exist");
    assert_eq!(
        timeline.world.property_keyframe_count(track, ActorField::ImageData),
        0,
        "failed assignment should not add Svg.url keyframes"
    );
}

/// needs the `image-decode` feature: it writes a real PNG through the `image` crate
#[cfg(feature = "image-decode")]
#[test]
fn asset_usage_tracks_svg_image_and_audio_actors() {
    let temp_dir = temp_dir("media-asset-usage");
    let svg = write_test_svg(&temp_dir, "asset_usage.svg", 40, 10);
    let png = write_test_png(&temp_dir, "asset_usage.png");
    let audio = temp_dir.path().join("animatix_audio_usage.wav");
    let source = format!(
        r#"
#0s
icon: Svg, source: "{}"
photo: Image, source: "{}"
music: Audio, source: "{}"
"#,
        svg.display(),
        png.display(),
        audio.display(),
    );

    let (timeline, diagnostics) = build_ignoring_warnings(&source);
    assert!(diagnostics.is_empty(), "Expected no build diagnostics, got: {:?}", diagnostics);

    let svg_path = svg.display().to_string();
    let png_path = png.display().to_string();
    let audio_path = audio.display().to_string();

    assert_eq!(timeline.asset_cache().assets_for("icon").collect::<Vec<_>>(), vec![&svg_path]);
    assert_eq!(timeline.asset_cache().assets_for("photo").collect::<Vec<_>>(), vec![&png_path]);
    assert_eq!(
        timeline.asset_cache().assets_for("music").collect::<Vec<_>>(),
        vec![&audio_path]
    );

    let usage: Vec<_> = timeline.asset_usage().map(|(_, actors)| actors.len()).collect();
    assert!(usage.iter().all(|count| *count == 1));
}

#[test]
fn svg_stroke_progress_parses_cleanly_and_trims_stroke_geometry() {
    use kurbo::Shape as _;

    let temp_dir = temp_dir("media-svg-stroke-progress");
    let svg_path = temp_dir.path().join("wireframe.svg");
    std::fs::write(
        &svg_path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="20">
  <path d="M 0 10 L 100 10" fill="none" stroke="#ffffff" stroke-width="2"/>
</svg>
"##,
    )
    .unwrap();

    let source = format!(
        r#"
#0s
icon: Svg {{ source: "{}", stroke_progress: 0.0 }}

#0s
icon.stroke_progress = 1.0 [1s, ease: linear]
"#,
        svg_path.display(),
    );

    let timeline = super::support::build_clean(&source);

    let eval_stroke_paths = |time_s: f64| -> Vec<VelloPath> {
        let mut filter_backend = None;
        let program = timeline.evaluate_program_with_debug(
            time_s,
            SceneDimensions {
                width: 640,
                height: 360,
            },
            DebugRenderOptions::default(),
            &mut filter_backend,
        );
        program
            .items
            .into_iter()
            .filter(|item| item.label == "icon")
            .flat_map(|item| item.commands)
            .flat_map(|cmd| match cmd {
                crate::primitives::RenderCommand::Paths { paths } => paths,
                _ => Vec::new(),
            })
            .filter(|vp| vp.stroke.is_some())
            .collect()
    };

    assert!(
        eval_stroke_paths(0.0).is_empty(),
        "stroke_progress = 0.0 should emit no stroke geometry"
    );

    let half = eval_stroke_paths(0.5);
    assert_eq!(half.len(), 1, "stroke_progress = 0.5 should emit one trimmed stroke path");
    let half_width = half[0].path.bounding_box().width();

    let full = eval_stroke_paths(1.0);
    assert_eq!(full.len(), 1, "stroke_progress = 1.0 should emit full stroke path");
    let full_width = full[0].path.bounding_box().width();

    assert!(
        (full_width - 100.0).abs() < 1.0,
        "expected full SVG stroke width ~100, got {full_width}"
    );
    assert!(
        (half_width - 50.0).abs() < 1.0,
        "expected half SVG stroke width ~50 at t=0.5, got {half_width}"
    );
}

#[test]
fn svg_draw_in_trims_stroke_and_reveals_fill_at_end() {
    use kurbo::Shape as _;

    let temp_dir = temp_dir("media-svg-draw-in");
    let svg_path = temp_dir.path().join("filled_and_stroked.svg");
    std::fs::write(
        &svg_path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="20">
  <path d="M 0 10 L 100 10" fill="#38bdf8" stroke="#ffffff" stroke-width="2"/>
</svg>
"##,
    )
    .unwrap();

    let source = format!(
        r#"
#0s
icon: Svg, source: "{}"
draw_in(icon) [1s, ease: linear]
"#,
        svg_path.display(),
    );

    let timeline = super::support::build_clean(&source);

    let eval_paths = |time_s: f64| -> Vec<VelloPath> {
        let mut filter_backend = None;
        let program = timeline.evaluate_program_with_debug(
            time_s,
            SceneDimensions {
                width: 640,
                height: 360,
            },
            DebugRenderOptions::default(),
            &mut filter_backend,
        );
        program
            .items
            .into_iter()
            .filter(|item| item.label == "icon")
            .flat_map(|item| item.commands)
            .flat_map(|cmd| match cmd {
                crate::primitives::RenderCommand::Paths { paths } => paths,
                _ => Vec::new(),
            })
            .collect()
    };

    assert!(eval_paths(0.0).is_empty(), "draw_in at t=0.0 should emit no paths");

    let half = eval_paths(0.5);
    assert_eq!(half.len(), 1, "draw_in at t=0.5 should emit only the trimmed stroke path");
    assert!(half[0].fill.is_none(), "fill should be hidden mid-draw_in");
    assert!(half[0].stroke.is_some(), "stroke should be present mid-draw_in");
    let half_width = half[0].path.bounding_box().width();
    assert!(
        (half_width - 50.0).abs() < 1.0,
        "expected half SVG stroke width ~50 at t=0.5, got {half_width}"
    );

    let full = eval_paths(1.0);
    assert_eq!(full.len(), 1, "draw_in at t=1.0 should restore full path");
    assert!(full[0].fill.is_some(), "fill should be restored at t=1.0");
    assert!(full[0].stroke.is_some(), "stroke should be restored at t=1.0");
    let full_width = full[0].path.bounding_box().width();
    assert!(
        (full_width - 100.0).abs() < 1.0,
        "expected full SVG width ~100 at t=1.0, got {full_width}"
    );
}

#[test]
fn audio_duck_under_loop_fades_and_brand_accent_canvas_override() {
    let dir = temp_dir("media-audio-duck");
    let transcript_path = dir.path().join("voice.speech.json");
    std::fs::write(
        &transcript_path,
        r#"{
          "duration": 5.0,
          "segments": [
            { "id": 0, "text": "Hello", "start": 1.0, "end": 2.0, "words": [] },
            { "id": 1, "text": "world", "start": 2.2, "end": 3.2, "words": [] }
          ]
        }"#,
    )
    .unwrap();

    let source = format!(
        r##"
        config {{ theme: "studio", accent: #ff5a36, accent_2: #22d3ee, duration: 5 }}
        voice: Audio, source: "voice.wav", transcript: "{}"
        bgm: Audio, source: "bgm.mp3", volume: 0.8, in_point: 2s, loop: true,
          fade_in: 500ms, fade_out: 500ms, duck_under: "voice", duck_gain: 0.25
        #0s
          swatch: Rect((100, 40)), color: theme.color.accent
    "##,
        transcript_path.display()
    );

    let (ast, errors) = animatix_syntax::parser::parse_source(&source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = crate::composition::BuildTarget::build_with_options(
        &ast.unwrap(),
        &Default::default(),
        None,
        crate::timeline::BuildOptions::default().with_canvas_override((1080, 1920)),
    );
    let build_errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(build_errors.is_empty(), "build errors: {build_errors:?}");
    let crate::composition::BuildTarget::SingleScene(timeline) = report.output else {
        panic!("expected single scene");
    };

    assert_eq!(timeline.configured_canvas_size(), Some((1080, 1920)));
    let accent = timeline.colorscheme.color("theme.color.accent").unwrap();
    assert!((accent[0] - 1.0).abs() < 0.02 && (accent[1] - 0.353).abs() < 0.02);

    let bgm = timeline
        .audio_segments()
        .iter()
        .find(|seg| seg.source.ends_with("bgm.mp3"))
        .expect("bgm audio segment");
    assert!(bgm.looped);
    assert!((bgm.source_offset_s - 2.0).abs() < 1e-6);
    assert!(bgm.volume_envelope.is_some(), "ducking envelope should be synthesized");
    // At t=0.0s fade_in starts near 0; at t=0.6s unducked ~0.8; at t=1.5s & t=2.1s (bridged gap < 450ms) ducked ~0.2.
    assert!(bgm.volume_at(0.0) < 0.05, "fade_in start gain={}", bgm.volume_at(0.0));
    assert!((bgm.volume_at(0.6) - 0.8).abs() < 0.05, "unducked gain={}", bgm.volume_at(0.6));
    assert!(
        (bgm.volume_at(1.5) - 0.2).abs() < 0.05,
        "mid-speech gain={}",
        bgm.volume_at(1.5)
    );
    assert!(
        (bgm.volume_at(2.1) - 0.2).abs() < 0.05,
        "short 200ms inter-sentence gap should bridge without pumping: {}",
        bgm.volume_at(2.1)
    );
    assert!(bgm.volume_at(4.99) < 0.05, "fade_out end gain={}", bgm.volume_at(4.99));
}

#[test]
fn selectable_subtitle_and_audio_language_tracks_across_composition_and_code_actor() {
    let source = r##"
        # Intro
        config { duration: 2 }
        bgm: Audio, source: "bgm.wav", volume: 0.25
        voice_en: Audio, source: "intro_en.wav", language: "en"
        voice_zh: Audio, source: "intro_zh.wav", language: "zh-CN"
        #0s
          subs_en: Captions, language: "en" {
            c_en_1: Cue, start: 0s, end: 1.5s, text: "Welcome"
          }
          subs_zh: Captions, language: "zh-CN" {
            c_zh_1: Cue, start: 0s, end: 1.5s, text: "欢迎"
          }
          notes: Captions {
            c_note_1: Cue, start: 0.2s, end: 1.0s, text: "Director note"
          }
          snippet: Code, code: "fn main() {}", language: "rust"

        # Outro
        config { duration: 2 }
        voice_en_2: Audio, source: "outro_en.wav", language: "EN"
        voice_zh_2: Audio, source: "outro_zh.wav", language: "zh-cn"
        #0s
          subs_en_2: Captions, language: "EN" {
            c_en_2: Cue, start: 0.5s, end: 1.5s, text: "Goodbye"
          }
          subs_zh_2: Captions, language: "zh-cn" {
            c_zh_2: Cue, start: 0.5s, end: 1.5s, text: "再见"
          }
    "##;

    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = crate::composition::BuildTarget::build_with_options(
        &ast.unwrap(),
        &Default::default(),
        None,
        crate::timeline::BuildOptions::default(),
    );
    let build_errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(build_errors.is_empty(), "build errors: {build_errors:?}");
    let crate::composition::BuildTarget::MultiScene(comp) = report.output else {
        panic!("expected multi-scene composition");
    };

    // Language-keyed Captions merge case-insensitively across scenes with global offsets;
    // untagged Captions stay distinct by label.
    let tracks = comp.subtitle_tracks();
    assert_eq!(tracks.len(), 3, "{tracks:?}");
    assert_eq!(tracks[0].language.as_deref(), Some("en"));
    assert_eq!(tracks[0].cues.len(), 2);
    assert_eq!(tracks[0].cues[0].text, "Welcome");
    assert!((tracks[0].cues[1].start_s - 2.5).abs() < 1e-6);
    assert_eq!(tracks[0].cues[1].text, "Goodbye");

    assert_eq!(tracks[1].language.as_deref(), Some("zh-CN"));
    assert_eq!(tracks[1].cues.len(), 2);
    assert_eq!(tracks[1].cues[0].text, "欢迎");
    assert!((tracks[1].cues[1].start_s - 2.5).abs() < 1e-6);
    assert_eq!(tracks[1].cues[1].text, "再见");

    assert_eq!(tracks[2].language, None);
    assert_eq!(tracks[2].label, "notes");
    assert_eq!(tracks[2].cues.len(), 1);

    // Sidecar `subtitle_cues(..., Some("zh-CN"))` matches by language tag when no exact label matches.
    let zh_cues = comp.scenes["Intro"].timeline.subtitle_cues(2.0, Some("zh-CN"));
    assert_eq!(zh_cues.len(), 1);
    assert_eq!(zh_cues[0].text, "欢迎");

    // Audio segments preserve `language` across composition offsetting.
    let audio = comp.audio_segments();
    assert_eq!(audio.len(), 5);
    assert_eq!(audio[0].language, None);
    assert_eq!(audio[1].language.as_deref(), Some("en"));
    assert_eq!(audio[2].language.as_deref(), Some("zh-CN"));
    assert_eq!(audio[3].language.as_deref(), Some("EN"));
    assert!((audio[3].start_time_s - 2.0).abs() < 1e-6);

    // Code actor retains its syntax-highlighting language track cleanly.
    let intro_tl = &comp.scenes["Intro"].timeline;
    let snippet_id = intro_tl.world.tracks.get_id("snippet").expect("snippet track");
    let code_lang = intro_tl
        .world
        .text(snippet_id)
        .and_then(|t| t.language.as_ref())
        .and_then(|tr| tr.keyframes().values().next())
        .map(|kf| kf.0.as_str());
    assert_eq!(code_lang, Some("rust"));
}
