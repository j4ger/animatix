//! Incremental chapter export: planning, cache reuse, invalidation, auto-default, and error paths.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const ENTRY: &str = r#"
import "lesson/chapter.amx" as lesson
config { canvas_size: (64, 36) }

# First
config { duration: 0.25 }
play lesson::Middle [fade, 100ms]

# Last
config { duration: 0.25 }
"#;

const CHAPTER: &str = r#"
# Middle
config { duration: 0.25 }
square: Rect, size: (10, 10), color: red
"#;

fn write_project(root: &Path) -> std::path::PathBuf {
    let entry = root.join("main.amx");
    let lesson = root.join("lesson");
    fs::create_dir_all(&lesson).unwrap();
    fs::write(&entry, ENTRY).unwrap();
    fs::write(lesson.join("chapter.amx"), CHAPTER).unwrap();
    entry
}

fn animatix(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_animatix"))
        .args(["--no-color", "-v"])
        .args(args)
        .output()
        .unwrap()
}

fn tools_available() -> bool {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        eprintln!("skipping incremental render test: no GPU adapter");
        return false;
    }
    if animatix_render::encode::ffmpeg_sidecar::resolve_ffmpeg().is_err() {
        eprintln!("skipping incremental render test: ffmpeg is unavailable");
        return false;
    }
    true
}

#[test]
fn incremental_rejects_single_scene_non_mp4_and_scene_selection_before_touching_output() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let single = root.join("single.amx");
    fs::write(&single, "config { duration: 0.25 }\nbox: Rect, size: (10, 10), color: red\n")
        .unwrap();
    let multi = write_project(root);
    let output = root.join("output.mp4");
    fs::write(&output, b"previous export").unwrap();

    let cases: [(&str, &[&str], &str); 3] = [
        ("non-mp4", &["--incremental", "-o", "output.webm"], "requires an .mp4 output"),
        (
            "scene selection",
            &["--incremental", "--scene", "First", "-o", "output.mp4"],
            "remove --scene",
        ),
        (
            "single scene",
            &["--incremental", "-o", "output.mp4"],
            "requires a multi-scene composition",
        ),
    ];
    for (label, extra, message) in cases {
        let input = if label == "single scene" {
            &single
        } else {
            &multi
        };
        let mut args = vec!["render", "video", input.to_str().unwrap()];
        args.extend_from_slice(extra);
        let result = animatix(&args);
        assert_ne!(result.status.code(), Some(0), "{label}: {:?}", result);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(message), "{label}: {stderr}");
        assert_eq!(
            fs::read(&output).unwrap(),
            b"previous export",
            "{label} must not rewrite output"
        );
    }
}

#[test]
fn incremental_reuses_unchanged_chapters_and_invalidates_changed_ones() {
    if !tools_available() {
        return;
    }
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let entry = write_project(root);
    let cache = root.join("cache");
    let output = root.join("out.mp4");
    let output = output.to_str().unwrap();

    let first = animatix(&[
        "render",
        "video",
        entry.to_str().unwrap(),
        "--incremental",
        "--cache-dir",
        cache.to_str().unwrap(),
        "--fps",
        "10",
        "--hold",
        "0",
        "-o",
        output,
    ]);
    let first_stderr = String::from_utf8_lossy(&first.stderr);
    assert!(first.status.success(), "{first_stderr}");
    assert!(first_stderr.contains("Render chapter"), "{first_stderr}");
    assert!(root.join("out.mp4").is_file());
    assert!(cache.join(".gitignore").is_file());
    assert!(
        fs::read_dir(&cache)
            .unwrap()
            .any(|entry| { entry.unwrap().path().extension().is_some_and(|ext| ext == "sha256") })
    );

    let second = animatix(&[
        "render",
        "video",
        entry.to_str().unwrap(),
        "--incremental",
        "--cache-dir",
        cache.to_str().unwrap(),
        "--fps",
        "10",
        "--hold",
        "0",
        "-o",
        output,
    ]);
    let second_stderr = String::from_utf8_lossy(&second.stderr);
    assert!(second.status.success(), "{second_stderr}");
    assert!(!second_stderr.contains("Render chapter"), "{second_stderr}");
    assert!(second_stderr.contains("Reuse chapter"), "{second_stderr}");

    fs::write(root.join("lesson/chapter.amx"), CHAPTER.replace("color: red", "color: blue"))
        .unwrap();
    let third = animatix(&[
        "render",
        "video",
        entry.to_str().unwrap(),
        "--incremental",
        "--cache-dir",
        cache.to_str().unwrap(),
        "--fps",
        "10",
        "--hold",
        "0",
        "-o",
        output,
    ]);
    let third_stderr = String::from_utf8_lossy(&third.stderr);
    assert!(third.status.success(), "{third_stderr}");
    assert!(third_stderr.contains("Render chapter"), "{third_stderr}");
    assert!(third_stderr.contains("Reuse chapter First"), "{third_stderr}");
}

