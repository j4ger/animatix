use super::*;
use crate::review::facts::TargetFacts;
use crate::review::types::{RenderFacts, RenderStatus, TargetKind};

fn report_with_issue(severity: Severity) -> AuditReport {
    AuditReport {
        input: "demo.amx".into(),
        kind: "audit",
        fail_on: FailOn::Error,
        target: TargetFacts {
            camera_shots: Vec::new(),
            kind: TargetKind::SingleScene,
            duration_s: 1.0,
            width: 64,
            height: 32,
            scenes: Vec::new(),
        },
        render: RenderFacts {
            status: RenderStatus::Skipped,
            reason: "fast tier: GPU pass skipped".into(),
            samples: Vec::new(),
            site_rest: None,
            requested_tier: AuditTier::Fast,
            tier: AuditTier::Fast,
            gpu_unavailable: false,
            frames: Vec::new(),
            deep_probes_used: 0,
            deep_probes_budget: super::super::probe::MAX_VARIANTS,
        },
        sample_times_s: vec![0.0, 1.0],
        frames: vec![FrameFact {
            scope: crate::review::facts::FrameScope::Scene("main".to_string()),
            camera_follow_points: None,
            camera_follow_aim: None,
            time_s: 0.0,
            scene: "main".into(),
            cast: 1,
            actors: Vec::new(),
            ink_fraction: None,
            state_digest: None,
            draw_order: Vec::new(), // Added based on new FrameFact requirement
        }],
        findings: vec![RuleIssue {
            rule_id: "test.rule",
            severity,
            persistence: crate::review::types::Persistence::Held,
            scene: None,
            time_s: Some(0.0),
            actors: vec!["box".into()],
            source_line: Some(1),
            message: "test".into(),
            evidence: serde_json::json!({}),
            fix_hint: None,
            waived_by: None,
            suggestion: "fix it".into(),
            baseline_state: None,
        }],
        summary: Summary {
            errors: if severity == Severity::Error { 1 } else { 0 },
            warnings: if severity == Severity::Warning { 1 } else { 0 },
            infos: if severity == Severity::Info { 1 } else { 0 },
            candidates: if severity == Severity::Info { 1 } else { 0 },
            waived: 0,
        },
        skipped: 3,
        suppressed: Vec::new(),
        coverage: Coverage {
            structural: "complete",
            render: "skipped",
            evidence: "skipped",
            complete: false,
            skipped_rules: Vec::new(),
            skipped_rule_reasons: BTreeMap::new(),
            checks_run: 10,
            checks_skipped: 3,
        },
        failed_stage: None,
        pipeline: PipelineCounters::default(),
        sampling_caps: SamplingCaps::default(),
        source_sha256: String::new(),
        imports_sha256: BTreeMap::new(),
        run: None,
        storyboard: None,
        delta: None,
        budget: None,
        verify_frames: None,
    }
}

#[test]
fn json_schema_has_stable_top_level_keys() {
    let report = report_with_issue(Severity::Warning);
    let json = report.to_json(Detail::Summary);
    for key in [
        "schema_version",
        "kind",
        "input",
        "target",
        "render",
        "sample_times_s",
        "frames",
        "findings",
        "summary",
        "coverage",
    ] {
        assert!(json.get(key).is_some(), "missing {key}");
    }
    assert_eq!(json["schema_version"], 5);
    assert_eq!(json["summary"]["warnings"], 1);
    assert_eq!(json["frames"].as_array().expect("frames array").len(), 1);
    let full = report.to_json(Detail::Full);
    assert_eq!(full["frames"].as_array().expect("frames array").len(), 1);
}

#[test]
fn exit_policy_distinguishes_warnings_from_errors() {
    let warning = report_with_issue(Severity::Warning);
    assert_eq!(warning.exit_code(FailOn::Error), 0);
    assert_eq!(warning.exit_code(FailOn::Warning), 1);
    assert_eq!(warning.exit_code(FailOn::Never), 0);
    let error = report_with_issue(Severity::Error);
    assert_eq!(error.exit_code(FailOn::Error), 1);
}

#[test]
fn crop_bounds_accepts_float_and_integer_rects() {
    let float = serde_json::json!({ "bounds": [230.0, 100.5, 1050.0, 620.25] });
    assert_eq!(crop_bounds(&float), Some([230, 100, 1050, 620]));
    let int = serde_json::json!({ "bounds": [10, 20, 30, 40] });
    assert_eq!(crop_bounds(&int), Some([10, 20, 30, 40]));
}

#[test]
fn crop_bounds_unions_overlap_pairs() {
    let pair = serde_json::json!({
        "bounds_a": [230.0, 100.0, 1050.0, 620.0],
        "bounds_b": [700.0, 50.0, 900.0, 700.0]
    });
    assert_eq!(crop_bounds(&pair), Some([230, 50, 1050, 700]));
    let single = serde_json::json!({ "bounds_a": [1.0, 2.0, 3.0, 4.0] });
    assert_eq!(crop_bounds(&single), Some([1, 2, 3, 4]));
}

#[test]
fn crop_bounds_returns_none_without_geometry() {
    let none = serde_json::json!({ "hidden_time_s": 0.5, "visible_time_s": 1.5 });
    assert_eq!(crop_bounds(&none), None);
    let malformed = serde_json::json!({ "bounds": ["x", "y"] });
    assert_eq!(crop_bounds(&malformed), None);
}

