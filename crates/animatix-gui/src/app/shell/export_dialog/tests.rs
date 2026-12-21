use super::*;

#[test]
fn restore_defaults_keeps_target_but_resets_encoding() {
    let mut state = ExportDialogState {
        format: ExportFormat::WebP,
        width: 640,
        height: 360,
        fps: 12,
        duration_s: 9.0,
        hold_s: 4.0,
        auto_duration: false,
        export_scope: ExportScope::WholeComposition,
        output_path: "custom/path.webp".to_string(),
        encoding: animatix_render::encode::ExportSettings {
            video_codec: animatix_render::encode::VideoCodec::H264Vaapi,
            h264_preset: animatix_render::encode::H264Preset::Veryslow,
            ..Default::default()
        },
        ..ExportDialogState::default()
    };
    let defaults = ExportDialogState::default();
    state.restore_encoding_defaults(animatix::timeline::SceneDimensions {
        width: 1080,
        height: 1920,
    });

    assert_eq!((state.width, state.height), (1080, 1920));
    assert!(state.follow_canvas);
    assert_eq!(state.fps, defaults.fps);
    assert_eq!(state.duration_s, defaults.duration_s);
    assert_eq!(state.encoding.video_codec, defaults.encoding.video_codec);
    assert_eq!(state.encoding.h264_preset, defaults.encoding.h264_preset);
    assert_eq!(state.format, ExportFormat::WebP);
    assert_eq!(state.export_scope, ExportScope::WholeComposition);
    assert_eq!(state.output_path, "custom/path.webp");
}

#[test]
fn switching_format_updates_suggested_filename_and_preserves_custom_path() {
    let mut shell = GuiShell::load(PathBuf::from("glass.amx"), false);
    shell.set_export_format(ExportFormat::Video);
    shell.update_default_export_filename();
    let video = PathBuf::from(&shell.export_store.export_state.output_path);
    assert_eq!(video.extension().unwrap(), "mp4");

    shell.set_export_format(ExportFormat::Image);
    assert_eq!(
        PathBuf::from(&shell.export_store.export_state.output_path),
        video.with_extension("png")
    );
    shell.set_export_format(ExportFormat::WebP);
    assert_eq!(
        PathBuf::from(&shell.export_store.export_state.output_path),
        video.with_extension("webp")
    );

    shell.export_store.export_state.output_path = "custom/frame.png".into();
    shell.set_export_format(ExportFormat::Image);
    assert_eq!(shell.export_store.export_state.output_path, "custom/frame.png");
}

#[test]
fn export_build_readiness_tracks_pending_and_failed_builds() {
    let dir = crate::app::test_support::TestTempDir::new("export-readiness");
    let path = dir.path().join("scene.amx");
    std::fs::write(&path, "#0s\nbox: Rect\n").unwrap();
    let mut shell = GuiShell::load(path, false);
    assert!(shell.export_build_is_ready());

    shell.preview_store.in_flight_rebuild = Some(crate::app::document::rebuild::RebuildToken(1));
    assert!(!shell.export_build_is_ready());
    shell.preview_store.in_flight_rebuild = None;
    assert!(shell.export_build_is_ready());

    shell.document_store.source.document.last_rebuild_error = Some("missing asset".into());
    assert!(!shell.export_build_is_ready());
    shell.document_store.source.document.last_rebuild_error = None;
    assert!(shell.export_build_is_ready());
}

#[test]
fn export_submission_rechecks_source_after_dialog_opened() {
    let mut shell = GuiShell::load(PathBuf::from("missing-export-boundary.amx"), false);
    shell.document_store = crate::app::test_support::make_document_store("#0s\n");
    shell.handle_action(crate::app::commands::Command::EditorChanged.into());
    shell.start_export();
    assert!(matches!(shell.export_store.export_status, ExportStatus::Failed(ref error)
        if error.canonical().contains("current source")));
    assert!(shell.export_store.export_thread.is_none());
}

