use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::app::GuiShell;
use crate::app::document::rebuild::RebuildResponse;
use crate::app::handlers::file::{handle_rebuild_response, handle_rebuild_submit};
use crate::app::test_support::TestTempDir;

const ENTRY: &str = r#"import "./theme.amx" as theme
config { duration: 5 }
#0s
  box: Rect, color: theme::accent"#;
const RED: &str = "pub let tint = (1.0,0.0,0.0,1.0)";
const BLUE: &str = "pub let tint = (0.0,0.0,1.0,1.0)";

struct Project {
    dir: TestTempDir,
    entry: PathBuf,
    leaf: PathBuf,
}

impl Project {
    fn new() -> Self {
        Self::with_depth(2)
    }

    fn with_depth(depth: usize) -> Self {
        assert!(depth >= 2);
        let dir = TestTempDir::new("import-watch");
        let entry = dir.path().join("main.amx");
        let leaf = dir.path().join("palette/colors/color.amx");
        fs::write(&entry, ENTRY).unwrap();
        for i in 0..depth - 1 {
            let name = if i == 0 {
                "theme.amx".to_owned()
            } else {
                format!("hop{i}.amx")
            };
            let next = if i + 2 == depth {
                "palette/colors/color.amx".to_owned()
            } else {
                format!("hop{}.amx", i + 1)
            };
            let binding = if i == 0 { "accent" } else { "tint" };
            fs::write(
                dir.path().join(name),
                format!("import \"./{next}\" as colors\npub let {binding} = colors::tint"),
            )
            .unwrap();
        }
        Self { dir, entry, leaf }
    }

    fn change(&self, text: &str) {
        fs::create_dir_all(self.leaf.parent().unwrap()).unwrap();
        let swap = self.dir.path().join("ready.tmp");
        fs::write(&swap, text).unwrap();
        fs::rename(swap, &self.leaf).unwrap();
    }

    fn open(&self) -> GuiShell {
        GuiShell::load(self.entry.clone(), false)
    }
}

fn next_response(shell: &mut GuiShell) -> RebuildResponse {
    handle_rebuild_submit(
        &mut shell.rebuild_worker,
        &shell.document_store,
        &mut shell.preview_store,
    );
    let response = shell.rebuild_worker.wait_for_response();
    assert_eq!(shell.preview_store.in_flight_rebuild, Some(response.token));
    response
}

fn accept(shell: &mut GuiShell, response: RebuildResponse) {
    handle_rebuild_response(
        &mut shell.document_store,
        &mut shell.preview_store,
        &mut shell.ui_store,
        response,
    );
}

fn rebuild(shell: &mut GuiShell) {
    let result = next_response(shell);
    accept(shell, result);
}

fn has_error(shell: &GuiShell) -> bool {
    shell.document_store.source.document.last_rebuild_error.is_some()
}

fn await_build_source_change(shell: &mut GuiShell) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        shell.check_hot_reload(Instant::now());
        if shell.preview_store.pending_rebuild_at.is_some() {
            return;
        }
        assert!(Instant::now() < deadline, "no build source change delivered");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn watched(shell: &GuiShell, path: &Path) -> bool {
    shell.document_store.source.document.build_sources.contains_key(path)
}

#[test]
fn eight_level_import_creation_replacement_deletion_and_recovery() {
    let project = Project::with_depth(8);
    let mut shell = project.open();
    assert!(has_error(&shell));
    assert!(watched(&shell, &project.leaf));
    assert_eq!(shell.document_store.source.document.build_sources.len(), 8);
    shell.check_hot_reload(Instant::now());
    assert!(shell.workspace_store.next_file_check().is_none());

    let dirty = format!("{ENTRY}\n// editor-only");
    shell.document_store.source.replace_text(dirty.clone());
    for (content, failed) in [
        (Some(RED), false),
        (Some("pub let tint = ("), true),
        (Some(BLUE), false),
        (None, true),
        (Some(RED), false),
    ] {
        if let Some(text) = content {
            project.change(text);
        } else {
            fs::remove_file(&project.leaf).unwrap();
        }
        await_build_source_change(&mut shell);
        rebuild(&mut shell);
        shell.check_hot_reload(Instant::now());
        assert!(shell.workspace_store.next_file_check().is_none());
        assert_eq!(has_error(&shell), failed, "{content:?}");
        assert!(watched(&shell, &project.leaf));
        if failed {
            assert!(shell.document_store.showing_last_good());
        }
        assert_eq!(shell.document_store.source.editor.text(), dirty);
        assert!(shell.document_store.source.is_dirty());
        assert_eq!(fs::read_to_string(&project.entry).unwrap(), ENTRY);
    }

    fs::rename(project.leaf.parent().unwrap(), project.dir.path().join("old-colors")).unwrap();
    await_build_source_change(&mut shell);
    rebuild(&mut shell);
    assert!(has_error(&shell));
    project.change(BLUE);
    await_build_source_change(&mut shell);
    rebuild(&mut shell);
    assert!(!has_error(&shell));
}

