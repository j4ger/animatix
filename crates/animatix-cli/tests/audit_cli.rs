//! End-to-end CLI checks for `animatix audit`: JSON shape, the `--tier fast`
//! no-GPU path, single-pass pipeline counters, and exit-code semantics.

use std::path::PathBuf;
use std::process::Command;

use crate::common::temp_project;

fn target_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_animatix"))
}

fn parse_stdout_json(output: &std::process::Output) -> serde_json::Value {
    let stdout = String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8");
    serde_json::from_str(stdout.trim()).unwrap_or_else(|error| {
        panic!("stdout is not one JSON document: {error}\n--- stdout ---\n{stdout}")
    })
}

#[test]
fn check_rejects_removed_and_invalid_canvas_declarations() {
    for (index, key) in [
        "resolution: (1280, 720)",
        "canvas_size: (0.5, 720)",
        "canvas_size: (100%, 720)",
        "canvas_size: (W, 720)",
    ]
    .into_iter()
    .enumerate()
    {
        let (_project, input) = temp_project(
            &format!("canvas-{index}"),
            &format!("config {{ {key} }}\n#0s\nbox: Rect, size: (40, 40)\n"),
        );
        let output = Command::new(target_bin())
            .args(["check", input.to_str().unwrap(), "--format", "json"])
            .output()
            .expect("run check");
        let report = parse_stdout_json(&output);
        assert_eq!(output.status.code(), Some(1), "{key}: {report}");
        assert_eq!(report["passed"], false);
        assert!(report["errors"].as_array().unwrap().iter().any(|error| {
            error["message"].as_str().is_some_and(|message| message.contains("canvas_size"))
        }));
    }
}

#[test]
fn audit_json_shape_and_default_exit_zero() {
    // `ghost` is declared before the first keyframe and never revealed, so the
    // build layer produces a never-revealed warning. Structural audit must
    // surface it and still exit 0 under the default '--fail-on error'.
    let (project, input) = temp_project(
        "json",
        "#0s\nghost: Text, text: \"hidden\", at: (10, 10)\n#1s\nfade_in(target: ghost, duration: 100ms)\n",
    );
    let output = Command::new(target_bin())
        .args([
            "audit",
            input.to_str().unwrap(),
            "--format",
            "json",
            "--tier",
            "fast",
            "--run-dir",
        ])
        .arg(project.path().join("runs"))
        .output()
        .expect("run audit");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json = parse_stdout_json(&output);
    for key in [
        "schema_version",
        "input",
        "target",
        "render",
        "sample_times_s",
        "frames",
        "findings",
        "summary",
    ] {
        assert!(json.get(key).is_some(), "missing `{key}` in {json}");
    }
    assert_eq!(json["schema_version"], 5);
    assert_eq!(json["kind"], "audit");
    assert_eq!(json["render"]["status"], "skipped");
    assert_eq!(json["target"]["kind"], "single_scene");
    assert!(json["summary"].get("errors").is_some());
    assert!(json["summary"].get("warnings").is_some());
    assert!(json["summary"].get("infos").is_some());
    assert!(json["summary"].get("skipped").is_some());
    let frames = json["frames"].as_array().expect("frames must be an array");
    assert!(!frames.is_empty(), "audit must report measured frames");
    for frame in frames {
        for key in ["time_s", "scene", "ink_fraction", "cast"] {
            assert!(frame.get(key).is_some(), "frame missing `{key}`: {frame}");
        }
    }
}

#[test]
fn site_audit_renders_rest_probes_between_report_samples() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        animatix_render::testing::skip_if_no_gpu();
        return;
    }

    let (project, input) = temp_project(
        "site-rest-probes",
        "config { canvas_size: (160, 90), duration: 4 }\n#0s\nbox: Rect, at: (80, 45), size: (60, 40)\n",
    );
    let frames = project.path().join("frames");
    let output = Command::new(target_bin())
        .arg("audit")
        .arg(input)
        .args([
            "--policy",
            "site",
            "--tier",
            "deep",
            "--at",
            "0,4",
            "--format",
            "json",
            "--fail-on",
            "never",
            "--evidence",
        ])
        .arg(&frames)
        .arg("--run-dir")
        .arg(project.path().join("runs"))
        .output()
        .expect("run site audit");
    assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let report = parse_stdout_json(&output);
    assert_eq!(report["render"]["status"], "rendered");
    assert_eq!(report["sample_times_s"], serde_json::json!([0.0, 4.0]));
    assert!(frames.join("review_0001_2.00s.png").is_file());
    assert!(frames.join("review_0002_3.95s.png").is_file());
}