#[test]
fn incremental_rerenders_a_cache_entry_with_a_missing_checksum() {
    if !tools_available() {
        return;
    }
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let entry = write_project(root);
    let cache = root.join("cache");
    let output = root.join("out.mp4");
    let args = [
        "render",
        "video",
        entry.to_str().unwrap(),
        "--incremental",
        "--cache-dir",
        cache.to_str().unwrap(),
        "--fps",
        "10",
        "--hold",
        "0",
        "-o",
        output.to_str().unwrap(),
    ];
    let first = animatix(&args);
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));

    let checksum = fs::read_dir(&cache)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .find(|entry| entry.path().extension().is_some_and(|ext| ext == "mp4"))
        .map(|entry| entry.path())
        .and_then(|path| {
            let mut sidecar = path.file_name().unwrap().to_os_string();
            sidecar.push(".sha256");
            let sidecar = path.with_file_name(sidecar);
            sidecar.exists().then_some(sidecar)
        })
        .expect("a chapter cache entry has a checksum");
    fs::remove_file(checksum).unwrap();

    let second = animatix(&args);
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(second.status.success(), "{stderr}");
    assert!(stderr.contains("Render chapter"), "{stderr}");
}

#[test]
fn auto_incremental_is_default_for_multi_scene_and_falls_back_for_single_scene() {
    if !tools_available() {
        return;
    }
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let multi = write_project(root);
    let cache = root.join("auto-cache");
    let out_multi = root.join("multi.mp4");

    // Default `--incremental=auto` uses chapter caching automatically for multi-scene MP4s.
    let first = animatix(&[
        "render",
        "video",
        multi.to_str().unwrap(),
        "--cache-dir",
        cache.to_str().unwrap(),
        "--fps",
        "10",
        "--hold",
        "0",
        "-o",
        out_multi.to_str().unwrap(),
    ]);
    let first_stderr = String::from_utf8_lossy(&first.stderr);
    assert!(first.status.success(), "{first_stderr}");
    assert!(first_stderr.contains("Render chapter"), "{first_stderr}");
    assert!(out_multi.is_file());

    // `--no-incremental` disables chapter caching cleanly.
    let unused_cache = root.join("unused-cache");
    let out_full = root.join("full.mp4");
    let disabled = animatix(&[
        "render",
        "video",
        multi.to_str().unwrap(),
        "--no-incremental",
        "--cache-dir",
        unused_cache.to_str().unwrap(),
        "--fps",
        "10",
        "--hold",
        "0",
        "-o",
        out_full.to_str().unwrap(),
    ]);
    assert!(disabled.status.success(), "{}", String::from_utf8_lossy(&disabled.stderr));
    assert!(!unused_cache.exists(), "--no-incremental must not create chapter cache dir");
    assert!(out_full.is_file());

    // Single-scene MP4 silently falls back to standard full export under default `auto`.
    let single = root.join("single.amx");
    fs::write(
        &single,
        "config { canvas_size: (64, 36), duration: 0.2 }\nbox: Rect, size: (10, 10), color: red\n",
    )
    .unwrap();
    let out_single = root.join("single.mp4");
    let single_res = animatix(&[
        "render",
        "video",
        single.to_str().unwrap(),
        "--fps",
        "10",
        "--hold",
        "0",
        "-o",
        out_single.to_str().unwrap(),
    ]);
    assert!(single_res.status.success(), "{}", String::from_utf8_lossy(&single_res.stderr));
    assert!(out_single.is_file());
}

#[test]
fn incremental_invalidates_cache_when_cli_overrides_change() {
    if !tools_available() {
        return;
    }
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let entry = write_project(root);
    let cache = root.join("override-cache");
    let out_a = root.join("studio.mp4");
    let out_b = root.join("paper.mp4");

    let first = animatix(&[
        "render",
        "video",
        entry.to_str().unwrap(),
        "--incremental",
        "--cache-dir",
        cache.to_str().unwrap(),
        "--theme",
        "studio",
        "--fps",
        "10",
        "--hold",
        "0",
        "-o",
        out_a.to_str().unwrap(),
    ]);
    let first_stderr = String::from_utf8_lossy(&first.stderr);
    assert!(first.status.success(), "{first_stderr}");
    assert!(first_stderr.contains("Render chapter"), "{first_stderr}");

    let second = animatix(&[
        "render",
        "video",
        entry.to_str().unwrap(),
        "--incremental",
        "--cache-dir",
        cache.to_str().unwrap(),
        "--theme",
        "paper",
        "--fps",
        "10",
        "--hold",
        "0",
        "-o",
        out_b.to_str().unwrap(),
    ]);
    let second_stderr = String::from_utf8_lossy(&second.stderr);
    assert!(second.status.success(), "{second_stderr}");
    assert!(
        second_stderr.contains("Render chapter"),
        "changing --theme must invalidate chapter cache: {second_stderr}"
    );
    assert!(
        !second_stderr.contains("Reuse chapter"),
        "changing --theme must not reuse prior theme chapters: {second_stderr}"
    );
}