#[test]
fn replacement_between_read_and_acceptance_retries_without_overwriting_editor() {
    let project = Project::new();
    project.change(RED);
    let mut shell = project.open();
    let dirty = format!("{ENTRY}\n// unsaved");
    shell.document_store.source.replace_text(dirty.clone());
    shell.preview_store.preview.playback.current_time_s = 2.5;
    let generation = shell.document_store.generation;
    let response = next_response(&mut shell);
    assert!(response.result.is_ok());
    // The real worker has completed all reads, but the response is not yet applied.
    project.change(BLUE);
    accept(&mut shell, response);
    assert_eq!(shell.document_store.generation, generation);
    assert!(shell.preview_store.pending_rebuild_at.is_some());

    rebuild(&mut shell);
    assert_ne!(shell.document_store.generation, generation);
    assert!(!has_error(&shell));
    assert_eq!(shell.preview_store.preview.playback.current_time_s(), 2.5);
    assert_eq!(shell.document_store.source.editor.text(), dirty);
    assert!(shell.document_store.source.is_dirty());
    assert_eq!(fs::read_to_string(&project.entry).unwrap(), ENTRY);
}

#[test]
fn import_events_wake_an_idle_editor_until_removed_from_the_build() {
    let project = Project::new();
    project.change(RED);
    let mut shell = project.open();
    let ctx = egui::Context::default();
    shell.check_hot_reload(Instant::now());
    let settle_repaint = || {
        for _ in 0..3 {
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        }
    };
    settle_repaint();
    let (repaint, wakeup) = std::sync::mpsc::channel();
    ctx.set_request_repaint_callback(move |_| {
        let _ = repaint.send(());
    });
    shell.workspace_store.set_file_repaint(ctx.clone());
    assert!(shell.workspace_store.next_file_check().is_none());

    project.change(BLUE);
    wakeup
        .recv_timeout(Duration::from_secs(5))
        .expect("import event must wake egui");
    shell.check_hot_reload(Instant::now());
    assert!(shell.preview_store.pending_rebuild_at.is_some());

    shell
        .document_store
        .source
        .replace_text("config { duration: 5 }\n#0s\n  box: Rect".to_owned());
    rebuild(&mut shell);
    assert!(!has_error(&shell));
    assert!(!watched(&shell, &project.leaf));
    shell.check_hot_reload(Instant::now());
    settle_repaint();
    wakeup.try_iter().for_each(drop);
    project.change(RED);
    fs::write(project.dir.path().join("unrelated.amx"), "invalid").unwrap();
    assert!(wakeup.recv_timeout(Duration::from_millis(100)).is_err());
    shell.check_hot_reload(Instant::now());
    assert!(shell.preview_store.pending_rebuild_at.is_none());
}

#[cfg(unix)]
#[test]
fn observes_lexical_link_retargeting_including_a_dangling_target() {
    use std::os::unix::fs::symlink;
    let project = Project::new();
    let first = project.dir.path().join("first/target.amx");
    let second = project.dir.path().join("second/target.amx");
    fs::create_dir_all(project.leaf.parent().unwrap()).unwrap();
    symlink("../../first/target.amx", &project.leaf).unwrap();
    let mut shell = project.open();
    assert!(has_error(&shell));
    assert!(watched(&shell, &project.leaf));
    shell.check_hot_reload(Instant::now());

    fs::create_dir(first.parent().unwrap()).unwrap();
    fs::write(&first, RED).unwrap();
    await_build_source_change(&mut shell);
    rebuild(&mut shell);
    assert!(!has_error(&shell));
    shell.check_hot_reload(Instant::now());

    fs::create_dir(second.parent().unwrap()).unwrap();
    fs::write(&second, BLUE).unwrap();
    let swap = project.dir.path().join("swap-link");
    symlink("../../second/target.amx", &swap).unwrap();
    fs::rename(&swap, &project.leaf).unwrap();
    await_build_source_change(&mut shell);
    rebuild(&mut shell);
    assert!(!has_error(&shell));
    shell.check_hot_reload(Instant::now());

    fs::write(&swap, RED).unwrap();
    fs::rename(swap, &second).unwrap();
    await_build_source_change(&mut shell);
    rebuild(&mut shell);
    assert!(!has_error(&shell));
}

