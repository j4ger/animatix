//! End-to-end checks for the P5 audit rules: reveal hints for hidden actors,
//! cross-scene transition collisions, and 3D spatial clearance.

use std::process::Command;

mod common;
use common::temp_project;

fn audit_json(name: &str, source: &str) -> serde_json::Value {
    let (project, input) = temp_project(name, source);
    let output = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .arg("audit")
        .arg(&input)
        .args([
            "--tier",
            "fast",
            "--format",
            "json",
            "--fail-on",
            "never",
            "--run-dir",
        ])
        .arg(project.path().join("runs"))
        .output()
        .expect("run audit");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!("audit output is not JSON: {error}\n{}", String::from_utf8_lossy(&output.stdout))
    })
}

fn findings<'a>(report: &'a serde_json::Value, code: &str) -> Vec<&'a serde_json::Value> {
    report["findings"]
        .as_array()
        .expect("findings array")
        .iter()
        .filter(|finding| finding["code"] == code)
        .collect()
}

#[test]
fn opacity_never_positive_exposes_a_machine_reveal_hint() {
    let report = audit_json(
        "p5-opacity-hint",
        "config { canvas_size: (320, 180) }\n#0s\nghost: Text, text: \"hidden\", at: (40, 40), opacity: 0\n",
    );
    let opacity = findings(&report, "actor.opacity-never-positive");
    let finding = opacity.first().expect("opacity finding");
    assert_eq!(finding["fix"]["kind"], "add_reveal");
    assert_eq!(finding["fix"]["applicability"], "machine");
    assert_eq!(finding["fix"]["target"], "ghost");
    assert!(
        finding["fix"]["snippet"]
            .as_str()
            .is_some_and(|snippet| snippet.contains("fade_in(target: ghost")),
        "{finding}"
    );
    assert!(
        finding["suggestion"].as_str().is_some_and(|text| text.contains("opacity")),
        "{finding}"
    );
}

#[test]
fn transition_overlap_fires_on_a_cross_scene_dissolve() {
    let report = audit_json(
        "p5-transition-overlap",
        concat!(
            "config { canvas_size: (640, 360) }\n",
            "# Intro\nconfig { duration: 2 }\n#0s\n",
            "outgoing: Text, text: \"Outgoing headline\", at: (320, 180), font_size: 48, color: #ffffff\n",
            "play Next [fade, 1s]\n",
            "# Next\nconfig { duration: 2 }\n#0s\n",
            "incoming: Text, text: \"Incoming headline\", at: (320, 180), font_size: 48, color: #ffffff\n",
        ),
    );
    let overlaps = findings(&report, "transition.overlap");
    assert_eq!(overlaps.len(), 1, "{report}");
    let finding = overlaps[0];
    assert_eq!(finding["evidence"]["from_scene"], "Intro");
    assert_eq!(finding["evidence"]["to_scene"], "Next");
    assert_eq!(finding["evidence"]["outgoing_actor"], "outgoing");
    assert_eq!(finding["evidence"]["incoming_actor"], "incoming");
    assert!(finding["evidence"]["overlap_ratio"].as_f64().unwrap() >= 0.15);
    assert_eq!(finding["fix"]["kind"], "separate_or_waive");
    assert_eq!(finding["fix"]["applicability"], "maybe");
    assert!(finding["suggestion"].as_str().is_some_and(|text| text.contains("Fade")));
}

#[test]
fn transition_overlap_stays_clean_with_separate_bands_or_an_early_fade() {
    let bands = audit_json(
        "p5-transition-bands",
        concat!(
            "config { canvas_size: (640, 360) }\n",
            "# Intro\nconfig { duration: 2 }\n#0s\n",
            "outgoing: Text, text: \"Outgoing headline\", at: (320, 90), font_size: 48, color: #ffffff\n",
            "play Next [fade, 1s]\n",
            "# Next\nconfig { duration: 2 }\n#0s\n",
            "incoming: Text, text: \"Incoming headline\", at: (320, 270), font_size: 48, color: #ffffff\n",
        ),
    );
    assert!(findings(&bands, "transition.overlap").is_empty(), "{bands}");

    let early_fade = audit_json(
        "p5-transition-early-fade",
        concat!(
            "config { canvas_size: (640, 360) }\n",
            "# Intro\nconfig { duration: 2 }\n#0s\n",
            "outgoing: Text, text: \"Outgoing headline\", at: (320, 180), font_size: 48, color: #ffffff\n",
            "#0.4s\nfade_out(target: outgoing, duration: 400ms)\n",
            "play Next [fade, 1s]\n",
            "# Next\nconfig { duration: 2 }\n#0s\n",
            "incoming: Text, text: \"Incoming headline\", at: (320, 180), font_size: 48, color: #ffffff\n",
        ),
    );
    assert!(findings(&early_fade, "transition.overlap").is_empty(), "{early_fade}");
}

#[test]
fn spatial_clearance_flags_captions_over_3d_silhouettes() {
    let report = audit_json(
        "p5-spatial-caption",
        concat!(
            "config { canvas_size: (640, 360) }\n#0s\n",
            "rig: Space3D, at: (320, 180), view: ortho(0, 0) {\n",
            "  cube: Box3D, size: (220, 120, 100), color: #f0a020\n",
            "}\n",
            "caption: Text, text: \"Over the cube\", at: (320, 180), font_size: 32, color: #ffffff\n",
        ),
    );
    let conflicts = findings(&report, "spatial.clearance");
    let finding = conflicts.first().expect("caption clearance finding");
    assert_eq!(finding["evidence"]["kind"], "overlay-silhouette");
    assert_eq!(finding["evidence"]["text_actor"], "caption");
    assert_eq!(finding["evidence"]["spatial_actor"], "cube");
    assert_eq!(finding["evidence"]["space"], "rig");
}

#[test]
fn spatial_clearance_flags_deep_solid_penetration() {
    let report = audit_json(
        "p5-spatial-penetration",
        concat!(
            "config { canvas_size: (640, 360) }\n#0s\n",
            "rig: Space3D, at: (320, 180), view: ortho(20, 20) {\n",
            "  first: Box3D, xyz: (0, 0, 0), size: (180, 140, 100), color: #f0a020\n",
            "  second: Box3D, xyz: (40, 0, 20), size: (160, 120, 100), color: #20a0f0\n",
            "}\n",
        ),
    );
    let conflicts = findings(&report, "spatial.clearance");
    let finding = conflicts.first().expect("solid clearance finding");
    assert_eq!(finding["evidence"]["kind"], "solid-penetration");
    assert_eq!(finding["evidence"]["kinds"], serde_json::json!(["box", "box"]));
    assert!(finding["evidence"]["overlap_volume_ratio"].as_f64().unwrap() >= 0.08);
}

#[test]
fn spatial_clearance_stays_clean_for_separated_geometry_and_captions() {
    let report = audit_json(
        "p5-spatial-clean",
        concat!(
            "config { canvas_size: (640, 360) }\n#0s\n",
            "rig: Space3D, at: (320, 160), view: ortho(20, 20) {\n",
            "  first: Box3D, xyz: (-120, 0, 0), size: (80, 80, 70), color: #f0a020\n",
            "  second: Box3D, xyz: (120, 0, 0), size: (80, 80, 70), color: #20a0f0\n",
            "}\n",
            "caption: Text, text: \"Clear band\", at: (320, 330), font_size: 28, color: #ffffff\n",
        ),
    );
    assert!(findings(&report, "spatial.clearance").is_empty(), "{report}");
}