#[test]
fn export_submission_waits_for_an_externally_replaced_entry_file() {
    let dir = crate::app::test_support::TestTempDir::new("export-entry");
    let entry = dir.path().join("scene.amx");
    std::fs::write(&entry, "#0s\nold: Rect\n").unwrap();
    let mut shell = GuiShell::load(entry.clone(), false);
    shell.set_export_format(ExportFormat::Image);
    assert!(shell.export_build_is_ready());

    let replacement = dir.path().join("replacement.amx");
    let updated = "#0s\nfresh: Rect\n";
    std::fs::write(&replacement, updated).unwrap();
    std::fs::rename(replacement, &entry).unwrap();
    shell.start_export();

    assert!(matches!(shell.export_store.export_status, ExportStatus::Failed(ref error)
        if error.canonical().contains("current source")));
    assert!(shell.export_store.export_thread.is_none());
    assert_eq!(shell.document_store.source.editor.text(), updated);

    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(10);
    while !shell.export_build_is_ready() {
        assert!(Instant::now() < deadline, "replaced entry did not rebuild");
        shell.prepare_frame();
        std::thread::sleep(Duration::from_millis(2));
    }

    std::fs::remove_file(entry).unwrap();
    for _ in 0..2 {
        shell.start_export();
        assert!(matches!(shell.export_store.export_status, ExportStatus::Failed(_)));
        assert!(shell.export_store.export_thread.is_none());
    }
}

#[test]
fn export_submission_waits_for_a_changed_transitive_import_before_its_event_is_drained() {
    use std::fs;
    use std::time::{Duration, Instant};

    use animatix::scene::{Color, Draw, DrawBrush};

    let dir = crate::app::test_support::TestTempDir::new("export-import");
    let entry = dir.path().join("scene.amx");
    let leaf = dir.path().join("colors.amx");
    fs::write(
        &entry,
        "import \"./theme.amx\" as theme\nconfig { duration: 5 }\n#0s\n  box: Rect, color: theme::accent",
    )
    .unwrap();
    fs::write(
        dir.path().join("theme.amx"),
        "import \"./colors.amx\" as colors\npub let accent = colors::tint",
    )
    .unwrap();
    fs::write(&leaf, "pub let tint = (1.0,0.0,0.0,1.0)").unwrap();
    let mut shell = GuiShell::load(entry, false);
    shell.set_export_format(ExportFormat::Image);
    shell.check_hot_reload(Instant::now());
    assert!(shell.export_build_is_ready());

    let swap = dir.path().join("replacement.tmp");
    fs::write(&swap, "pub let tint = (0.0,0.0,1.0,1.0)").unwrap();
    fs::rename(swap, &leaf).unwrap();
    shell.start_export();
    assert!(matches!(shell.export_store.export_status, ExportStatus::Failed(ref error)
        if error.canonical().contains("current source")));
    assert!(shell.export_store.export_thread.is_none());
    assert!(shell.preview_store.pending_rebuild_at.is_some());

    let deadline = Instant::now() + Duration::from_secs(10);
    while !shell.export_build_is_ready() {
        assert!(Instant::now() < deadline, "fresh import did not rebuild");
        shell.prepare_frame();
        std::thread::sleep(Duration::from_millis(2));
    }
    let document = &shell.document_store.source.document;
    let scene = document.active_timeline().unwrap().evaluate(0.0, document.scene_dimensions);
    assert!(scene.draws().iter().any(|draw| matches!(draw,
        Draw::Fill { brush: DrawBrush::Solid(color), .. }
        | Draw::FillRect { brush: DrawBrush::Solid(color), .. }
            if *color == Color::from_rgba8(0, 0, 255, 255)
    )));
}