#[test]
fn audit_fail_on_warning_exits_one_but_never_exits_zero() {
    let (project, input) = temp_project(
        "exit",
        "#0s\nghost: Text, text: \"hidden\", at: (10, 10)\n#1s\nfade_in(target: ghost, duration: 100ms)\n",
    );
    let path = input.to_str().unwrap();

    let strict = Command::new(target_bin())
        .args([
            "audit",
            path,
            "--format",
            "json",
            "--tier",
            "fast",
            "--fail-on",
            "warning",
            "--run-dir",
        ])
        .arg(project.path().join("runs"))
        .output()
        .expect("run strict audit");
    assert_eq!(strict.status.code(), Some(1), "warnings must fail under --fail-on warning");

    let relaxed = Command::new(target_bin())
        .args([
            "audit",
            path,
            "--format",
            "json",
            "--tier",
            "fast",
            "--fail-on",
            "never",
            "--run-dir",
        ])
        .arg(project.path().join("runs"))
        .output()
        .expect("run relaxed audit");
    assert_eq!(relaxed.status.code(), Some(0), "warnings must never fail under --fail-on never");
}

#[test]
fn audit_missing_input_is_cannot_run_exit_two() {
    let output = Command::new(target_bin())
        .args(["audit", "/definitely/not/a/scene.amx", "--tier", "fast"])
        .output()
        .expect("run audit");
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn audit_builds_evaluates_and_renders_once_while_writing_the_storyboard() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        animatix_render::testing::skip_if_no_gpu();
        return;
    }
    let (project, input) = temp_project(
        "single-pass",
        "#0s\nbox: Rect, at: (40, 40), size: (30, 20)\n#1s\nbox.opacity = 1\n",
    );
    let run_dir = project.path().join("runs");
    let storyboard = project.path().join("board.png");
    let output = Command::new(target_bin())
        .arg("audit")
        .arg(&input)
        .args([
            "--tier",
            "visual",
            "--at",
            "0,1",
            "--format",
            "json",
            "--fail-on",
            "never",
            "--run-dir",
        ])
        .arg(&run_dir)
        .arg("--storyboard")
        .arg(&storyboard)
        .output()
        .expect("run audit");
    assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let report = parse_stdout_json(&output);
    assert_eq!(report["pipeline"]["builds"], 1, "{report}");
    assert_eq!(report["pipeline"]["timeline_evals"], 1, "{report}");
    assert_eq!(report["pipeline"]["gpu_renders"], 1, "{report}");
    assert_eq!(report["render"]["tier"], "visual", "{report}");
    let reported = PathBuf::from(report["storyboard"].as_str().expect("storyboard path"));
    assert!(reported.is_file(), "run storyboard missing: {reported:?}");
    assert!(reported.ends_with("round-1/storyboard.png"), "{reported:?}");
    assert!(storyboard.is_file(), "external storyboard missing: {storyboard:?}");
}

