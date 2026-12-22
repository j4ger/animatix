//! `animatix check` file/directory/config/lint/schedule coverage.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn check(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_animatix"))
        .current_dir(root)
        .args(["--no-color", "check"])
        .args(args)
        .output()
        .unwrap()
}

fn json(output: &Output) -> serde_json::Value {
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        stdout.trim().lines().count(),
        1,
        "check JSON must be compact single-line: {stdout}"
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("stdout was not JSON: {stdout}"));
    assert_eq!(report["schema_version"], 1, "{report}");
    assert_eq!(report["kind"], "check", "{report}");
    report
}

const DUPLICATE_LABELS: &str = "\
#0s
box: Rect, at: (0, 0), size: (10, 10)
box: Rect, at: (20, 20), size: (10, 10)
";

#[test]
fn a_single_clean_file_passes_with_no_errors() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(root.join("scene.amx"), "#0s\nbox: Rect, at: (0, 0), size: (10, 10)\n").unwrap();
    let output = check(root, &["scene.amx", "--format", "json"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report = json(&output);
    assert_eq!(report["passed"], true);
    assert!(
        report["errors"]
            .as_array()
            .unwrap()
            .iter()
            .all(|diagnostic| diagnostic["severity"] != "error")
    );
}

#[test]
fn stdin_is_checked_when_the_path_is_a_dash() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let mut child = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .current_dir(root)
        .args(["--no-color", "check", "-", "--format", "json"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write as _;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"#0s\nbox: Rect, at: (0, 0), size: (10, 10)\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(json(&output)["passed"], true);
}

#[test]
fn a_directory_is_scanned_recursively_for_amx_files() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let nested = root.join("nested");
    fs::create_dir_all(&nested).unwrap();
    fs::write(root.join("good.amx"), "#0s\nbox: Rect, at: (0, 0), size: (10, 10)\n").unwrap();
    fs::write(nested.join("broken.amx"), "#0s\nbox.color =\n").unwrap();
    let output = check(root, &[".", "--format", "json"]);
    assert_eq!(output.status.code(), Some(1));
    let report = json(&output);
    assert_eq!(report["passed"], false);
    let errors = report["errors"].as_array().unwrap();
    assert!(!errors.is_empty());
    assert!(
        errors
            .iter()
            .any(|error| error["file"].as_str().is_some_and(|file| file.ends_with("broken.amx"))),
        "{errors:?}"
    );
}

#[test]
fn amx_toml_config_and_deny_warnings_control_the_exit_code() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(root.join("scene.amx"), DUPLICATE_LABELS).unwrap();
    fs::write(root.join("lint.toml"), "[lint]\ndisabled = [\"duplicate-label\"]\n").unwrap();

    let denied = check(root, &["scene.amx", "--format", "json", "--deny-warnings"]);
    assert_eq!(denied.status.code(), Some(1));
    let report = json(&denied);
    assert_eq!(report["passed"], false);
    assert!(
        report["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|error| error["code"] == "duplicate-label"),
        "{report}"
    );

    let configured = check(
        root,
        &[
            "scene.amx",
            "--format",
            "json",
            "--deny-warnings",
            "--config",
            "lint.toml",
        ],
    );
    assert!(configured.status.success(), "{}", String::from_utf8_lossy(&configured.stderr));
    let report = json(&configured);
    assert_eq!(report["passed"], true);
    assert!(
        report["errors"]
            .as_array()
            .unwrap()
            .iter()
            .all(|diagnostic| diagnostic["severity"] != "error")
    );
}

#[test]
fn lint_only_skips_the_build_and_honours_config() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(root.join("scene.amx"), DUPLICATE_LABELS).unwrap();

    let output = check(root, &["scene.amx", "--lint-only", "--format", "json"]);
    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let report = json(&output);
    assert_eq!(report["passed"], true);
    assert!(
        report["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|error| error["code"] == "duplicate-label"),
        "lint-only still reports the analyzer warning: {report}"
    );
    assert!(report.get("scenes").is_none(), "lint-only has no schedule facts");
}

#[test]
fn multi_scene_check_reports_the_schedule_in_json_and_text() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(
        root.join("scenes.amx"),
        "# First\nconfig { duration: 1 }\n# Second\nconfig { duration: 1 }\n",
    )
    .unwrap();

    let output = check(root, &["scenes.amx", "--format", "json"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report = json(&output);
    assert_eq!(report["passed"], true);
    let scenes = report["scenes"].as_array().expect("scenes array");
    let names: Vec<&str> = scenes.iter().filter_map(|scene| scene["name"].as_str()).collect();
    assert_eq!(names, ["First", "Second"]);
    assert_eq!(scenes[0]["start_s"], 0.0);
    assert_eq!(scenes[0]["duration_s"], 1.0);
    assert!(scenes[0]["transition"].is_null());

    let text = check(root, &["scenes.amx"]);
    let stdout = String::from_utf8_lossy(&text.stdout);
    assert!(stdout.contains("transition -> next"), "{stdout}");
    assert!(stdout.contains("First") && stdout.contains("Second"), "{stdout}");
}

#[test]
fn cascading_animatix_toml_is_auto_discovered_without_config_flag() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let sub = root.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::write(root.join("animatix.toml"), "[lint]\ndisabled = [\"duplicate-label\"]\n").unwrap();
    fs::write(sub.join("scene.amx"), DUPLICATE_LABELS).unwrap();

    // Auto-discovery walks upward from sub/scene.amx and picks up root/animatix.toml.
    let output = check(root, &["sub/scene.amx", "--format", "json", "--deny-warnings"]);
    assert!(
        output.status.success(),
        "expected cascading animatix.toml to suppress duplicate-label: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = json(&output);
    assert_eq!(report["passed"], true, "{report}");
}

#[test]
fn single_file_check_emits_timeline_facts_and_batch_stays_compact() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let scene_a = root.join("multi.amx");
    let scene_b = root.join("other.amx");
    fs::write(
        &scene_a,
        concat!(
            "# Intro
",
            "config { duration: 2 }
",
            "#0s
",
            "#cue:beat_one
",
            "dot: Circle(10), at: center
",
            "#1s
",
            "dot.radius = 20 [0.5s]
",
            "
",
            "# Outro
",
            "config { duration: 1.5 }
",
            "#0.5s
",
            "#cue:finale
",
        ),
    )
    .unwrap();
    fs::write(
        &scene_b,
        "config { duration: 1 }
dot: Circle(10), at: center
",
    )
    .unwrap();

    // Single-file JSON includes duration_s and globally shifted cues.
    let single_json = check(root, &["multi.amx", "--format", "json"]);
    assert!(single_json.status.success(), "{}", String::from_utf8_lossy(&single_json.stderr));
    let report = json(&single_json);
    assert_eq!(report["duration_s"], 3.5);
    let cues = report["cues"].as_array().expect("cues array");
    assert_eq!(cues.len(), 2, "{report}");
    assert_eq!(cues[0]["name"], "beat_one");
    assert_eq!(cues[0]["scene"], "Intro");
    assert_eq!(cues[0]["time_s"], 0.0);
    assert_eq!(cues[1]["name"], "finale");
    assert_eq!(cues[1]["scene"], "Outro");
    assert_eq!(cues[1]["time_s"], 2.5);
    assert!(report.get("caption_count").is_none(), "{report}");

    // Single-file text emits compact 1-line timeline + cues summary.
    let single_text = check(root, &["multi.amx"]);
    let stdout = String::from_utf8_lossy(&single_text.stdout);
    assert!(stdout.contains("timeline: 3.50s | 2 scene(s), 2 cue(s)"), "{stdout}");
    assert!(stdout.contains("cues: 0.00s Intro#beat_one, 2.50s Outro#finale"), "{stdout}");

    // Batch directory check stays compact and omits per-file timeline details.
    let batch_json = check(root, &[".", "--format", "json"]);
    assert!(batch_json.status.success(), "{}", String::from_utf8_lossy(&batch_json.stderr));
    let batch_report = json(&batch_json);
    assert!(batch_report.get("duration_s").is_none(), "{batch_report}");
    assert!(batch_report.get("cues").is_none(), "{batch_report}");

    // --lint-only omits timeline fields.
    let lint_json = check(root, &["multi.amx", "--lint-only", "--format", "json"]);
    assert!(lint_json.status.success(), "{}", String::from_utf8_lossy(&lint_json.stderr));
    let lint_report = json(&lint_json);
    assert!(lint_report.get("duration_s").is_none(), "{lint_report}");
    assert!(lint_report.get("cues").is_none(), "{lint_report}");
}
