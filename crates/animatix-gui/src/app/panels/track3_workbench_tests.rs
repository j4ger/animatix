//! Headless Studio Workbench tests for Track 3:
//! 1. Component & `for`-loop actor source provenance in Inspector `source_card`
//! 2. `Video` clip metadata card & Media Import (`assets/` copy + undoable `SourcePatch`)
//! 3. Opt-in read-only `WorkspaceTab::Storyboard` panel with pacing badges and click-to-seek

use std::sync::Arc;

use animatix::composition::BuildTarget;
use animatix::timeline::image::SceneImage;
use animatix::timeline::video::{VideoAsset, VideoLoader, VideoMetadata};
use animatix::timeline::{BuildOptions, SceneDimensions};
use egui::{Event, PointerButton, Pos2, RawInput, Rect, vec2};

use crate::app::commands::{ActionQueue, Command, DemoTab, ShellAction, ViewAction};
use crate::app::panels::inspector::{InspectorContext, inspector_panel_ui};
use crate::app::panels::sidebar::assets::{plan_insert_at_end_of_scene, stage_media_import};
use crate::app::panels::storyboard_panel::{StoryboardContext, storyboard_panel_ui};
use crate::app::preview::actor_selection::{ActorSelection, ActorTarget};
use crate::app::{GuiShell, PreviewPaneState, WorkspaceTab, persistence};

#[derive(Debug)]
struct MockVideoAsset;

impl VideoAsset for MockVideoAsset {
    fn metadata(&self) -> VideoMetadata {
        VideoMetadata {
            display_size: [1920, 1080],
            duration_s: 6.0,
            audio_start_s: Some(0.0),
            fps: Some(60.0),
            nb_frames: Some(360),
            video_codec: Some(Arc::from("h264")),
            audio_codec: Some(Arc::from("aac")),
            rotation_deg: Some(90),
        }
    }

    fn frame_at(&self, _source_time_s: f64) -> Result<Option<SceneImage>, String> {
        Ok(None)
    }
}

struct MockVideoLoader;

impl VideoLoader for MockVideoLoader {
    fn open(&self, _path: &std::path::Path) -> Result<Arc<dyn VideoAsset>, String> {
        Ok(Arc::new(MockVideoAsset))
    }
}

fn run_headless_ui(
    egui_ctx: &egui::Context,
    size: egui::Vec2,
    events: Vec<Event>,
    add_contents: impl FnMut(&mut egui::Ui),
) -> Vec<(String, Pos2)> {
    let mut output = egui_ctx.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        add_contents,
    );
    output.textures_delta.clear();
    collect_texts_and_positions(output.shapes)
}

fn collect_texts_and_positions(shapes: Vec<egui::epaint::ClippedShape>) -> Vec<(String, Pos2)> {
    fn walk(shape: egui::epaint::Shape, out: &mut Vec<(String, Pos2)>) {
        match shape {
            egui::epaint::Shape::Text(text) => {
                out.push((text.galley.job.text.to_string(), text.pos));
            },
            egui::epaint::Shape::Vec(inner) => {
                for item in inner {
                    walk(item, out);
                }
            },
            _ => {},
        }
    }
    let mut out = Vec::new();
    for clipped in shapes {
        walk(clipped.shape, &mut out);
    }
    out
}