#[test]
fn audit_build_errors_short_circuit_before_timeline_and_gpu() {
    let (project, input) = temp_project("build-error", "#0s\nbox Rect\n");
    let run_dir = project.path().join("runs");
    for brief in [false, true] {
        let mut command = Command::new(target_bin());
        command.arg("audit").arg(&input);
        if brief {
            command.args(["--format", "brief"]);
        } else {
            command.args(["--format", "json"]);
        }
        command.args(["--run-dir"]).arg(&run_dir);
        let output = command.output().expect("run audit");
        assert_eq!(
            output.status.code(),
            Some(2),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = parse_stdout_json(&output);
        assert_eq!(report["failed_stage"], "build", "{report}");
        assert_eq!(report["passed"], false, "{report}");
        assert_eq!(report["pipeline"]["builds"], 1, "{report}");
        assert_eq!(report["pipeline"]["timeline_evals"], 0, "{report}");
        assert_eq!(report["pipeline"]["gpu_renders"], 0, "{report}");
        assert_eq!(report["next_action"], "fix_build", "{report}");
        if brief {
            assert_eq!(report["kind"], "audit.brief");
            assert!(!report["anchors"].as_array().expect("anchors").is_empty(), "{report}");
        } else {
            assert_eq!(report["schema_version"], 5);
        }
    }
}

#[test]
fn facts_only_reports_one_build_and_target_scenes() {
    let (project, input) = temp_project(
        "facts-only",
        "config { canvas_size: (160, 90) }\n#0s\nbox: Rect, at: (40, 40), size: (20, 20)\n#1s\nfade_out(target: box, duration: 100ms)\n",
    );
    let run_dir = project.path().join("runs");
    let output = Command::new(target_bin())
        .arg("audit")
        .arg(&input)
        .args([
            "--tier",
            "fast",
            "--format",
            "facts",
            "--fail-on",
            "never",
            "--run-dir",
        ])
        .arg(&run_dir)
        .output()
        .expect("run facts audit");
    assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let report = parse_stdout_json(&output);
    assert_eq!(report["kind"], "audit.facts", "{report}");
    assert_eq!(report["pipeline"]["builds"], 1, "{report}");
    assert_eq!(report["pipeline"]["timeline_evals"], 1, "{report}");
    assert_eq!(report["pipeline"]["gpu_renders"], 0, "{report}");
    assert!(report["findings"].as_array().expect("findings").is_empty());
    let scenes = report["target"]["scenes"].as_array().expect("target scenes");
    assert_eq!(scenes.len(), 1, "{report}");
    assert_eq!(scenes[0]["name"], "main");
    assert_eq!(scenes[0]["start_s"], 0.0);
    assert!(scenes[0]["duration_s"].as_f64().is_some_and(|duration| duration > 0.0));
}

#[test]
fn audit_brief_output_format() {
    let (project, input) = temp_project(
        "brief",
        "#0s\nactor1: Rect, at: (0,0), size: (10,10)\nactor2: Rect, at: (0,0), size: (10,10)\n",
    );
    let output = Command::new(target_bin())
        .args([
            "audit",
            input.to_str().unwrap(),
            "--format",
            "brief",
            "--tier",
            "fast",
            "--run-dir",
        ])
        .arg(project.path().join("runs"))
        .output()
        .expect("run audit");
    let json = parse_stdout_json(&output);
    assert_eq!(json["kind"], "audit.brief");
    assert!(json.get("frames").is_none());
    let findings = json["anchors"].as_array().expect("anchors array");
    for f in findings {
        assert!(f.get("code").is_some());
        assert!(f.get("severity").is_some());
        assert!(f.get("fix").is_some());
        assert!(f.get("waived_by").is_some());
    }
}

#[test]
fn audit_fail_on_warning_for_overlap() {
    let (project, input) = temp_project(
        "overlap",
        "#0s\nactor1: Rect, at: (0,0), size: (10,10)\nactor2: Rect, at: (0,0), size: (10,10)\n",
    );
    let output = Command::new(target_bin())
        .args([
            "audit",
            input.to_str().unwrap(),
            "--tier",
            "fast",
            "--fail-on",
            "warning",
            "--run-dir",
        ])
        .arg(project.path().join("runs"))
        .output()
        .expect("run audit");
    assert_eq!(
        output.status.code(),
        Some(0),
        "overlaps are now Info and should not fail with --fail-on warning"
    );
}

#[test]
fn audit_marker_waiver_end_to_end() {
    let (project, input) = temp_project(
        "waiver",
        "#0s\n// layout: allow-overlap - test\nactor1: Rect, at: (0,0), size: (10,10)\nactor2: Rect, at: (0,0), size: (10,10)\n",
    );
    let output = Command::new(target_bin())
        .args([
            "audit",
            input.to_str().unwrap(),
            "--format",
            "json",
            "--tier",
            "fast",
            "--run-dir",
        ])
        .arg(project.path().join("runs"))
        .output()
        .expect("run audit");
    let json = parse_stdout_json(&output);
    let findings = json["findings"].as_array().unwrap();
    let waiver = findings
        .iter()
        .find(|f| f["code"] == "overlap.undeclared" && f["waived_by"] != serde_json::Value::Null)
        .expect("should find waived finding");
    assert_eq!(waiver["severity"], "info");
    assert!(json["summary"]["waived"].as_u64().unwrap() >= 1);
}

#[test]
fn audit_render_never_no_missing_actors() {
    let (project, input) =
        temp_project("missing", "#0s\nactor1: Text, text: \"missing-ink\", at: (0,0)\n");
    let output = Command::new(target_bin())
        .args([
            "audit",
            input.to_str().unwrap(),
            "--format",
            "json",
            "--tier",
            "fast",
            "--run-dir",
        ])
        .arg(project.path().join("runs"))
        .output()
        .expect("run audit");
    let json = parse_stdout_json(&output);
    let codes: Vec<_> = json["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert!(!codes.contains(&"actor.ink-missing"));
    assert!(!codes.contains(&"actor.reveal-missing"));
}

#[test]
fn audit_times_sampling() {
    let (project, input) = temp_project(
        "times",
        "#0s\nactor1: Rect, at: (0,0), size: (10,10)\n#1s\nactor1: Rect, at: (20,20), size: (10,10)\n",
    );
    let output = Command::new(target_bin())
        .args([
            "audit",
            input.to_str().unwrap(),
            "--format",
            "json",
            "--tier",
            "fast",
            "--at",
            "0,1",
            "--run-dir",
        ])
        .arg(project.path().join("runs"))
        .output()
        .expect("run audit");
    let json = parse_stdout_json(&output);
    let frames: Vec<_> = json["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["time_s"].as_f64().unwrap())
        .collect();
    assert!(frames.contains(&0.0));
    assert!(frames.contains(&1.0));
}

#[test]
fn measure_json_findings_empty() {
    let (project, input) = temp_project("empty", "#0s\nactor1: Rect, at: (0,0), size: (10,10)\n");
    let output = Command::new(target_bin())
        .arg("audit")
        .arg(&input)
        .args(["--tier", "fast", "--format", "facts", "--run-dir"])
        .arg(project.path().join("runs"))
        .output()
        .expect("run facts audit");
    let json = parse_stdout_json(&output);
    assert_eq!(json["kind"], "audit.facts");
    assert!(json["findings"].as_array().unwrap().is_empty());
}

#[test]
fn display_size_is_a_measurement_and_a_separate_audit_candidate() {
    let (project, input) = temp_project(
        "display-text",
        r#"
config { canvas_size: (1280, 720), duration: 1 }
#0s
small: Text, text: "x = 2", at: (400, 350), font_size: 16, role: note
large: Text, text: "Readable", at: (800, 350), font_size: 54
"#,
    );
    let run = |facts_only: bool| {
        let mut command = Command::new(target_bin());
        command.arg("audit").arg(&input);
        let output = command
            .args([
                "--at",
                "0.5",
                "--display-width",
                "360",
                "--format",
                if facts_only { "facts" } else { "json" },
                "--tier",
                "fast",
                "--run-dir",
            ])
            .arg(project.path().join(if facts_only {
                "runs-facts"
            } else {
                "runs-audit"
            }))
            .output()
            .expect("review command should run");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        parse_stdout_json(&output)
    };

    let measure = run(true);
    assert!(measure["findings"].as_array().unwrap().is_empty());
    let samples = measure["frames"][0]["actors"].as_array().unwrap();
    let small = samples.iter().find(|actor| actor["label"] == "small").unwrap();
    let measured = &small["text_at_display"];
    assert_eq!(measured["width_px"], 360);
    let measured_height = measured["bounds_height_px"].as_f64().unwrap();
    assert_eq!(measured["role"], "note");
    assert!(measured_height > 0.0 && measured_height < 6.0);

    let audit = run(false);
    let candidates: Vec<_> = audit["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["code"] == "text.small-at-display")
        .collect();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["actor"], "small");
    assert_eq!(candidates[0]["time_s"], 0.5);
    assert_eq!(candidates[0]["severity"], "info");
    assert_eq!(candidates[0]["evidence"]["min_text_height_px"], 6.0);
    assert_eq!(candidates[0]["evidence"]["bounds_height_px"], measured["bounds_height_px"]);
}

fn run_paint_audit(name: &str, source: &str, times: &str) -> serde_json::Value {
    let (project, input) = temp_project(name, source);
    let run_dir = project.path().join("runs");
    let output = Command::new(target_bin())
        .arg("audit")
        .arg(input)
        .args([
            "--tier",
            "deep",
            "--format",
            "json",
            "--fail-on",
            "never",
            "--at",
            times,
            "--run-dir",
        ])
        .arg(&run_dir)
        .output()
        .expect("run rendered audit");
    assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let report = parse_stdout_json(&output);
    assert_eq!(report["render"]["status"], "rendered");
    report
}

fn paint_finding(report: &serde_json::Value, code: &str, actor: &str) -> bool {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["code"] == code && f["actor"] == actor)
}

#[test]
fn audit_reveal_on_decorated_panel_uses_the_actors_own_paint() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        animatix_render::testing::skip_if_no_gpu();
        return;
    }
    let front = r#"
config { canvas_size: (480,270), duration: 2 }
#0s
scene.background_color = hex_color("1a1e29")
card: Rect, at: (240,135), size: (328,184), color: hex_color("35536a")
dot: Ellipse, at: (240,135), size: (88,88), color: hex_color("f2ba30"), opacity: 0
#1s
dot.opacity = 1
#2s
"#;
    let report = run_paint_audit("reveal-on-panel", front, "0,0.999,1,2");
    assert!(!paint_finding(&report, "actor.reveal-missing", "dot"), "{report}");
    let card = front.lines().find(|l| l.starts_with("card:")).unwrap();
    let behind = front.replace(&format!("{card}\n"), "").replace("#1s", &format!("{card}\n#1s"));
    let report = run_paint_audit("reveal-behind-panel", &behind, "0,0.999,1,2");
    assert!(paint_finding(&report, "actor.reveal-missing", "dot"), "{report}");
}

