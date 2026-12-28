//! End-to-end checks for the P5 audit rules: reveal hints for hidden actors,
//! cross-scene transition collisions, and 3D spatial clearance.

use std::process::Command;

use crate::common::temp_project;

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

fn audit_brief_json(name: &str, source: &str) -> serde_json::Value {
    let (project, input) = temp_project(name, source);
    let output = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .arg("audit")
        .arg(&input)
        .args([
            "--tier",
            "fast",
            "--format",
            "brief",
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
fn spatial_lights_do_not_trigger_opacity_never_positive() {
    let report = audit_json(
        "p5-spatial-light-opacity",
        concat!(
            "config { canvas_size: (320, 180), duration: 2 }\n",
            "#0s\n",
            "stage: Space3D, at: (160, 90), lighting: none {\n",
            "  pulse: Group, opacity: 0 {\n",
            "    lamp: Light, xyz: (0, 0, 0), color: #ffffff, radius: 120, intensity: 1.5\n",
            "  }\n",
            "}\n",
        ),
    );
    let opacity = findings(&report, "actor.opacity-never-positive");
    assert!(
        !opacity.iter().any(|finding| finding["actor"] == "lamp"),
        "Light should not be flagged by actor.opacity-never-positive: {report}"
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
    assert!(
        finding["suggestion"]
            .as_str()
            .is_some_and(|text| text.contains("`dip`") && text.contains("fade outgoing text")),
        "{finding}"
    );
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
fn transition_overlap_ignores_spatial_wipes_and_pushes() {
    for (name, transition) in [
        ("wipe-left", "wipe_left"),
        ("push-left", "push_left"),
        ("dip", "dip"),
    ] {
        let source = format!(
            concat!(
                "config {{ canvas_size: (640, 360) }}\n",
                "# Intro\nconfig {{ duration: 2 }}\n#0s\n",
                "outgoing: Text, text: \"Outgoing headline\", at: (320, 180), font_size: 48, color: #ffffff\n",
                "play Next [{transition}, 1s]\n",
                "# Next\nconfig {{ duration: 2 }}\n#0s\n",
                "incoming: Text, text: \"Incoming headline\", at: (320, 180), font_size: 48, color: #ffffff\n",
            ),
            transition = transition
        );
        let report = audit_json(&format!("p5-transition-{name}"), &source);
        assert!(
            findings(&report, "transition.overlap").is_empty(),
            "expected no transition.overlap for {transition}: {report}"
        );
    }
}

#[test]
fn spatial_clearance_flags_captions_over_3d_silhouettes() {
    let source = concat!(
        "config { canvas_size: (640, 360) }\n#0s\n",
        "rig: Space3D, at: (320, 180), view: ortho(0, 0) {\n",
        "  cube: Box3D, size: (220, 120, 100), color: #f0a020\n",
        "}\n",
        "caption: Text, text: \"Over the cube\", at: (320, 180), font_size: 32, color: #ffffff\n",
    );
    let report = audit_json("p5-spatial-caption", source);
    let conflicts = findings(&report, "spatial.clearance");
    let finding = conflicts.first().expect("caption clearance finding");
    assert_eq!(finding["severity"], "warning");
    assert_eq!(finding["evidence"]["kind"], "overlay-silhouette");
    assert_eq!(finding["evidence"]["text_actor"], "caption");
    assert_eq!(finding["evidence"]["spatial_actor"], "cube");
    assert_eq!(finding["evidence"]["space"], "rig");
    assert!(report["summary"]["warnings"].as_u64().unwrap() >= 1);

    let brief = audit_brief_json("p5-spatial-caption-brief", source);
    assert_eq!(brief["passed"], true);
    assert_eq!(brief["next_action"], "fix_warnings");
    assert!(
        brief["anchors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|anchor| anchor["code"] == "spatial.clearance"),
        "{brief}"
    );
}

#[test]
fn spatial_clearance_flags_deep_solid_penetration() {
    let source = concat!(
        "config { canvas_size: (640, 360) }\n#0s\n",
        "rig: Space3D, at: (320, 180), view: ortho(20, 20) {\n",
        "  first: Box3D, xyz: (0, 0, 0), size: (180, 140, 100), color: #f0a020\n",
        "  second: Box3D, xyz: (40, 0, 20), size: (160, 120, 100), color: #20a0f0\n",
        "}\n",
    );
    let report = audit_json("p5-spatial-penetration", source);
    let conflicts = findings(&report, "spatial.clearance");
    let finding = conflicts.first().expect("solid clearance finding");
    assert_eq!(finding["severity"], "info");
    assert_eq!(finding["evidence"]["kind"], "solid-penetration");
    assert_eq!(finding["evidence"]["kinds"], serde_json::json!(["box", "box"]));
    assert!(finding["evidence"]["overlap_volume_ratio"].as_f64().unwrap() >= 0.08);

    let brief = audit_brief_json("p5-spatial-penetration-brief", source);
    assert_eq!(brief["passed"], true, "{brief}");
    assert_eq!(brief["summary"]["warnings"], 0);
    assert!(brief["anchors"].as_array().unwrap().is_empty(), "{brief}");
}

#[test]
fn allow_overlap_waives_caption_clearance_and_transition_overlap() {
    let report = audit_json(
        "p5-spatial-transition-waiver",
        concat!(
            "config { canvas_size: (640, 360) }\n",
            "# Intro\nconfig { duration: 2 }\n#0s\n",
            "// layout: allow-overlap - intentional overlay\n",
            "outgoing: Text, text: \"Outgoing headline\", at: (320, 180), font_size: 48, color: #ffffff\n",
            "play Next [fade, 1s]\n",
            "# Next\nconfig { duration: 2 }\n#0s\n",
            "rig: Space3D, at: (320, 180), view: ortho(0, 0) {\n",
            "  cube: Box3D, size: (220, 120, 100), color: #f0a020\n",
            "}\n",
        ),
    );

    let caption = findings(&report, "spatial.clearance")
        .into_iter()
        .find(|finding| finding["evidence"]["kind"] == "overlay-silhouette")
        .expect("caption clearance finding");
    assert_eq!(caption["severity"], "info");
    assert!(caption["waived_by"].is_string(), "{caption}");

    let overlap = findings(&report, "transition.overlap")
        .into_iter()
        .find(|finding| finding["evidence"]["outgoing_actor"] == "outgoing")
        .expect("transition overlap finding");
    assert_eq!(overlap["severity"], "info");
    assert!(overlap["waived_by"].is_string(), "{overlap}");

    assert_eq!(report["summary"]["warnings"], 0, "{report}");
    assert!(findings(&report, "layout.marker-unused").is_empty(), "{report}");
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

#[test]
fn spatial_clearance_ignores_captions_over_a_hidden_space3d() {
    let hidden = concat!(
        "config { canvas_size: (640, 360), duration: 3 }\n#0s\n",
        "rig: Space3D, at: (320, 180), view: ortho(0, 0), opacity: 0 {\n",
        "  cube: Box3D, size: (220, 120, 100), color: #f0a020\n",
        "}\n",
        "caption: Text, text: \"Over the cube\", at: (320, 180), font_size: 32, color: #ffffff\n",
    );
    let hidden_report = audit_json("p5-spatial-hidden-space3d", hidden);
    assert!(findings(&hidden_report, "spatial.clearance").is_empty(), "{hidden_report}");

    let revealed = concat!(
        "config { canvas_size: (640, 360), duration: 3 }\n#0s\n",
        "rig: Space3D, at: (320, 180), view: ortho(0, 0), opacity: 0 {\n",
        "  cube: Box3D, size: (220, 120, 100), color: #f0a020\n",
        "}\n",
        "caption: Text, text: \"Over the cube\", at: (320, 180), font_size: 32, color: #ffffff\n",
        "#1s\nrig.opacity = 1 [0.2s]\n",
    );
    let revealed_report = audit_json("p5-spatial-revealed-space3d", revealed);
    let finding = findings(&revealed_report, "spatial.clearance")
        .into_iter()
        .find(|finding| finding["evidence"]["kind"] == "overlay-silhouette")
        .expect("caption clearance finding after the Space3D becomes visible");
    assert_eq!(finding["severity"], "warning", "{finding}");
}

fn audit_candidates_json(name: &str, source: &str) -> serde_json::Value {
    let (project, input) = temp_project(name, source);
    let output = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .arg("audit")
        .arg(&input)
        .args([
            "--tier",
            "fast",
            "--candidates",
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

#[test]
fn delayed_fade_hold_keyframes_are_not_flagged_redundant() {
    let source = concat!(
        "config { canvas_size: (640, 360), duration: 4 }
",
        "card: Rect((120, 80)), at: (320, 180), color: #38bdf8
",
        "#1s
",
        "fade_in(card) [0.5s, out]
",
        "#3s
",
        "fade_out(card) [0.5s, out]
",
    );
    let report = audit_candidates_json("p5-keyframe-hold-not-redundant", source);
    assert!(findings(&report, "keyframe.redundant").is_empty(), "{report}");
}

#[test]
fn trailing_no_op_keyframe_is_still_flagged_redundant() {
    let source = concat!(
        "config { canvas_size: (640, 360), duration: 3 }
",
        "#0s
",
        "card: Rect((120, 80)), at: (320, 180), color: #38bdf8, opacity: 1
",
        "#2s
",
        "card.opacity = 1
",
    );
    let report = audit_candidates_json("p5-keyframe-trailing-noop", source);
    let redundant = findings(&report, "keyframe.redundant");
    assert!(
        redundant
            .iter()
            .any(|f| f["actor"] == "card" && f["evidence"]["property"] == "opacity"),
        "{report}"
    );
}

#[test]
fn spatial_clearance_ignores_cross_scene_caption_during_transition() {
    let source = r#"
config { canvas_size: (640, 360) }
# SceneA
config { duration: 2 }
#0s
caption_a: Text, text: "Chapter A Title", at: (320, 180), font_size: 32, color: #ffffff
play SceneB [wipe_left, 500ms]
# SceneB
config { duration: 2 }
#0s
rig_b: Space3D, at: (320, 180), view: ortho(0, 0) {
  cube_b: Box3D, size: (220, 120, 100), color: #f0a020
}
"#;
    let report = audit_json("p5-spatial-cross-scene-transition", source);
    let conflicts = findings(&report, "spatial.clearance");
    assert!(
        conflicts.is_empty(),
        "did not expect cross-scene spatial.clearance between SceneA caption and SceneB 3D actor: {report}"
    );
}