#[test]
fn inspector_source_card_renders_component_and_loop_provenance_and_dispatches_navigation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let widgets_path = dir.path().join("widgets.amx");
    let main_path = dir.path().join("main.amx");
    std::fs::write(
        &widgets_path,
        "pub component Pill(caption: Str = \"Tag\") {\n  bg: Rect((120, 36)), color: #2563eb\n  txt: Text(caption)\n}\n",
    )
    .expect("write widgets.amx");
    std::fs::write(
        &main_path,
        "import \"./widgets.amx\"\nconfig { duration: 2 }\n#0s\n  for idx in range(0, 3) {\n    pills[idx]: Pill, caption: \"Step\"\n  }\n",
    )
    .expect("write main.amx");

    let shell = GuiShell::load(main_path.clone(), false);
    let mut selected = ActorSelection::default();
    selected.pick(ActorTarget::new(None, "pills__1.bg"), false);
    let mut commands = ActionQueue::default();
    let egui_ctx = egui::Context::default();

    let texts = run_headless_ui(&egui_ctx, vec2(420.0, 720.0), Vec::new(), |ui| {
        let mut ctx = InspectorContext {
            preview: &shell.preview_store.preview,
            timeline: shell.document_store.source.document.active_timeline(),
            composition: shell.document_store.source.document.composition.as_ref(),
            active_scene: None,
            selected_actors: &mut selected,
            commands: &mut commands,
            scene_dimensions: SceneDimensions::default(),
            raw_statements: shell.document_store.source.document.raw_statements.as_deref(),
            source_path: &main_path,
            source_text: shell.document_store.source.text(),
            source_current: true,
            session_overrides: &shell.document_store.source.document.session_overrides,
        };
        inspector_panel_ui(&mut ctx, ui);
    });

    assert!(
        texts.iter().any(|(t, _)| t.contains("Pill")),
        "expected component origin Pill in {texts:?}"
    );
    assert!(
        texts.iter().any(|(t, _)| t.contains("#1")),
        "expected loop iteration #1 in {texts:?}"
    );
    let (_, template_pos) = texts
        .iter()
        .find(|(t, _)| t.contains("widgets.amx"))
        .expect("expected cross-file template link");

    // Click the cross-file template link and verify OpenFileAt is dispatched.
    let click_pos = Pos2::new(template_pos.x + 8.0, template_pos.y + 4.0);
    let _ = run_headless_ui(
        &egui_ctx,
        vec2(420.0, 720.0),
        vec![
            Event::PointerMoved(click_pos),
            Event::PointerButton {
                pos: click_pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
            Event::PointerButton {
                pos: click_pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            },
        ],
        |ui| {
            let mut ctx = InspectorContext {
                preview: &shell.preview_store.preview,
                timeline: shell.document_store.source.document.active_timeline(),
                composition: shell.document_store.source.document.composition.as_ref(),
                active_scene: None,
                selected_actors: &mut selected,
                commands: &mut commands,
                scene_dimensions: SceneDimensions::default(),
                raw_statements: shell.document_store.source.document.raw_statements.as_deref(),
                source_path: &main_path,
                source_text: shell.document_store.source.text(),
                source_current: true,
                session_overrides: &shell.document_store.source.document.session_overrides,
            };
            inspector_panel_ui(&mut ctx, ui);
        },
    );

    let opened = commands.pop_front();
    assert!(
        matches!(
            opened,
            Some(ShellAction::Command(Command::OpenFileAt(ref p, 1, _)))
                if std::fs::canonicalize(p).ok() == std::fs::canonicalize(&widgets_path).ok()
        ),
        "expected OpenFileAt(widgets.amx, line 1, ..), got {opened:?}"
    );
}

