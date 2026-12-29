//! Good/Bad AMX-11 benchmark corpus tests covering event-midpoint sampling,
//! LCA layout-vs-stack classification, declarative semantic assertions,
//! machine-readable actor content & identity facts, and multi-scene cue resolution.

use super::helpers::*;
use crate::review::types::{Detail, FailOn, ReviewOptions, SampleSpec};

fn run_fast_audit(
    source: &str,
    samples: SampleSpec,
    max_frames: usize,
) -> crate::review::report::AuditReport {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("bench.amx");
    std::fs::write(&path, source).expect("write bench.amx");
    let options = ReviewOptions {
        policy: Policy::Default,
        samples,
        max_frames,
        tier: AuditTier::Fast,
        facts_only: false,
        detail: Detail::Full,
        fail_on: FailOn::Error,
        times: None,
        display_width: None,
        min_text_height: None,
        anchors: 10,
        candidates: true,
        delta: None,
        budget: None,
        update_budget: false,
        storyboard: None,
        run_dir: None,
        verify_frames: None,
        scene: None,
    };
    crate::review::run_review(
        &path,
        &crate::build::BuildOverrides::default(),
        &options,
        "audit",
        None,
    )
    .expect("run_review")
}

#[test]
fn amx11_good_events_sampling_emits_caps_and_skip_reasons() {
    let source = concat!(
        "#0s\n",
        "card: Rect, at: (300, 300), size: (120, 80), opacity: 1\n",
        "#2s\n",
        "card.at = (500, 300) [1s]\n",
    );
    let report = run_fast_audit(source, SampleSpec::Events, 32);
    let json = report.to_json(Detail::Full);

    assert!(report.passed(), "clean scene should pass: {:?}", report.findings);
    assert!(
        report.sample_times_s.iter().any(|&t| (t - 1.0).abs() < 0.01),
        "events sampling should include midpoint 1.0s: {:?}",
        report.sample_times_s
    );
    assert!(
        report.sample_times_s.iter().any(|&t| (t - 2.5).abs() < 0.01),
        "events sampling should include action midpoint 2.5s: {:?}",
        report.sample_times_s
    );
    assert_eq!(json["sampling_caps"]["base_samples_capped"], false);
    assert_eq!(
        json["sampling_caps"]["max_probe_frames"],
        crate::review::samples::MAX_PROBE_FRAMES
    );
    let reasons = json["coverage"]["skipped_rule_reasons"]
        .as_object()
        .expect("skipped_rule_reasons object");
    assert_eq!(
        reasons.get("frame.blank").and_then(|v| v.as_str()),
        Some("requires_tier:visual")
    );
    assert!(
        !reasons.contains_key("text.small-at-display"),
        "text.small-at-display should run by default at DEFAULT_DISPLAY_WIDTH: {reasons:?}"
    );
}

#[test]
fn amx11_capped_events_sampling_reports_truncation() {
    let source = concat!(
        "#0s\n",
        "box: Rect, at: (100, 100), size: (60, 60), opacity: 1\n",
        "#1s\nbox.at = (200, 100) [0.5s]\n",
        "#2s\nbox.at = (300, 100) [0.5s]\n",
        "#3s\nbox.at = (400, 100) [0.5s]\n",
        "#4s\nbox.at = (500, 100) [0.5s]\n",
    );
    let report = run_fast_audit(source, SampleSpec::Events, 4);
    let json = report.to_json(Detail::Full);
    assert_eq!(json["sampling_caps"]["base_samples_capped"], true);
    assert_eq!(json["sampling_caps"]["emitted_base_samples"], 4);
    assert!(
        json["sampling_caps"]["requested_base_samples"].as_u64().unwrap_or(0) > 4,
        "requested_base_samples should exceed cap"
    );
}