const VISUAL_ENTRY: &str = r#"config { duration: 5 }
#0s
  box: Svg, source: "visual.svg""#;

fn write_svg(path: &Path, color: &str) {
    let temp = path.with_extension("new");
    fs::write(
        &temp,
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 20 20\"><rect width=\"20\" height=\"20\" fill=\"#{color}\"/></svg>"),
    )
    .unwrap();
    fs::rename(temp, path).unwrap();
}

#[test]
fn svg_creation_replacement_and_removal_rebuild_without_saving_dirty_source() {
    let dir = TestTempDir::new("visual-watch");
    let entry = dir.path().join("root.amx");
    let image = dir.path().join("visual.svg");
    fs::write(&entry, VISUAL_ENTRY).unwrap();
    let mut shell = GuiShell::load(entry.clone(), false);
    assert!(watched(&shell, &image), "an initial decode failure is still an input");
    let dirty = format!("{VISUAL_ENTRY}\n// unsaved edit");
    shell.document_store.source.replace_text(dirty.clone());
    shell.check_hot_reload(Instant::now());
    for (color, failed) in [
        (Some("ff0000"), false),
        (Some("0000ff"), false),
        (None, true),
        (Some("00ff00"), false),
    ] {
        if let Some(color) = color {
            write_svg(&image, color);
        } else {
            fs::remove_file(&image).unwrap();
        }
        await_build_source_change(&mut shell);
        rebuild(&mut shell);
        shell.check_hot_reload(Instant::now());
        assert_eq!(has_error(&shell), failed);
        assert!(watched(&shell, &image));
        assert_eq!(shell.document_store.source.editor.text(), dirty);
        assert_eq!(fs::read_to_string(&entry).unwrap(), VISUAL_ENTRY);
        if failed {
            assert!(shell.document_store.showing_last_good());
        }
    }
    shell.document_store.source.replace_text("#0s\n  box: Rect".into());
    rebuild(&mut shell);
    assert!(!watched(&shell, &image));
}

#[test]
fn reused_svg_cache_preserves_the_observed_revision_until_acceptance() {
    let dir = TestTempDir::new("visual-watch-race");
    let entry = dir.path().join("root.amx");
    let image = dir.path().join("visual.svg");
    fs::write(&entry, VISUAL_ENTRY).unwrap();
    write_svg(&image, "ff0000");
    let mut shell = GuiShell::load(entry, false);
    assert!(!has_error(&shell));
    shell.preview_store.preview.playback.current_time_s = 2.5;
    let generation = shell.document_store.generation;
    let result = next_response(&mut shell);
    assert!(result.result.is_ok());
    write_svg(&image, "0000ff");
    accept(&mut shell, result);
    assert_eq!(shell.document_store.generation, generation);
    assert!(shell.preview_store.pending_rebuild_at.is_some());
    rebuild(&mut shell);
    assert_ne!(shell.document_store.generation, generation);
    assert!(!has_error(&shell));
    assert_eq!(shell.preview_store.preview.playback.current_time_s(), 2.5);
}