#[test]
fn video_clip_inspector_and_media_import_source_patch_support_undo() {
    // 1. Verify VideoClip card renders probed resolution, FPS, codecs, rotation, and trim range.
    let mut cache = animatix::timeline::assets::AssetCache::new();
    cache.set_video_loader(Arc::new(MockVideoLoader));
    let src = "config { duration: 4 }\n#0.5s\n  broll: Video, source: \"demo.mp4\", in_point: 1s, out_point: 4s, fit: \"cover\", end_behavior: \"hold\", playback_rate: 1.5\n";
    let (ast, errs) = animatix_syntax::parser::parse_source(src);
    assert!(errs.is_empty(), "{errs:?}");
    let report = BuildTarget::build_with_options(
        &ast.unwrap(),
        &Default::default(),
        None,
        BuildOptions::default().with_asset_cache(Arc::new(cache)),
    );
    let BuildTarget::SingleScene(timeline) = report.output else {
        panic!("expected single scene");
    };

    let preview = PreviewPaneState::new(4.0, SceneDimensions::default());
    let mut selected = ActorSelection::default();
    selected.pick(ActorTarget::new(None, "broll"), false);
    let mut commands = ActionQueue::default();
    let session_overrides = Default::default();
    let egui_ctx = egui::Context::default();
    let texts = run_headless_ui(&egui_ctx, vec2(420.0, 720.0), Vec::new(), |ui| {
        let mut ctx = InspectorContext {
            preview: &preview,
            timeline: Some(&timeline),
            composition: None,
            active_scene: None,
            selected_actors: &mut selected,
            commands: &mut commands,
            scene_dimensions: SceneDimensions::default(),
            raw_statements: None,
            source_path: std::path::Path::new("scene.amx"),
            source_text: src,
            source_current: false,
            session_overrides: &session_overrides,
        };
        inspector_panel_ui(&mut ctx, ui);
    });
    assert!(texts.iter().any(|(t, _)| t.contains("1920 × 1080")), "{texts:?}");
    assert!(texts.iter().any(|(t, _)| t.contains("60.00 fps")), "{texts:?}");
    assert!(texts.iter().any(|(t, _)| t.contains("h264 / aac")), "{texts:?}");
    assert!(texts.iter().any(|(t, _)| t.contains("90°")), "{texts:?}");
    assert!(texts.iter().any(|(t, _)| t.contains("cover · hold")), "{texts:?}");

    // 2. Verify Media Import copies into project `assets/`, leaves buffer untouched until
    //    explicit SourcePatch application, and cleanly reverts via Command::Undo.
    let dir = tempfile::tempdir().expect("tempdir");
    let external_media = dir.path().join("intro-voice.wav");
    std::fs::write(&external_media, b"RIFFfakewav").expect("write external media");
    let project_dir = dir.path().join("proj");
    std::fs::create_dir_all(&project_dir).expect("create proj");
    let scene_file = project_dir.join("main.amx");
    let initial_source = "config { duration: 3 }\n#0s\n  hero: Text(\"Hello\"), at: center\n";
    std::fs::write(&scene_file, initial_source).expect("write main.amx");

    let mut shell = GuiShell::load(scene_file.clone(), false);
    let draft = stage_media_import(&scene_file, &external_media).expect("stage media import");
    assert!(project_dir.join("assets/intro-voice.wav").is_file());
    assert_eq!(
        draft.snippet,
        "intro_voice: Audio, source: \"assets/intro-voice.wav\""
    );
    // Staging alone MUST NOT mutate the editor buffer!
    assert_eq!(shell.document_store.source.text(), initial_source);

    let patch = plan_insert_at_end_of_scene(
        &shell.document_store.source.editor,
        shell.document_store.source.epoch(),
        None,
        &draft.snippet,
    )
    .expect("plan insert patch");
    shell.handle_action(Command::ApplySourcePatch(patch).into());
    assert!(
        shell.document_store.source.text().contains(&draft.snippet),
        "expected snippet in updated buffer: {}",
        shell.document_store.source.text()
    );

    shell.handle_action(Command::Undo.into());
    assert_eq!(
        shell.document_store.source.text(),
        initial_source,
        "Undo must restore exact original buffer"
    );

    // 3. Multi-scene CRLF buffer: minimal SourcePatch range, CRLF preserved, and absent imported
    //    scene rejected cleanly instead of mutating the wrong scene.
    let multi_crlf = "#intro\r\n#0s\r\n  a: Text(\"A\")\r\n\r\n#outro\r\n#0s\r\n  b: Text(\"B\")\r\n";
    let crlf_file = project_dir.join("multi.amx");
    std::fs::write(&crlf_file, multi_crlf).expect("write multi.amx");
    let mut crlf_shell = GuiShell::load(crlf_file, false);
    assert!(
        plan_insert_at_end_of_scene(
            &crlf_shell.document_store.source.editor,
            crlf_shell.document_store.source.epoch(),
            Some("imported_external_scene"),
            &draft.snippet,
        )
        .is_none(),
        "must not insert into wrong file when active_scene is absent from multi-scene buffer"
    );
    let intro_patch = plan_insert_at_end_of_scene(
        &crlf_shell.document_store.source.editor,
        crlf_shell.document_store.source.epoch(),
        Some("intro"),
        &draft.snippet,
    )
    .expect("plan insert into #intro");
    assert!(
        intro_patch.range().start > 0 && intro_patch.range().end < multi_crlf.len(),
        "expected minimal interior byte-range patch, got {:?}",
        intro_patch.range()
    );
    crlf_shell.handle_action(Command::ApplySourcePatch(intro_patch).into());
    let updated_crlf = crlf_shell.document_store.source.text().to_string();
    assert!(updated_crlf.contains(&format!("  {}\r\n\r\n#outro", draft.snippet)));
    assert!(!updated_crlf.replace("\r\n", "").contains('\n'), "CRLF endings must be preserved");
}