#[test]
fn amx11_lca_distinguishes_layout_sibling_from_stack_and_group() {
    let dummy_frame = frame(0.0, vec![]);

    // Row inside an outer Stack: LCA is Row -> "layout_sibling"
    let mut row_a = actor("a");
    row_a.parent = Some("row".into());
    row_a.ancestors = vec!["row".into(), "outer_stack".into()];
    row_a.ancestor_types = vec![
        ("row".into(), "Row".into()),
        ("outer_stack".into(), "Stack".into()),
    ];
    row_a.stack_ancestors = vec!["outer_stack".into()];
    row_a.group_ancestors = vec!["row".into(), "outer_stack".into()];

    let mut row_b = row_a.clone();
    row_b.label = "b".into();
    row_b.actor_id = "main:b".into();

    assert_eq!(structural::overlap_relation(&row_a, &row_b, &dummy_frame), "layout_sibling");

    // Direct Stack siblings: LCA is Stack -> "same_stack"
    let mut stack_a = actor("sa");
    stack_a.parent = Some("layer".into());
    stack_a.ancestors = vec!["layer".into()];
    stack_a.ancestor_types = vec![("layer".into(), "Stack".into())];
    stack_a.stack_ancestors = vec!["layer".into()];
    let mut stack_b = stack_a.clone();
    stack_b.label = "sb".into();
    assert_eq!(structural::overlap_relation(&stack_a, &stack_b, &dummy_frame), "same_stack");

    // Direct Group siblings: LCA is Group -> "same_group"
    let mut grp_a = actor("ga");
    grp_a.parent = Some("grp".into());
    grp_a.ancestors = vec!["grp".into()];
    grp_a.ancestor_types = vec![("grp".into(), "Group".into())];
    grp_a.group_ancestors = vec!["grp".into()];
    let mut grp_b = grp_a.clone();
    grp_b.label = "gb".into();
    assert_eq!(structural::overlap_relation(&grp_a, &grp_b, &dummy_frame), "same_group");
}

#[test]
fn amx11_bad_layout_sibling_overlap_surfaces_as_undeclared_not_explained() {
    let mut facts = base_facts();
    let mut a = actor("card_a");
    a.parent = Some("row".into());
    a.ancestors = vec!["row".into(), "wrapper".into()];
    a.ancestor_types = vec![
        ("row".into(), "Row".into()),
        ("wrapper".into(), "Stack".into()),
    ];
    a.stack_ancestors = vec!["wrapper".into()];

    let mut b = a.clone();
    b.label = "card_b".into();
    b.actor_id = "main:card_b".into();

    facts.actors = vec![a, b];
    facts.frames = vec![frame(
        0.5,
        vec![
            actor_frame("card_a", 1.0, Some(Box2::new(10.0, 10.0, 50.0, 50.0))),
            actor_frame("card_b", 1.0, Some(Box2::new(30.0, 10.0, 70.0, 50.0))),
        ],
    )];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    let undeclared = run
        .issues
        .iter()
        .find(|i| i.rule_id == "overlap.undeclared")
        .expect("layout_sibling overlap must emit overlap.undeclared");
    assert_eq!(undeclared.evidence["relation"], "layout_sibling");
    assert!(!run.issues.iter().any(|i| i.rule_id == "overlap.explained"));
}

#[test]
fn amx11_good_and_bad_declarative_assertions() {
    let good_source = concat!(
        "// audit: assert-instances cards = 3\n",
        "// audit: assert-min-gap cards >= 16px\n",
        "#0s\n",
        "cards: Row, gap: 24, at: (640, 360) {\n",
        "    c1: Rect, size: (80, 60), opacity: 1\n",
        "    c2: Rect, size: (80, 60), opacity: 1\n",
        "    c3: Rect, size: (80, 60), opacity: 1\n",
        "}\n",
    );
    let good_report = run_fast_audit(good_source, SampleSpec::Events, 16);
    assert!(
        !good_report.findings.iter().any(|f| f.rule_id.starts_with("assert.")),
        "good assertions should pass: {:?}",
        good_report.findings
    );

    let bad_source = concat!(
        "// audit: assert-instances cards = 4\n",
        "// audit: assert-min-gap cards >= 40px\n",
        "#0s\n",
        "cards: Row, gap: 8, at: (640, 360) {\n",
        "    c1: Rect, size: (80, 60), opacity: 1\n",
        "    c2: Rect, size: (80, 60), opacity: 1\n",
        "    c3: Rect, size: (80, 60), opacity: 1\n",
        "}\n",
    );
    let bad_report = run_fast_audit(bad_source, SampleSpec::Events, 16);
    assert!(!bad_report.passed());
    assert!(
        bad_report.findings.iter().any(|f| f.rule_id == "assert.instance-count"),
        "expected assert.instance-count failure: {:?}",
        bad_report.findings
    );
    assert!(
        bad_report.findings.iter().any(|f| f.rule_id == "assert.min-gap"),
        "expected assert.min-gap failure: {:?}",
        bad_report.findings
    );
}