#[test]
fn export_submission_waits_for_transcript_changed_before_the_first_frame() {
    let dir = crate::app::test_support::TestTempDir::new("export-transcript");
    let entry = dir.path().join("scene.amx");
    let transcript = dir.path().join("voice.speech.json");
    std::fs::write(
        &entry,
        r#"config { duration: 5 }
voice: Audio, source: "voice.wav", transcript: "voice.speech.json"
box: Rect, opacity: 0
#voice@cue
  box.opacity = 1"#,
    )
    .unwrap();
    std::fs::write(&transcript, r#"{"markers":{"cue":1.0},"segments":[]}"#).unwrap();
    let mut shell = GuiShell::load(entry, false);
    shell.set_export_format(ExportFormat::Image);
    assert!(shell.export_build_is_ready());

    let replacement = dir.path().join("replacement.tmp");
    std::fs::write(&replacement, r#"{"markers":{"cue":3.25},"segments":[]}"#).unwrap();
    std::fs::rename(replacement, transcript).unwrap();
    shell.start_export();
    assert!(matches!(shell.export_store.export_status, ExportStatus::Failed(ref error)
        if error.canonical().contains("current source")));
    assert!(shell.export_store.export_thread.is_none());

    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(10);
    while !shell.export_build_is_ready() {
        assert!(Instant::now() < deadline, "fresh transcript did not rebuild");
        shell.prepare_frame();
        std::thread::sleep(Duration::from_millis(2));
    }
    let document = &shell.document_store.source.document;
    assert_eq!(
        document
            .active_timeline()
            .unwrap()
            .transcript("voice")
            .unwrap()
            .find_marker("cue"),
        Some(3.25)
    );
}

#[test]
fn draft_warning_follows_the_visible_subtitle_and_clears_after_readoption() {
    use std::collections::HashMap;

    use crate::app::document::narration::{AdoptedVoiceover, VoiceoverHistory};
    use crate::app::test_support::document_store_loaded;
    use animatix_syntax::narration::paragraphs;

    let script = "/// 第一段。\n\n/// 第二段。 [draft]\n";
    let source = format!(
        "config {{ duration: 5 }}\nnarration: Audio, source: \"audio.wav\", transcript: \"timing.speech.json\"\n\
         narration_captions: Captions, source: \"narration\", opacity: 1\n{script}\n#0s\n  shape: Rect\n"
    );
    let (dir, mut store) = document_store_loaded("#0s\n  shape: Rect\n");
    let script_paragraphs = paragraphs(script);
    let first = script_paragraphs[0].id();
    let second = script_paragraphs[1].id();
    let old = paragraphs("/// 第二段。\n")[0].id();
    let timing = dir.path().join("timing.speech.json");

    let transcript = |second_id: &str, text: &str| {
        serde_json::json!({
            "narration_takes": {
                &first: {"start":0,"end":1},
                second_id: {"start":1,"end":2}
            },
            "segments": [
                {"start":0.25,"end":1.15,"text":"第一段。"},
                {"start":2.15,"end":3.65,"text":text}
            ]
        })
        .to_string()
    };
    std::fs::write(&timing, transcript(&old, "第二段。")).unwrap();
    store.source.replace_text(source.clone());
    store.source.document.rebuild().unwrap();
    let mut history = VoiceoverHistory {
        mixes: HashMap::from([(
            None,
            HashMap::from([
                (
                    first.clone(),
                    AdoptedVoiceover {
                        selector: first.clone(),
                        text: "第一段。".into(),
                    },
                ),
                (
                    second.clone(),
                    AdoptedVoiceover {
                        selector: old,
                        text: "第二段。".into(),
                    },
                ),
            ]),
        )]),
        ..Default::default()
    };
    let mut state = ExportDialogState {
        format: ExportFormat::Image,
        time_s: 3.0,
        ..Default::default()
    };
    let affected = |store: &crate::app::stores::DocumentStore,
                    history: &VoiceoverHistory,
                    state: &ExportDialogState| {
        let target = store.source.document.export_target(ExportScope::ActiveScene).unwrap();
        narration::affected_paragraphs(&store.source, history, target, state)
    };

    let warning = affected(&store, &history, &state);
    assert_eq!(warning.len(), 1);
    assert!(warning[0].snippet.contains("第二段"));
    assert_eq!(warning[0].effect, "gui-export-draft-subtitles");
    state.time_s = 0.5;
    assert!(affected(&store, &history, &state).is_empty());
    state.time_s = 3.0;
    state.format = ExportFormat::WebP;
    assert_eq!(affected(&store, &history, &state), warning);

    let hidden =
        source.replace("source: \"narration\", opacity: 1", "source: \"narration\", opacity: 0");
    store.source.replace_text(hidden);
    store.source.document.rebuild().unwrap();
    assert!(affected(&store, &history, &state).is_empty());
    state.format = ExportFormat::Video;
    assert_eq!(affected(&store, &history, &state)[0].effect, "gui-export-draft-audio");
    state.format = ExportFormat::Gif;
    assert!(affected(&store, &history, &state).is_empty());

    let updated = "第二段。 [draft]";
    std::fs::write(dir.path().join("timing-new.speech.json"), transcript(&second, updated))
        .unwrap();
    store
        .source
        .replace_text(source.replace("timing.speech.json", "timing-new.speech.json"));
    store.source.document.rebuild().unwrap();
    history.mixes.get_mut(&None).unwrap().insert(
        second.clone(),
        AdoptedVoiceover {
            selector: second,
            text: updated.into(),
        },
    );
    state.format = ExportFormat::Image;
    assert!(affected(&store, &history, &state).is_empty());
}

#[test]
fn draft_confirmation_cannot_bypass_an_unresolved_time_binding() {
    use animatix_syntax::narration::{AnchorEdge, NarrationAnchor, encode_anchor};

    let marker = encode_anchor(&NarrationAnchor {
        paragraph: "Old passage.".into(),
        paragraph_occurrence: 1,
        phrase: None,
        phrase_occurrence: 1,
        edge: AnchorEdge::Start,
    })
    .unwrap();
    let source = format!(
        "card: Rect, opacity: 0\n/// New passage.\n#narration@{marker}\n  card.opacity = 1\n"
    );
    let mut shell = GuiShell::load(PathBuf::from("missing-export-boundary.amx"), false);
    shell.document_store = crate::app::test_support::make_document_store(&source);
    shell.submit_export(Some(vec![narration::AffectedParagraph {
        scene: None,
        number: 1,
        snippet: "New passage.".into(),
        effect: "gui-export-draft-subtitles",
    }]));
    assert!(matches!(shell.export_store.export_status, ExportStatus::Failed(ref error)
        if error.canonical().contains("Resolve the narration binding")));
    assert!(shell.export_store.export_thread.is_none());
}

#[test]
fn export_current_time_uses_the_selected_scope_and_preserves_exact_cues() {
    use crate::app::test_support::document_store_loaded;

    let (_dir, store) = document_store_loaded(
        "config { canvas_size: (480, 270) }
         # First
config { duration: 4.115 }
#0s
box: Rect
#4.115s
play Second
         # Second
config { duration: 3 }
#0s
box: Rect
",
    );
    let mut document = store.source.document;
    document.active_scene = Some("Second".into());

    let active = document.export_target(ExportScope::ActiveScene).unwrap();
    let whole = document.export_target(ExportScope::WholeComposition).unwrap();
    let cue = 5.138_f64;
    assert_eq!(active.duration_s(), 3.0);
    assert_eq!(whole.duration_s(), 7.115);
    assert_eq!(active.time_at_playhead(4.115), 0.0);
    assert!(active.time_at_playhead(cue.next_down()) < 1.023);
    assert_eq!(active.time_at_playhead(cue), 1.023);
    assert_eq!(whole.time_at_playhead(cue), cue);
    assert_eq!(active.time_at_playhead(7.115), 3.0);
    assert_eq!(active.time_at_playhead(1.0), 0.0);
}

#[test]
fn switching_export_scope_keeps_the_selected_timestamp_on_the_new_axis() {
    let (dir, store) = crate::app::test_support::document_store_loaded(
        "# First\nconfig { duration: 4.115 }\n#0s\na: Rect\n\
         # Second\nconfig { duration: 3 }\n#0s\nb: Rect\n",
    );
    let mut shell = GuiShell::load(dir.path().join("scene.amx"), false);
    shell.document_store = store;
    shell.document_store.source.document.active_scene = Some("Second".into());

    shell.export_store.export_state.time_s = 1.023;
    shell.set_export_scope(ExportScope::WholeComposition);
    assert_eq!(shell.export_store.export_state.time_s, 5.138);
    shell.set_export_scope(ExportScope::ActiveScene);
    assert_eq!(shell.export_store.export_state.time_s, 1.023);

    shell.set_export_scope(ExportScope::WholeComposition);
    shell.export_store.export_state.time_s = 0.5;
    shell.set_export_scope(ExportScope::ActiveScene);
    assert_eq!(shell.export_store.export_state.time_s, 0.0);
    assert_eq!(shell.export_store.export_state.export_scope, ExportScope::ActiveScene);
}

#[test]
fn export_defaults_to_a_format_the_build_can_export() {
    assert_eq!(ExportDialogState::default().format, ExportFormat::Video);
}

#[test]
fn video_formats_require_ffmpeg_while_gif_and_stills_do_not() {
    assert!(ExportFormat::Video.needs_ffmpeg());
    assert!(ExportFormat::WebM.needs_ffmpeg());
    assert!(ExportFormat::Mov.needs_ffmpeg());
    assert!(!ExportFormat::Gif.needs_ffmpeg());
    assert!(!ExportFormat::Image.needs_ffmpeg());
    assert!(!ExportFormat::WebP.needs_ffmpeg());
}

#[test]
fn static_formats_offer_still_presets_without_frame_rates() {
    use super::settings::{apply_preset_by_index, preset_labels_for_format};

    for format in [ExportFormat::Image, ExportFormat::WebP] {
        let labels = preset_labels_for_format(format);
        assert_eq!(labels, vec!["720p", "1080p", "4K"], "{format:?}");
        assert!(
            labels.iter().all(|label| !label.contains("30") && !label.contains("60")),
            "still preset should not include frame rates: {labels:?}"
        );
    }
    for format in [
        ExportFormat::Video,
        ExportFormat::Gif,
        ExportFormat::WebM,
        ExportFormat::Mov,
    ] {
        let labels = preset_labels_for_format(format);
        assert_eq!(
            labels,
            vec![
                "720p30",
                "1080p30",
                "1080p60",
                "4k30",
                "shorts-1080p",
                "square-1080p"
            ],
            "{format:?}"
        );
    }

    let mut state = ExportDialogState {
        format: ExportFormat::Image,
        fps: 24,
        ..Default::default()
    };
    apply_preset_by_index(&mut state, ExportFormat::Image, 2);
    assert!(!state.follow_canvas);
    assert_eq!((state.width, state.height), (3840, 2160));
    assert_eq!(state.fps, 24, "still presets should not alter motion fps");
}

#[test]
fn export_file_dialog_seed_uses_current_path_or_suggested_fallback() {
    use super::settings::export_file_dialog_seed;

    let suggested = PathBuf::from("/tmp/workspace/demo_export.webp");
    let mut state = ExportDialogState {
        format: ExportFormat::WebP,
        output_path: String::new(),
        ..Default::default()
    };
    let seed = export_file_dialog_seed(&state, &suggested);
    assert_eq!(seed.directory.as_deref(), Some(std::path::Path::new("/tmp/workspace")));
    assert_eq!(seed.file_name, "demo_export.webp");
    assert_eq!(seed.extension, "webp");

    state.format = ExportFormat::Mov;
    state.output_path = "/exports/renders/final_cut.mov".to_owned();
    let seed = export_file_dialog_seed(&state, &suggested);
    assert_eq!(seed.directory.as_deref(), Some(std::path::Path::new("/exports/renders")));
    assert_eq!(seed.file_name, "final_cut.mov");
    assert_eq!(seed.extension, "mov");

    state.format = ExportFormat::Image;
    state.output_path = "frame_01".to_owned();
    let seed = export_file_dialog_seed(&state, &suggested);
    assert_eq!(seed.directory.as_deref(), Some(std::path::Path::new("/tmp/workspace")));
    assert_eq!(seed.file_name, "frame_01.png");
    assert_eq!(seed.extension, "png");
}

#[test]
fn export_dialog_height_adapts_to_selected_format() {
    let mut shell = GuiShell::load(PathBuf::from("missing-export-height.amx"), false);
    shell.export_store.export_state.output_path = "/tmp/out.png".to_owned();
    let ctx = egui::Context::default();
    crate::fonts::install_fonts(&ctx);

    let mut measure = |format| {
        shell.export_store.export_state.format = format;
        let mut measured = 0.0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            measured = shell.export_form_height(ui, 560.0);
        });
        out.textures_delta.clear();
        measured
    };

    let image_h = measure(ExportFormat::Image);
    let webp_h = measure(ExportFormat::WebP);
    let gif_h = measure(ExportFormat::Gif);
    let video_h = measure(ExportFormat::Video);
    assert_eq!(image_h, webp_h);
    assert!(image_h < gif_h, "still height ({image_h}) should be tighter than GIF ({gif_h})");
    assert!(gif_h < video_h, "GIF height ({gif_h}) should be tighter than Video ({video_h})");
    assert!(image_h < 460.0, "still tab should not keep excess blank height: {image_h}");
}

