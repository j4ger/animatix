//! Incremental chapter export: planning, cache reuse, invalidation, and error paths.

#![cfg(feature = "video")]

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
        .args(["--no-color"])
        .args(args)
        .output()
        .unwrap()
}

fn tools_available() -> bool {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        eprintln!("skipping incremental render test: no GPU adapter");
        return false;
    }
    for tool in ["ffmpeg", "ffprobe"] {
        let ok = Command::new(tool)
            .arg("-version")
            .output()
            .is_ok_and(|out| out.status.success());
        if !ok {
            eprintln!("skipping incremental render test: {tool} is unavailable");
            return false;
        }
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
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    let first_stdout = String::from_utf8_lossy(&first.stdout);
    assert!(first_stdout.contains("Render chapter"), "{first_stdout}");
    assert!(root.join("out.mp4").is_file());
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
    assert!(second.status.success(), "{}", String::from_utf8_lossy(&second.stderr));
    let second_stdout = String::from_utf8_lossy(&second.stdout);
    assert!(!second_stdout.contains("Render chapter"), "{second_stdout}");
    assert!(second_stdout.contains("Reuse chapter"), "{second_stdout}");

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
    assert!(third.status.success(), "{}", String::from_utf8_lossy(&third.stderr));
    let third_stdout = String::from_utf8_lossy(&third.stdout);
    assert!(third_stdout.contains("Render chapter"), "{third_stdout}");
    assert!(third_stdout.contains("Reuse chapter First"), "{third_stdout}");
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
    assert!(second.status.success(), "{}", String::from_utf8_lossy(&second.stderr));
    let stdout = String::from_utf8_lossy(&second.stdout);
    assert!(stdout.contains("Render chapter"), "{stdout}");
}