#[test]
fn storyboard_tab_toggles_cleanly_renders_pacing_badges_and_clicks_to_seek() {
    let dir = tempfile::tempdir().expect("tempdir");
    let scene_path = dir.path().join("story.amx");
    std::fs::write(
        &scene_path,
        r#"config { duration: 3 }
#0s
#cue:opening
  subs: Captions {
    c1: Cue, text: "A very fast caption line packed into less than half a second of screen dwell.", start: 0.25s, end: 0.75s
  }
  card: Rect((200, 80)), at: center
#0.3s
#cue:rapid_beat
  card.opacity = 0.8 [0.2s]
#1.6s
#cue:settle
  card.opacity = 1.0 [0.4s]
"#,
    )
    .expect("write story.amx");

    let mut shell = GuiShell::load(scene_path, false);
    assert!(
        shell
            .ui_store
            .view
            .tree
            .tiles
            .find_pane(&WorkspaceTab::Storyboard)
            .is_none()
    );

    // Focus via DemoTab::Storyboard and co-exist cleanly with Curves & Timeline.
    shell.handle_action(ViewAction::FocusTab(DemoTab::Storyboard).into());
    assert!(persistence::pane_visible(
        &shell.ui_store.view.tree,
        WorkspaceTab::Storyboard
    ));
    shell.handle_action(ViewAction::ShowCurves.into());
    assert!(
        shell
            .ui_store
            .view
            .tree
            .tiles
            .find_pane(&WorkspaceTab::Storyboard)
            .is_some()
    );
    assert!(
        shell
            .ui_store
            .view
            .tree
            .tiles
            .find_pane(&WorkspaceTab::Curves)
            .is_some()
    );

    // Render Storyboard panel headlessly, verify pacing badges, and click `@rapid_beat` to seek.
    let egui_ctx = egui::Context::default();
    let mut commands = ActionQueue::default();
    let texts = run_headless_ui(&egui_ctx, vec2(780.0, 260.0), Vec::new(), |ui| {
        let doc = &shell.document_store.source.document;
        let mut sb_ctx = StoryboardContext {
            generation: shell.document_store.generation.0,
            preview: &shell.preview_store.preview,
            timeline: doc.timeline.as_ref(),
            composition: doc.composition.as_ref(),
            active_scene: doc.active_scene.as_deref(),
            diagnostics: &doc.diagnostics,
            commands: &mut commands,
        };
        storyboard_panel_ui(&mut sb_ctx, ui);
    });
    assert!(
        texts.iter().any(|(t, _)| t.contains("SHORT_DWELL")),
        "expected SHORT_DWELL badge in {texts:?}"
    );
    assert!(
        texts.iter().any(|(t, _)| t.contains("HIGH_CPS")),
        "expected HIGH_CPS badge in {texts:?}"
    );
    let (_, beat_pos) = texts
        .iter()
        .find(|(t, _)| t.contains("@rapid_beat"))
        .expect("expected @rapid_beat row");

    let click_pos = Pos2::new(beat_pos.x + 12.0, beat_pos.y + 4.0);
    let _ = run_headless_ui(
        &egui_ctx,
        vec2(780.0, 260.0),
        vec![
            Event::PointerMoved(click_pos),
            Event::PointerButton {
                pos: click_pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
            Event::PointerButton {
                pos: click_pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            },
        ],
        |ui| {
            let doc = &shell.document_store.source.document;
            let mut sb_ctx = StoryboardContext {
                generation: shell.document_store.generation.0,
                preview: &shell.preview_store.preview,
                timeline: doc.timeline.as_ref(),
                composition: doc.composition.as_ref(),
                active_scene: doc.active_scene.as_deref(),
                diagnostics: &doc.diagnostics,
                commands: &mut commands,
            };
            storyboard_panel_ui(&mut sb_ctx, ui);
        },
    );
    let seek_action = commands.pop_front();
    assert!(
        matches!(seek_action, Some(ShellAction::Command(Command::ScrubTo(t))) if (t - 0.3).abs() < 1e-6),
        "expected ScrubTo(0.3), got {seek_action:?}"
    );

    // Toggle off Storyboard while Curves stays open, then close Curves and verify Timeline unwraps cleanly.
    shell.handle_action(ViewAction::ShowStoryboard.into());
    assert!(
        shell
            .ui_store
            .view
            .tree
            .tiles
            .find_pane(&WorkspaceTab::Storyboard)
            .is_none()
    );
    shell.handle_action(ViewAction::ShowCurves.into());
    assert!(persistence::pane_visible(
        &shell.ui_store.view.tree,
        WorkspaceTab::Timeline
    ));
}