#[test]
fn ffmpeg_consent_and_progress_modals_render_headlessly() {
    use animatix_render::encode::ffmpeg_download::{
        DownloadPhase, DownloadProgress, FfmpegDownloadSpec,
    };

    let mut shell = GuiShell::load(PathBuf::from("ffmpeg-modal.amx"), false);
    let spec = FfmpegDownloadSpec {
        version: "9.1",
        provider: "Martin Riedl",
        license: "LGPL-3.0",
        url: "https://example.invalid/ffmpeg.zip",
        sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        size_bytes: 33_573_944,
        binary_name: "ffmpeg",
    };
    let dest = PathBuf::from("/tmp/test-ffmpeg/ffmpeg");
    shell.export_store.export_dialog_open = true;
    shell.export_store.export_status = ExportStatus::ConfirmFfmpegDownload {
        spec: spec.clone(),
        dest: dest.clone(),
        confirmed_narration: None,
    };

    let ctx = egui::Context::default();
    crate::fonts::install_fonts(&ctx);

    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        shell.render_ffmpeg_download_modal(ui.ctx());
    });
    assert!(!out.shapes.is_empty(), "consent modal should emit UI shapes");
    out.textures_delta.clear();
    assert!(matches!(
        shell.export_store.export_status,
        ExportStatus::ConfirmFfmpegDownload { .. }
    ));

    // Closing the export dialog dismisses the consent prompt back to Idle.
    shell.export_store.export_dialog_open = false;
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        shell.render_ffmpeg_download_modal(ui.ctx());
    });
    out.textures_delta.clear();
    assert!(matches!(shell.export_store.export_status, ExportStatus::Idle));

    // Verify all download phases render cleanly.
    shell.export_store.export_dialog_open = true;
    shell.export_store.export_status = ExportStatus::DownloadingFfmpeg {
        spec,
        dest,
        confirmed_narration: None,
    };
    for phase in [
        DownloadPhase::Downloading,
        DownloadPhase::Verifying,
        DownloadPhase::Extracting,
        DownloadPhase::Installing,
    ] {
        *shell.export_store.ffmpeg_download_progress.lock().unwrap() = Some(DownloadProgress {
            phase,
            downloaded_bytes: 16_000_000,
            total_bytes: Some(33_573_944),
        });
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            shell.render_ffmpeg_download_modal(ui.ctx());
        });
        assert!(!out.shapes.is_empty(), "downloading modal ({phase:?}) should emit UI shapes");
        out.textures_delta.clear();
    }
}