#[test]
fn amx11_sampled_content_and_identity_fields_and_generated_by() {
    let source = concat!(
        "#0s\n",
        "headline: Text(\"Latency Budget\"), at: (400, 120), shared_id: \"hero_title\", opacity: 1\n",
        "metric: Counter, value: 12, decimals: 0, suffix: \"ms\", at: (400, 240), opacity: 1\n",
        "#1s\n",
        "metric.value = 48 [1s]\n",
    );
    let report = run_fast_audit(source, SampleSpec::Events, 16);
    let json = report.to_json(Detail::Full);
    let frames = json["frames"].as_array().expect("frames array");
    let first_actors = frames[0]["actors"].as_array().expect("actors array");

    let headline = first_actors.iter().find(|a| a["label"] == "headline").expect("headline actor");
    assert_eq!(headline["actor_id"], "main:headline");
    assert!(headline["entity_index"].is_u64());
    assert_eq!(headline["actor_type"], "Text");
    assert_eq!(headline["shared_id"], "hero_title");
    assert_eq!(headline["content"]["text"], "Latency Budget");

    let last_actors = frames.last().unwrap()["actors"].as_array().expect("last actors");
    let metric_end = last_actors.iter().find(|a| a["label"] == "metric").expect("metric actor");
    assert_eq!(metric_end["actor_type"], "Counter");
    assert_eq!(metric_end["content"]["numeric_value"], 48.0);
    assert_eq!(metric_end["content"]["formatted_value"], "48ms");

    // Verify generated_by suppresses actor.opacity-never-positive for Graph/BarChart helpers
    let mut facts = base_facts();
    let mut helper = actor("chart_helper");
    helper.generated_by = Some("BarChart".into());
    helper.max_effective_opacity = 0.0;
    facts.actors.push(helper);
    facts.frames.push(frame(0.0, vec![actor_frame("chart_helper", 0.0, None)]));
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    assert!(
        !run.issues.iter().any(|i| i.rule_id == "actor.opacity-never-positive"),
        "generated_by BarChart helper should be skipped by actor.opacity-never-positive"
    );
}

#[test]
fn amx11_multiscene_resolves_scene_local_cues_to_global_clock() {
    let source = concat!(
        "# Intro\n",
        "config { duration: 2 }\n",
        "#0s\n",
        "a: Rect, at: (200, 200), size: (80, 80), opacity: 1\n",
        "#1s\n",
        "#cue:beat_intro\n",
        "a.at = (300, 200) [1s]\n",
        "# Outro\n",
        "config { duration: 2 }\n",
        "#0s\n",
        "b: Circle, at: (400, 200), radius: 40, opacity: 1\n",
        "#0.5s\n",
        "#cue:beat_outro\n",
        "b.at = (500, 200) [1s]\n",
    );
    let report = run_fast_audit(source, SampleSpec::Events, 32);
    let json = report.to_json(Detail::Full);
    let scenes = json["target"]["scenes"].as_array().expect("scenes array");
    let outro = scenes.iter().find(|s| s["name"] == "Outro").expect("Outro scene");
    let outro_start = outro["start_s"].as_f64().expect("outro start_s");
    let outro_cues = outro["cues"].as_array().expect("outro cues");
    let cue = outro_cues.iter().find(|c| c["name"] == "beat_outro").expect("beat_outro cue");
    assert!((cue["local_time_s"].as_f64().unwrap() - 0.5).abs() < 1e-4);
    assert!((cue["global_time_s"].as_f64().unwrap() - (outro_start + 0.5)).abs() < 1e-4);
    assert!(
        report.sample_times_s.iter().any(|&t| (t - (outro_start + 0.5)).abs() < 0.01),
        "events sampling must include multi-scene global cue time"
    );
}