#[test]
fn audit_text_detects_real_occlusion_even_when_the_cover_matches_the_background() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        animatix_render::testing::skip_if_no_gpu();
        return;
    }
    let source = r#"
config { canvas_size: (480,270), duration: 2 }
#0s
scene.background_color = hex_color("151c2b")
station: Text, at: (240,135), text: "CENTRAL", font_size: 35, color: hex_color("e9d4a8")
binder: Rect, at: (240,135), size: (200,70), color: hex_color("d45858"), opacity: 0
#1s
binder.opacity = 1
#2s
"#;
    for color in ["d45858", "151c2b"] {
        let report = run_paint_audit(color, &source.replace("d45858", color), "0,0.999,1,2");
        assert!(paint_finding(&report, "text.occluded-full", "station"), "{report}");
        assert!(!paint_finding(&report, "actor.reveal-missing", "binder"), "{report}");
    }
    let no_cover = source
        .lines()
        .filter(|line| !line.starts_with("binder"))
        .collect::<Vec<_>>()
        .join("\n");
    let report = run_paint_audit("no-cover", &no_cover, "0,0.999,1,2");
    assert!(!paint_finding(&report, "text.occluded-full", "station"), "{report}");
}

#[test]
fn audit_occlusion_measures_the_actual_transition_not_the_raw_scene_stack() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        animatix_render::testing::skip_if_no_gpu();
        return;
    }
    let start = r#"