#[test]
fn creating_and_replacing_narration_inputs_keeps_dirty_edits_and_the_playhead() {
    let dir = TestTempDir::new("narration-watch");
    let entry = dir.path().join("main.amx");
    let source = r#"config { duration: 5 }
let timing = "voice.speech.json"
voice: Audio, source: "voice.wav", transcript: timing
box: Rect, opacity: 0
#voice@cue
  box.opacity = 1"#;
    fs::write(&entry, source).unwrap();
    let mut shell = GuiShell::load(entry.clone(), false);
    assert!(has_error(&shell));
    let first = dir.path().join("voice.speech.json");
    assert!(watched(&shell, &first));
    shell.check_hot_reload(Instant::now());
    assert!(shell.workspace_store.next_file_check().is_none());

    let write_transcript = |path: &Path, marker| {
        let replacement = dir.path().join("replacement.tmp");
        let json = serde_json::json!({"markers": {"cue": marker}, "segments": []});
        fs::write(&replacement, json.to_string()).unwrap();
        fs::rename(replacement, path).unwrap();
    };
    write_transcript(&first, 1.0);
    await_build_source_change(&mut shell);
    rebuild(&mut shell);
    assert!(!has_error(&shell));

    let dirty = source.replace("voice.speech.json", "updated.speech.json");
    shell.document_store.source.replace_text(dirty.clone());
    shell.preview_store.preview.playback.current_time_s = 2.5;
    rebuild(&mut shell);
    assert!(shell.document_store.showing_last_good());
    let updated = dir.path().join("updated.speech.json");
    assert!(watched(&shell, &updated));
    shell.check_hot_reload(Instant::now());
    for cue in [2.0, 3.25] {
        write_transcript(&updated, cue);
        await_build_source_change(&mut shell);
        rebuild(&mut shell);
        shell.check_hot_reload(Instant::now());
        let source = &shell.document_store.source;
        assert_eq!(
            source
                .document
                .active_timeline()
                .unwrap()
                .transcript("voice")
                .unwrap()
                .find_marker("cue"),
            Some(cue),
        );
    }
    assert!(!watched(&shell, &first));

    let audio = dir.path().join("voice.wav");
    assert!(watched(&shell, &audio));
    let revision = shell.document_store.source.document.audio_waveform_revision(0);
    fs::write(&audio, b"new audio revision").unwrap();
    await_build_source_change(&mut shell);
    assert_ne!(shell.document_store.source.document.audio_waveform_revision(0), revision);
    rebuild(&mut shell);
    assert!(!has_error(&shell));
    assert!(shell.document_store.source.is_dirty());
    assert_eq!(shell.document_store.source.editor.text(), dirty);
    assert_eq!(shell.preview_store.preview.playback.current_time_s(), 2.5);
    assert_eq!(fs::read_to_string(entry).unwrap(), source);
}

#[test]
fn adding_a_missing_project_font_recovers_the_build() {
    let dir = TestTempDir::new("project-font-watch");
    let entry = dir.path().join("main.amx");
    let font = dir.path().join("custom.ttf");
    fs::write(&entry, "config { font_files: {\"custom.ttf\"} }\n#0s\n  box: Rect").unwrap();
    let mut shell = GuiShell::load(entry, false);
    assert!(has_error(&shell));
    assert!(
        watched(&shell, &font),
        "{:?}",
        shell.document_store.source.document.last_rebuild_error
    );
    shell.check_hot_reload(Instant::now());
    fs::write(&font, include_bytes!("../../../assets/fonts/Geist-Regular.ttf")).unwrap();
    await_build_source_change(&mut shell);
    rebuild(&mut shell);
    assert!(!has_error(&shell));
}

#[test]
fn replacing_an_imports_grandparent_directory_rebinds_the_watch() {
    let dir = TestTempDir::new("import-grandparent-watch");
    let entry = dir.path().join("main.amx");
    let source = r#"import "./assets/palette/color.amx" as colors
#0s
  box: Rect, color: colors::tint"#;
    fs::write(&entry, source).unwrap();
    for (folder, tint) in [("assets", RED), ("staged", BLUE), ("staged-again", RED)] {
        let palette = dir.path().join(folder).join("palette");
        fs::create_dir_all(&palette).unwrap();
        fs::write(palette.join("color.amx"), tint).unwrap();
    }
    let mut shell = GuiShell::load(entry.clone(), false);
    assert!(!has_error(&shell));
    shell.check_hot_reload(Instant::now());
    assert!(shell.workspace_store.next_file_check().is_none());
    let dirty = format!("{source}\n// editor-only");
    shell.document_store.source.replace_text(dirty.clone());
    shell.preview_store.preview.playback.current_time_s = 0.05;

    let asset_dir = dir.path().join("assets");
    for (staged, old) in [("staged", "old-assets"), ("staged-again", "old-again")] {
        fs::rename(&asset_dir, dir.path().join(old)).unwrap();
        fs::rename(dir.path().join(staged), &asset_dir).unwrap();
        await_build_source_change(&mut shell);
        rebuild(&mut shell);
        shell.check_hot_reload(Instant::now());
        assert!(!has_error(&shell));
        assert!(shell.workspace_store.next_file_check().is_none());
        assert_eq!(shell.document_store.source.editor.text(), dirty);
        assert_eq!(shell.preview_store.preview.playback.current_time_s(), 0.05);
        assert_eq!(fs::read_to_string(&entry).unwrap(), source);
    }
}