#[test]
fn passed_aligns_with_exit_code_across_fail_on_budget_and_verify_frames() {
    let mut warning = report_with_issue(Severity::Warning);
    warning.fail_on = FailOn::Error;
    assert!(warning.passed());
    assert_eq!(warning.exit_code(warning.fail_on), 0);

    warning.fail_on = FailOn::Warning;
    assert!(!warning.passed());
    assert_eq!(warning.exit_code(warning.fail_on), 1);

    warning.fail_on = FailOn::Never;
    assert!(warning.passed());
    assert_eq!(warning.exit_code(warning.fail_on), 0);

    warning.budget = Some(crate::review::budget::BudgetReport {
        path: "budget.json".into(),
        exceeded: vec![crate::review::budget::BudgetExceeded {
            file: "demo.amx".into(),
            code: "test.rule".into(),
            count: 1,
            allowed: 0,
        }],
        updated: false,
    });
    assert!(!warning.passed());
    assert_eq!(warning.exit_code(warning.fail_on), 1);

    warning.budget = None;
    warning.verify_frames = Some(VerifyFramesOutcome {
        receipt_path: PathBuf::from("receipt.json"),
        output_dir: PathBuf::from("out"),
        fps: String::new(),
        plan_sha256: String::new(),
        frames: Vec::new(),
        error: Some("bad plan".into()),
    });
    assert!(!warning.passed());
    assert_eq!(warning.exit_code(warning.fail_on), 2);
}

#[test]
fn brief_delta_sorts_new_before_unchanged_and_includes_baseline_state() {
    let mut report = report_with_issue(Severity::Error);
    report.findings = vec![
        RuleIssue {
            rule_id: "unchanged.error",
            severity: Severity::Error,
            time_s: Some(0.0),
            actors: vec!["old".into()],
            message: "old error".into(),
            evidence: serde_json::json!({ "crop_path": "old.png" }),
            baseline_state: Some("unchanged".into()),
            ..RuleIssue::default()
        },
        RuleIssue {
            rule_id: "new.warning",
            severity: Severity::Warning,
            time_s: Some(1.0),
            actors: vec!["fresh".into()],
            message: "new warning".into(),
            evidence: serde_json::json!({}),
            baseline_state: Some("new".into()),
            ..RuleIssue::default()
        },
    ];
    report.delta = Some(crate::review::delta::DeltaReport {
        baseline: "base.json".into(),
        new: 1,
        resolved: 0,
        unchanged: 1,
        new_errors: 0,
        new_warnings: 1,
    });

    let brief = report.to_brief_json(1, false);
    let anchors = brief["anchors"].as_array().expect("anchors");
    assert_eq!(anchors.len(), 1);
    assert_eq!(anchors[0]["code"], "new.warning");
    assert_eq!(anchors[0]["baseline_state"], "new");
    assert_eq!(brief["omitted"], 1);
    assert!(anchors[0].get("doc_hint").is_none());
    assert_eq!(brief["doc_hint"], DOC_HINT);
    assert!(brief.get("failed_stage").is_none());
    assert!(brief.get("budget").is_none());
    assert!(brief.get("verify_frames").is_none());
}

#[test]
fn brief_candidates_prioritize_spatial_clearance_ahead_of_low_noise_info_rules() {
    let mut report = report_with_issue(Severity::Info);
    let mut findings = Vec::new();
    for idx in 0..12 {
        findings.push(RuleIssue {
            rule_id: "overlap.explained",
            severity: Severity::Info,
            time_s: Some(0.1 * idx as f64),
            actors: vec![format!("pair_{idx}")],
            message: "explained overlap".into(),
            evidence: serde_json::json!({ "crop_path": format!("crop_{idx}.png") }),
            ..RuleIssue::default()
        });
    }
    findings.push(RuleIssue {
        rule_id: "beat.static-structural",
        severity: Severity::Info,
        time_s: Some(0.2),
        message: "static beat".into(),
        ..RuleIssue::default()
    });
    findings.push(RuleIssue {
        rule_id: "keyframe.redundant",
        severity: Severity::Info,
        time_s: Some(0.3),
        actors: vec!["box".into()],
        message: "redundant keyframe".into(),
        ..RuleIssue::default()
    });
    findings.push(RuleIssue {
        rule_id: "overlap.undeclared",
        severity: Severity::Info,
        time_s: Some(1.5),
        actors: vec!["a".into(), "b".into()],
        message: "undeclared overlap".into(),
        ..RuleIssue::default()
    });
    findings.push(RuleIssue {
        rule_id: "spatial.clearance",
        severity: Severity::Info,
        time_s: Some(2.0),
        actors: vec!["cube_a".into(), "cube_b".into()],
        message: "3D solids interpenetrate".into(),
        evidence: serde_json::json!({ "kind": "solid-penetration" }),
        ..RuleIssue::default()
    });
    report.findings = findings;

    let brief = report.to_brief_json(10, true);
    let anchors = brief["anchors"].as_array().expect("anchors");
    assert_eq!(anchors.len(), 10);
    assert_eq!(anchors[0]["code"], "spatial.clearance");
    assert_eq!(anchors[1]["code"], "overlap.undeclared");
    assert_eq!(anchors[2]["code"], "overlap.explained");
}