config { canvas_size: (480,270) }
#Overview
config { duration: 2 }
scene.background_color = hex_color("151c2b")
#0s
old_station: Text, at: (240,135), text: "CENTRAL", font_size: 35, color: hex_color("e9d4a8"), shared_id: "station"
#1s
play Detail [fade, 1s]
#Detail
config { duration: 2 }
scene.background_color = hex_color("151c2b")
#0s
"#;
    let shared = format!(
        r#"{start}new_station: Text, at: (240,135), text: "CENTRAL", font_size: 35, color: hex_color("e9d4a8"), shared_id: "station"
"#
    );
    let report = run_paint_audit("one-shared-text", &shared, "0,0.999,1,1.5,1.999,2,3");
    assert!(!paint_finding(&report, "text.occluded-full", "old_station"), "{report}");
    let rect = format!(
        r#"{start}binder: Rect, at: (240,135), size: (200,70), color: hex_color("d45858")
"#
    );
    let report = run_paint_audit("transparent-incoming", &rect, "0,0.999,1");
    assert!(!paint_finding(&report, "text.occluded-full", "old_station"), "{report}");
    let real = rect.replace(
        "#1s\nplay",
        "blocker: Rect, at: (240,135), size: (200,70), color: hex_color(\"151c2b\")\n#1s\nplay",
    );
    let report = run_paint_audit("real-outgoing-cover", &real, "1,1.3");
    assert!(paint_finding(&report, "text.occluded-full", "old_station"), "{report}");
}

#[test]
fn audit_missing_input_emits_json_error_envelope_for_json_and_brief() {
    for (args, expected_kind) in [
        (
            &[
                "audit",
                "/definitely/not/a/scene.amx",
                "--tier",
                "fast",
                "--format",
                "json",
            ][..],
            "audit",
        ),
        (
            &[
                "audit",
                "/definitely/not/a/scene.amx",
                "--tier",
                "fast",
                "--format",
                "brief",
            ][..],
            "audit.brief",
        ),
    ] {
        let output = Command::new(target_bin()).args(args).output().expect("run audit");
        assert_eq!(output.status.code(), Some(2));
        let json = parse_stdout_json(&output);
        assert_eq!(json["schema_version"], 5, "{json}");
        assert_eq!(json["kind"], expected_kind, "{json}");
        assert_eq!(json["passed"], false, "{json}");
        assert_eq!(json["failed_stage"], "input", "{json}");
        assert!(
            json["error"].as_str().is_some_and(|msg| !msg.is_empty()),
            "expected non-empty error field in {json}"
        );
    }
}

