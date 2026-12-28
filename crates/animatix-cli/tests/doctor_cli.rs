//! `animatix doctor --format json` contract.

use std::process::Command;

fn doctor(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_animatix"))
        .args(["--no-color", "doctor"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn json_report_has_the_stable_versioned_schema() {
    let output = doctor(&["--format", "json"]);
    assert!(matches!(output.status.code(), Some(0) | Some(1)));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["kind"], "doctor");
    assert!(report["ok"].is_boolean());
    let environment = &report["environment"];
    assert!(environment["os"].is_string());
    assert!(environment["arch"].is_string());
    assert!(environment["video_feature"].is_boolean());
    assert!(environment["gpu_backend"].is_string());
    let checks = report["checks"].as_array().expect("checks array");
    let ids: Vec<&str> = checks.iter().filter_map(|check| check["id"].as_str()).collect();
    for id in [
        "gpu",
        "text-shaping",
        "ffmpeg-sidecar",
        "audio-aac",
        "video-h264",
        "video-vp9",
        "ffmpeg-cli",
    ] {
        assert!(ids.contains(&id), "missing check {id}: {ids:?}");
    }
    let vp9 = checks.iter().find(|c| c["id"] == "video-vp9").unwrap();
    assert_eq!(vp9["optional"], true, "VP9 should be optional so H.264+AAC suffices");
    for check in checks {
        assert!(check["name"].is_string());
        assert!(check["ok"].is_boolean());
        assert!(check["optional"].is_boolean());
        assert!(check["detail"].is_null() || check["detail"].is_string());
    }
    let required_ok = checks.iter().all(|check| check["ok"] == true || check["optional"] == true);
    assert_eq!(report["ok"], required_ok);
    let expected_exit = if report["ok"] == true { 0 } else { 1 };
    assert_eq!(output.status.code(), Some(expected_exit));
}

#[test]
fn text_report_names_every_probe_and_the_environment() {
    let output = doctor(&["--format", "text"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("OK ") || stdout.contains("MISSING "), "{stdout}");
    for name in ["GPU", "Text shaping", "AAC", "H.264", "VP9", "FFmpeg CLI"] {
        assert!(stdout.contains(name), "missing {name}: {stdout}");
    }
    assert!(stdout.contains("Environment:"), "{stdout}");
    assert!(stdout.contains("video="), "{stdout}");
    assert!(stdout.contains("gpu="), "{stdout}");
}