#[test]
fn running_export_job_requests_periodic_repaint() {
    let mut shell = GuiShell::load(PathBuf::from("running-export.amx"), false);
    shell.export_store.export_dialog_open = true;
    shell.export_store.export_state.format = ExportFormat::Video;
    shell.export_store.export_status = ExportStatus::Running;
    shell.export_store.export_start_time = Some(std::time::Instant::now());
    shell.export_store.export_total_frames = 60;
    shell
        .export_store
        .export_progress
        .store(15, std::sync::atomic::Ordering::Relaxed);

    let ctx = egui::Context::default();
    crate::fonts::install_fonts(&ctx);
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 700.0),
            )),
            ..Default::default()
        },
        |ui| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(356.0, 80.0));
            shell.render_export_job(ui, rect);
        },
    );
    out.textures_delta.clear();
    let repaint_after = out
        .viewport_output
        .values()
        .map(|v| v.repaint_delay)
        .min()
        .unwrap_or(std::time::Duration::MAX);
    assert!(
        repaint_after <= std::time::Duration::from_millis(100),
        "running export must schedule repaint <= 100ms, got {repaint_after:?}"
    );
}

#[test]
fn bare_relative_output_path_passes_validation() {
    let state = ExportDialogState::default();
    let result = super::actions::validate_export(&state, std::path::Path::new("demo.mp4"), 5.0);
    assert!(result.is_ok(), "bare relative filename should be valid: {result:?}");
}

#[test]
fn suggest_export_filename_handles_bare_relative_document_path() {
    let shell = GuiShell::load(PathBuf::from("untitled.amx"), false);
    let suggested = shell.suggest_export_filename();
    assert_eq!(suggested, PathBuf::from("./untitled_export.mp4"));
    let result = super::actions::validate_export(&shell.export_store.export_state, &suggested, 5.0);
    assert!(result.is_ok(), "suggested path should pass validation: {result:?}");
}

#[test]
fn webm_export_preserves_user_encoding_settings() {
    let mut state = ExportDialogState {
        format: ExportFormat::WebM,
        ..Default::default()
    };
    state.encoding.max_render_threads = animatix_render::encode::MaxRenderThreads::Fixed(3);

    let effective = super::actions::effective_export_settings(&state);
    assert_eq!(effective.video_codec, animatix_render::encode::VideoCodec::Vp9);
    assert!(matches!(
        effective.max_render_threads,
        animatix_render::encode::MaxRenderThreads::Fixed(3)
    ));
}