#[test]
fn audit_default_suppresses_runs_directory() {
    let (project, input) =
        temp_project("no-run-dir", "#0s\nbox: Rect, at: (40, 40), size: (20, 20)\n");
    let output = Command::new(target_bin())
        .current_dir(project.path())
        .arg("audit")
        .arg(&input)
        .args(["--tier", "fast", "--format", "json"])
        .output()
        .expect("run audit without --run-dir");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !project.path().join(".animatix-runs").exists(),
        "audit without --run-dir must not create .animatix-runs in CWD"
    );
    let json = parse_stdout_json(&output);
    assert!(json["run"].is_null(), "{json}");
}

#[test]
fn audit_budget_bare_filename_normalizes_paths_and_skips_waived() {
    let (project, _input) = temp_project(
        "budget-bare",
        concat!(
            "config { canvas_size: (320, 180) }\n",
            "#0s\n",
            "// layout: allow-overlap - intentional\n",
            "a: Rect, at: (100, 90), size: (40, 40)\n",
            "b: Rect, at: (100, 90), size: (40, 40)\n",
            "ghost: Text, text: \"hidden\", at: (10, 10)\n",
            "#1s\n",
            "fade_in(target: ghost, duration: 100ms)\n",
        ),
    );
    let update = Command::new(target_bin())
        .current_dir(project.path())
        .args([
            "audit",
            "./scene.amx",
            "--tier",
            "fast",
            "--format",
            "json",
            "--budget",
            "budget.json",
            "--update-budget",
        ])
        .output()
        .expect("run audit --update-budget");
    assert_eq!(
        update.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&update.stderr)
    );
    let budget_file = project.path().join("budget.json");
    assert!(budget_file.is_file(), "bare-filename budget.json must be created in CWD");
    let budget_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&budget_file).unwrap()).unwrap();
    assert!(
        budget_json["files"].get("scene.amx").is_some(),
        "normalized key 'scene.amx' expected in {budget_json}"
    );
    assert!(
        budget_json["files"].get("./scene.amx").is_none(),
        "unnormalized key './scene.amx' should not appear in {budget_json}"
    );

    let check = Command::new(target_bin())
        .current_dir(project.path())
        .args([
            "audit",
            "scene.amx",
            "--tier",
            "fast",
            "--format",
            "json",
            "--budget",
            "budget.json",
        ])
        .output()
        .expect("run audit --budget check");
    assert_eq!(
        check.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&check.stderr)
    );
    let report = parse_stdout_json(&check);
    assert_eq!(report["passed"], true, "{report}");
    assert!(report["budget"]["exceeded"].as_array().unwrap().is_empty(), "{report}");
}

#[test]
fn audit_delta_brief_includes_baseline_state_and_prioritizes_new() {
    let (project, input) = temp_project(
        "delta-brief",
        concat!(
            "config { canvas_size: (320, 180) }\n",
            "#0s\n",
            "ghost: Text, text: \"hidden\", at: (10, 10)\n",
            "#1s\n",
            "fade_in(target: ghost, duration: 100ms)\n",
        ),
    );
    let baseline_path = project.path().join("baseline.json");
    let base_out = Command::new(target_bin())
        .arg("audit")
        .arg(&input)
        .args(["--tier", "fast", "--format", "json"])
        .output()
        .expect("run baseline audit");
    assert_eq!(base_out.status.code(), Some(0));
    std::fs::write(&baseline_path, &base_out.stdout).expect("write baseline");

    // Add a second warning-producing actor so the new finding appears alongside the unchanged one.
    std::fs::write(
        &input,
        concat!(
            "config { canvas_size: (320, 180) }\n",
            "#0s\n",
            "ghost: Text, text: \"hidden\", at: (10, 10)\n",
            "new_ghost: Text, text: \"new clipped\", at: (10, 40)\n",
            "#1s\n",
            "fade_in(target: ghost, duration: 100ms)\n",
        ),
    )
    .expect("update scene");

    let delta_out = Command::new(target_bin())
        .arg("audit")
        .arg(&input)
        .args([
            "--tier",
            "fast",
            "--format",
            "brief",
            "--anchors",
            "1",
            "--fail-on",
            "never",
            "--delta",
        ])
        .arg(&baseline_path)
        .output()
        .expect("run delta brief audit");
    assert_eq!(
        delta_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&delta_out.stderr)
    );
    let brief = parse_stdout_json(&delta_out);
    assert_eq!(brief["passed"], true, "{brief}");
    let anchors = brief["anchors"].as_array().expect("anchors");
    assert_eq!(anchors.len(), 1, "{brief}");
    assert_eq!(anchors[0]["baseline_state"], "new", "{brief}");
    assert!(anchors[0].get("doc_hint").is_none(), "{brief}");
}

#[test]
fn audit_evidence_dir_receives_crops_even_with_run_dir() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        animatix_render::testing::skip_if_no_gpu();
        return;
    }
    let (project, input) = temp_project(
        "evidence-dir",
        "config { canvas_size: (160, 90), duration: 1 }\n#0s\nclipped: Text, text: \"clipped text\", at: (10, 10), color: #ffaa00\n",
    );
    let run_dir = project.path().join("runs");
    let evidence_dir = project.path().join("custom-evidence");
    let output = Command::new(target_bin())
        .arg("audit")
        .arg(&input)
        .args([
            "--tier",
            "visual",
            "--at",
            "0,1",
            "--format",
            "json",
            "--fail-on",
            "never",
            "--run-dir",
        ])
        .arg(&run_dir)
        .arg("--evidence")
        .arg(&evidence_dir)
        .output()
        .expect("run audit --evidence");
    assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let report = parse_stdout_json(&output);
    assert_eq!(report["coverage"]["evidence"], "complete", "{report}");
    let entries: Vec<_> = std::fs::read_dir(&evidence_dir)
        .expect("custom evidence dir must exist")
        .filter_map(|e| e.ok())
        .collect();
    assert!(!entries.is_empty(), "custom evidence dir must contain rendered evidence images");
    let has_custom_path = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["anchor"]["crop_path"].as_str())
        .any(|path| path.starts_with(evidence_dir.to_str().unwrap()));
    assert!(has_custom_path, "finding crop_path must point inside --evidence dir: {report}");
}

#[test]
fn audit_scene_scopes_findings_to_target_scene_and_rejects_unknown_scene() {
    let (_project, input) = temp_project(
        "scoped-scene",
        concat!(
            "config { canvas_size: (320, 180) }\n",
            "# Intro\n",
            "config { duration: 1 }\n",
            "#0s\n",
            "intro_ghost: Text, text: \"hidden in intro\", at: (20, 20), opacity: 0\n",
            "play Outro\n",
            "# Outro\n",
            "config { duration: 1 }\n",
            "#0s\n",
            "outro_ghost: Text, text: \"hidden in outro\", at: (20, 60), opacity: 0\n",
        ),
    );

    let scoped = Command::new(target_bin())
        .arg("audit")
        .arg(&input)
        .args([
            "--tier",
            "fast",
            "--scene",
            "Outro",
            "--format",
            "json",
            "--fail-on",
            "never",
        ])
        .output()
        .expect("run scoped audit");
    assert!(scoped.status.success(), "stderr: {}", String::from_utf8_lossy(&scoped.stderr));
    let report = parse_stdout_json(&scoped);
    let findings = report["findings"].as_array().expect("findings array");
    assert!(
        findings.iter().any(|f| f["actor"].as_str() == Some("outro_ghost")),
        "expected Outro finding in scoped audit: {report}"
    );
    assert!(
        findings.iter().all(|f| f["scene"].as_str() != Some("Intro")),
        "scoped audit for Outro must exclude Intro findings: {report}"
    );

    let missing = Command::new(target_bin())
        .arg("audit")
        .arg(&input)
        .args(["--tier", "fast", "--scene", "DoesNotExist"])
        .output()
        .expect("run unknown scene audit");
    assert_eq!(missing.status.code(), Some(2));
    let missing_stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(
        missing_stderr.contains("available scenes: Intro, Outro"),
        "expected available scenes list in error, got: {missing_stderr}"
    );
}

#[test]
fn audit_default_policy_flags_portrait_chrome_zones_and_ignores_landscape() {
    let (_portrait_proj, portrait_input) = temp_project(
        "shorts-portrait",
        concat!(
            "config { canvas_size: (540, 960), duration: 1 }\n",
            "#0s\n",
            "center_ok: Text, text: \"Safe headline\", at: (270, 300), font_size: 28\n",
            "rail_bad: Text, text: \"Right rail clash\", at: (490, 500), font_size: 20\n",
            "bottom_bad: Text, text: \"Bottom chrome clash\", at: (270, 900), font_size: 20\n",
        ),
    );

    // Default policy is platform-agnostic: portrait canvases must NOT emit Shorts safe-area warnings.
    let default_out = Command::new(target_bin())
        .arg("audit")
        .arg(&portrait_input)
        .args(["--tier", "fast", "--format", "json", "--fail-on", "never"])
        .output()
        .expect("run default portrait audit");
    assert!(
        default_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&default_out.stderr)
    );
    let default_report = parse_stdout_json(&default_out);
    assert!(
        !default_report["findings"]
            .as_array()
            .expect("findings")
            .iter()
            .any(|f| f["code"].as_str() == Some("layout.platform-safe-area")),
        "default policy must not emit platform-specific safe-area findings: {default_report}"
    );

    // Explicit --policy shorts opts into platform UI chrome safe-area checks.
    let out = Command::new(target_bin())
        .arg("audit")
        .arg(&portrait_input)
        .args([
            "--policy",
            "shorts",
            "--tier",
            "fast",
            "--format",
            "json",
            "--fail-on",
            "never",
        ])
        .output()
        .expect("run shorts policy portrait audit");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let report = parse_stdout_json(&out);
    let safe_findings: Vec<_> = report["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .filter(|f| f["code"].as_str() == Some("layout.platform-safe-area"))
        .collect();
    let flagged_actors: Vec<_> = safe_findings.iter().filter_map(|f| f["actor"].as_str()).collect();
    assert!(flagged_actors.contains(&"rail_bad"), "{report}");
    assert!(flagged_actors.contains(&"bottom_bad"), "{report}");
    assert!(!flagged_actors.contains(&"center_ok"), "{report}");

    let (_landscape_proj, landscape_input) = temp_project(
        "shorts-landscape",
        concat!(
            "config { canvas_size: (960, 540), duration: 1 }\n",
            "#0s\n",
            "bottom_ok: Text, text: \"Landscape footer\", at: (880, 500), font_size: 20\n",
        ),
    );
    let land_out = Command::new(target_bin())
        .arg("audit")
        .arg(&landscape_input)
        .args([
            "--policy",
            "shorts",
            "--tier",
            "fast",
            "--format",
            "json",
            "--fail-on",
            "never",
        ])
        .output()
        .expect("run shorts landscape audit");
    assert!(land_out.status.success());
    let land_report = parse_stdout_json(&land_out);
    let land_safe = land_report["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .any(|f| f["code"].as_str() == Some("layout.platform-safe-area"));
    assert!(
        !land_safe,
        "landscape canvas must not emit portrait safe-area findings: {land_report}"
    );
}

#[test]
fn audit_directory_resolves_main_amx() {
    let root = tempfile::tempdir().unwrap();
    let sub = root.path().join("project");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(
        sub.join("main.amx"),
        "config { canvas_size: (320, 180) }\n#0s\nbox: Rect, at: (160, 90), size: (40, 40)\n",
    )
    .unwrap();

    let output = Command::new(target_bin())
        .arg("audit")
        .arg(&sub)
        .args(["--tier", "fast", "--format", "json"])
        .output()
        .expect("run audit on directory");
    assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let report = parse_stdout_json(&output);
    assert_eq!(report["schema_version"], 5, "{report}");
    assert_eq!(report["target"]["kind"], "single_scene", "{report}");
}

#[test]
fn audit_default_flags_near_center_alignment_drift() {
    let (_proj, input) = temp_project(
        "alignment-drift",
        r##"
config { canvas_size: (1080, 1920), duration: 1 }
#0s
centered_card: Rect, size: (600, 180), at: (540, 420), color: #334455
drifted_card: Rect, size: (600, 180), at: (470, 960), color: #334455
left_title: Text, text: "Section Heading", at: (48, 120), text_anchor: left, font_size: 42
"##,
    );
    let out = Command::new(target_bin())
        .arg("audit")
        .arg(&input)
        .args(["--tier", "fast", "--format", "json", "--fail-on", "never"])
        .output()
        .expect("run alignment drift audit");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let report = parse_stdout_json(&out);
    let drift_actors: Vec<_> = report["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .filter(|f| f["code"].as_str() == Some("layout.alignment-drift"))
        .filter_map(|f| f["actor"].as_str())
        .collect();
    assert!(drift_actors.contains(&"drifted_card"), "{report}");
    assert!(!drift_actors.contains(&"centered_card"), "{report}");
    assert!(!drift_actors.contains(&"left_title"), "{report}");
}
