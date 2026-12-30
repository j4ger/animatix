use super::helpers::*;

#[test]
fn test_brief_json_filters_info_explained_and_redundant_unless_waived() {
    let report = crate::review::report::AuditReport {
        input: "demo.amx".into(),
        kind: "audit",
        fail_on: crate::review::types::FailOn::Error,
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
            deep_probes_budget: crate::review::probe::MAX_VARIANTS,
        },
        sample_times_s: vec![0.0],
        frames: Vec::new(),
        findings: vec![
            test_issue("overlap.explained", Severity::Info, "a, b", "explained overlap", None),
            test_issue("keyframe.redundant", Severity::Info, "a", "redundant keyframe", None),
            test_issue(
                "overlap.explained",
                Severity::Info,
                "c, d",
                "waived explained overlap",
                Some("// layout: allow-overlap"),
            ),
            test_issue("actor.clipped", Severity::Warning, "e", "clipped", None),
        ],
        summary: crate::review::report::Summary {
            errors: 0,
            warnings: 1,
            infos: 3,
            candidates: 3,
            waived: 1,
        },
        skipped: 0,
        suppressed: Vec::new(),
        coverage: crate::review::report::Coverage {
            structural: "complete",
            render: "skipped",
            evidence: "skipped",
            complete: false,
            skipped_rules: Vec::new(),
            skipped_rule_reasons: std::collections::BTreeMap::new(),
            checks_run: 10,
            checks_skipped: 0,
        },
        failed_stage: None,
        pipeline: crate::review::types::PipelineCounters::default(),
        sampling_caps: crate::review::types::SamplingCaps::default(),
        source_sha256: String::new(),
        imports_sha256: std::collections::BTreeMap::new(),
        run: None,
        storyboard: None,
        delta: None,
        budget: None,
        verify_frames: None,
    };

    let brief = report.to_brief_json(10, false);
    let findings = brief["anchors"].as_array().expect("anchors array");
    assert_eq!(findings.len(), 2);
    let codes: Vec<_> = findings.iter().map(|f| f["code"].as_str().unwrap()).collect();
    assert!(codes.contains(&"overlap.explained"));
    assert!(codes.contains(&"actor.clipped"));
    assert!(!codes.contains(&"keyframe.redundant"));
    assert_eq!(brief["summary"]["infos"], 3);
}

#[test]
fn invalid_marker_points_to_audit_guide() {
    let markers = crate::review::markers::parse_markers("// layout: invalid");
    let run = evaluate(&base_facts(), &markers, Policy::Default, None, AuditTier::Deep);
    let issue = run
        .issues
        .iter()
        .find(|issue| issue.rule_id == "layout.marker-invalid")
        .expect("invalid marker must produce a diagnostic");
    assert_eq!(issue.suggestion, "Fix or remove the marker; see docs/audit.md for the syntax.");
}

#[test]
fn explain_figure_audit_has_zero_structural_errors() {
    let report = explain_figure_audit_report();
    assert_eq!(report.summary.errors, 0, "{}", explain_figure_evidence(&report));
}

#[test]
fn explain_figure_audit_stays_within_existing_budget_by_finding_code() {
    let report = explain_figure_audit_report();
    assert!(
        report.budget.as_ref().unwrap().exceeded.is_empty(),
        "{}",
        explain_figure_evidence(&report)
    );
}

#[test]
fn explain_figure_audit_has_no_text_overflow_finding() {
    let report = explain_figure_audit_report();
    assert!(
        !report.findings.iter().any(|finding| finding.rule_id == "text.overflow"),
        "{}",
        explain_figure_evidence(&report)
    );
}

#[test]
fn explain_figure_note_after_entrance_is_at_least_partly_on_frame() {
    explain_figure_assert_visible_actor_on_frame("note", f64::EPSILON);
}

#[test]
fn explain_figure_note_after_entrance_is_at_least_98_percent_on_frame() {
    // Same boundary as actor.clipped, not a relaxation of the audit policy.
    explain_figure_assert_visible_actor_on_frame("note", 0.98);
}

#[test]
fn explain_figure_note_has_no_actor_clipped_finding() {
    let report = explain_figure_audit_report();
    assert!(
        !report.findings.iter().any(|finding| {
            finding.rule_id == "actor.clipped" && finding.actor_display().as_deref() == Some("note")
        }),
        "{}",
        explain_figure_evidence(&report)
    );
}

#[test]
fn clipped_rule_skips_frames_with_zero_draw_commands() {
    let mut facts = base_facts();
    let mut captions = actor("subs");
    captions.is_text = true;
    facts.actors = vec![captions];
    let mut empty_frame = actor_frame("subs", 1.0, Some(Box2::new(0.0, 680.0, 1280.0, 760.0)));
    empty_frame.on_frame_fraction = 0.5;
    empty_frame.draw_commands = Some(0);
    facts.frames = vec![frame(0.0, vec![empty_frame])];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(
        !run.issues.iter().any(|issue| issue.rule_id == "actor.clipped"),
        "zero-draw-command frames (such as empty Captions) must not trigger actor.clipped: {:?}",
        run.issues
    );
}

#[test]
fn text_low_opacity_flags_steady_and_resting_dimmed_text() {
    let mut facts = base_facts();
    let mut steady = actor("subtitle");
    steady.category = animatix::timeline::ActorCategory::Text;
    steady.is_text = true;
    steady.max_effective_opacity = 0.30;

    let mut resting = actor("footnote");
    resting.category = animatix::timeline::ActorCategory::Text;
    resting.is_text = true;
    resting.max_effective_opacity = 0.25;

    facts.actors = vec![steady, resting];
    facts.frames = vec![
        frame(
            0.0,
            vec![
                actor_frame("subtitle", 0.30, Some(Box2::new(10.0, 10.0, 80.0, 30.0))),
                actor_frame("footnote", 0.0, Some(Box2::new(10.0, 60.0, 80.0, 80.0))),
            ],
        ),
        frame(
            1.0,
            vec![
                actor_frame("subtitle", 0.30, Some(Box2::new(10.0, 10.0, 80.0, 30.0))),
                actor_frame("footnote", 0.25, Some(Box2::new(10.0, 60.0, 80.0, 80.0))),
            ],
        ),
    ];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    let low_issues: Vec<_> =
        run.issues.iter().filter(|issue| issue.rule_id == "text.low-opacity").collect();
    assert_eq!(low_issues.len(), 2, "expected both steady and resting dimmed text to flag");
    for issue in &low_issues {
        assert_eq!(issue.severity, Severity::Info);
        assert!(issue.fix_hint.is_some());
    }
    assert!(
        low_issues
            .iter()
            .any(|issue| issue.actor_display().as_deref() == Some("subtitle"))
    );
    assert!(
        low_issues
            .iter()
            .any(|issue| issue.actor_display().as_deref() == Some("footnote"))
    );
}

#[test]
fn text_low_opacity_ignores_fade_ramps_normal_text_and_shapes() {
    let mut facts = base_facts();
    let mut fade_in = actor("fade_in_label");
    fade_in.category = animatix::timeline::ActorCategory::Text;
    fade_in.is_text = true;
    fade_in.max_effective_opacity = 1.0;

    let mut fade_out = actor("fade_out_label");
    fade_out.category = animatix::timeline::ActorCategory::Text;
    fade_out.is_text = true;
    fade_out.max_effective_opacity = 1.0;

    let mut crisp = actor("crisp_label");
    crisp.category = animatix::timeline::ActorCategory::Text;
    crisp.is_text = true;
    crisp.max_effective_opacity = 0.85;

    let mut dim_box = actor("dim_box");
    dim_box.max_effective_opacity = 0.25;

    facts.actors = vec![fade_in, fade_out, crisp, dim_box];
    facts.frames = vec![
        frame(
            0.0,
            vec![
                actor_frame("fade_in_label", 0.0, Some(Box2::new(10.0, 10.0, 50.0, 25.0))),
                actor_frame("fade_out_label", 1.0, Some(Box2::new(10.0, 30.0, 50.0, 45.0))),
                actor_frame("crisp_label", 0.85, Some(Box2::new(10.0, 50.0, 50.0, 65.0))),
                actor_frame("dim_box", 0.25, Some(Box2::new(60.0, 10.0, 90.0, 40.0))),
            ],
        ),
        frame(
            0.3,
            vec![
                actor_frame("fade_in_label", 0.15, Some(Box2::new(10.0, 10.0, 50.0, 25.0))),
                actor_frame("fade_out_label", 0.35, Some(Box2::new(10.0, 30.0, 50.0, 45.0))),
                actor_frame("crisp_label", 0.85, Some(Box2::new(10.0, 50.0, 50.0, 65.0))),
                actor_frame("dim_box", 0.25, Some(Box2::new(60.0, 10.0, 90.0, 40.0))),
            ],
        ),
        frame(
            0.6,
            vec![
                actor_frame("fade_in_label", 0.35, Some(Box2::new(10.0, 10.0, 50.0, 25.0))),
                actor_frame("fade_out_label", 0.15, Some(Box2::new(10.0, 30.0, 50.0, 45.0))),
                actor_frame("crisp_label", 0.85, Some(Box2::new(10.0, 50.0, 50.0, 65.0))),
                actor_frame("dim_box", 0.25, Some(Box2::new(60.0, 10.0, 90.0, 40.0))),
            ],
        ),
        frame(
            1.0,
            vec![
                actor_frame("fade_in_label", 1.0, Some(Box2::new(10.0, 10.0, 50.0, 25.0))),
                actor_frame("fade_out_label", 0.0, Some(Box2::new(10.0, 30.0, 50.0, 45.0))),
                actor_frame("crisp_label", 0.85, Some(Box2::new(10.0, 50.0, 50.0, 65.0))),
                actor_frame("dim_box", 0.25, Some(Box2::new(60.0, 10.0, 90.0, 40.0))),
            ],
        ),
    ];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    assert!(
        !run.issues.iter().any(|issue| issue.rule_id == "text.low-opacity"),
        "transient fade ramps, crisp text, and non-text shapes must not trigger text.low-opacity: {:?}",
        run.issues
    );
}

#[test]
fn opacity_never_positive_skips_graph_generated_helpers_but_keeps_author_actors() {
    let mut facts = base_facts();
    let mut graph = actor("plot");
    graph.category = animatix::timeline::ActorCategory::Plot;
    graph.is_plot = true;
    graph.max_effective_opacity = 1.0;

    let mut tick_x = actor("plot_tick_x_0");
    tick_x.parent = Some("plot".into());
    tick_x.ancestors = vec!["plot".into()];
    tick_x.in_plot_host = true;
    tick_x.source_line = None;

    let mut grid = actor("plot_grid_0");
    grid.parent = Some("plot".into());
    grid.ancestors = vec!["plot".into()];
    grid.in_plot_host = true;
    grid.source_line = None;

    let mut gen_curve = actor("generated_curve_helper");
    gen_curve.parent = Some("plot".into());
    gen_curve.ancestors = vec!["plot".into()];
    gen_curve.in_plot_host = true;
    gen_curve.source_line = None;

    let ghost = actor("ghost");

    facts.actors = vec![graph, tick_x, grid, gen_curve, ghost];
    facts.frames = vec![frame(
        0.5,
        vec![
            actor_frame("plot", 1.0, Some(Box2::new(10.0, 10.0, 90.0, 90.0))),
            actor_frame("plot_tick_x_0", 0.0, None),
            actor_frame("plot_grid_0", 0.0, None),
            actor_frame("generated_curve_helper", 0.0, None),
            actor_frame("ghost", 0.0, None),
        ],
    )];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    let flagged: Vec<Option<String>> = run
        .issues
        .iter()
        .filter(|issue| issue.rule_id == "actor.opacity-never-positive")
        .map(|issue| issue.actor_display().map(std::borrow::Cow::into_owned))
        .collect();
    assert_eq!(flagged, vec![Some("ghost".to_string())]);
}

#[test]
fn connector_border_clearance_flags_significant_sibling_intrusion() {
    let mut facts = base_facts();
    facts.target.width = 400;
    facts.target.height = 200;

    let mut card = actor("card");
    card.max_effective_opacity = 1.0;

    let mut arrow = actor("link_arrow");
    arrow.is_connector = true;
    arrow.max_effective_opacity = 1.0;

    let mut thin_arrow = actor("thin_arrow");
    thin_arrow.is_connector = true;
    thin_arrow.max_effective_opacity = 1.0;

    facts.actors = vec![card, arrow, thin_arrow];
    facts.frames = vec![frame(
        0.5,
        vec![
            actor_frame("card", 1.0, Some(Box2::new(20.0, 40.0, 120.0, 140.0))),
            actor_frame("link_arrow", 1.0, Some(Box2::new(100.0, 80.0, 240.0, 96.0))),
            actor_frame("thin_arrow", 1.0, Some(Box2::new(105.0, 110.0, 240.0, 110.0))),
        ],
    )];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    let clearance: Vec<_> = run
        .issues
        .iter()
        .filter(|issue| issue.rule_id == "connector.border-clearance")
        .collect();
    assert_eq!(clearance.len(), 2, "expected both intruding arrows to flag: {:?}", clearance);
    for issue in &clearance {
        assert_eq!(issue.severity, Severity::Info);
        assert!(issue.fix_hint.is_some());
        assert!(issue.evidence["intrusion_px"].as_f64().unwrap_or(0.0) > 4.0);
    }
    assert!(
        clearance
            .iter()
            .any(|issue| issue.actor_display().as_deref() == Some("link_arrow, card"))
    );
    assert!(
        clearance
            .iter()
            .any(|issue| issue.actor_display().as_deref() == Some("thin_arrow, card"))
    );
}

#[test]
fn connector_border_clearance_ignores_1px_touch_clear_gap_and_same_stack() {
    let mut facts = base_facts();
    facts.target.width = 400;
    facts.target.height = 200;

    let mut card = actor("card");
    card.max_effective_opacity = 1.0;

    let mut touching = actor("touch_1px");
    touching.is_connector = true;
    touching.max_effective_opacity = 1.0;

    let mut clear = actor("clear_gap");
    clear.is_connector = true;
    clear.max_effective_opacity = 1.0;

    let mut hidden = actor("hidden_arrow");
    hidden.is_connector = true;
    hidden.max_effective_opacity = 0.0;

    let mut stack_card = actor("stack_card");
    stack_card.stack_ancestors = vec!["panel".into()];
    stack_card.max_effective_opacity = 1.0;

    let mut stack_arrow = actor("stack_arrow");
    stack_arrow.is_connector = true;
    stack_arrow.stack_ancestors = vec!["panel".into()];
    stack_arrow.max_effective_opacity = 1.0;

    facts.actors = vec![card, touching, clear, hidden, stack_card, stack_arrow];
    facts.frames = vec![frame(
        0.5,
        vec![
            actor_frame("card", 1.0, Some(Box2::new(20.0, 40.0, 120.0, 140.0))),
            actor_frame("touch_1px", 1.0, Some(Box2::new(119.0, 80.0, 240.0, 96.0))),
            actor_frame("clear_gap", 1.0, Some(Box2::new(128.0, 80.0, 240.0, 96.0))),
            actor_frame("hidden_arrow", 0.0, Some(Box2::new(60.0, 80.0, 200.0, 96.0))),
            actor_frame("stack_card", 1.0, Some(Box2::new(260.0, 40.0, 380.0, 140.0))),
            actor_frame("stack_arrow", 1.0, Some(Box2::new(280.0, 80.0, 360.0, 96.0))),
        ],
    )];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    assert!(
        !run.issues.iter().any(|issue| issue.rule_id == "connector.border-clearance"),
        "1px endpoint touch, clean gap, hidden arrow, and same-stack sibling must not flag: {:?}",
        run.issues
    );
}

#[test]
fn connector_border_clearance_uses_real_segments_and_ignores_backdrop_panels() {
    let mut facts = base_facts();
    facts.target.width = 600;
    facts.target.height = 400;

    let mut stage_panel = actor("stage_panel");
    stage_panel.entity_index = 1;
    stage_panel.max_effective_opacity = 1.0;

    let mut corner_box = actor("corner_box");
    corner_box.entity_index = 2;
    corner_box.max_effective_opacity = 1.0;

    let mut crossed_box = actor("crossed_box");
    crossed_box.entity_index = 3;
    crossed_box.max_effective_opacity = 1.0;

    let mut diag_arrow = actor("diag_arrow");
    diag_arrow.entity_index = 4;
    diag_arrow.is_connector = true;
    diag_arrow.max_effective_opacity = 1.0;

    facts.actors = vec![stage_panel, corner_box, crossed_box, diag_arrow];

    let mut arrow_frame = actor_frame("diag_arrow", 1.0, Some(Box2::new(60.0, 60.0, 360.0, 260.0)));
    // Diagonal line from (60, 60) to (360, 260):
    // - misses `corner_box` at (280..360, 60..120) even though it lies inside the AABB
    // - crosses `crossed_box` at (170..250, 130..190)
    arrow_frame.connector_segments = vec![([60.0, 60.0], [360.0, 260.0])];

    let mut sample = frame(
        0.5,
        vec![
            actor_frame("stage_panel", 1.0, Some(Box2::new(20.0, 20.0, 560.0, 360.0))),
            actor_frame("corner_box", 1.0, Some(Box2::new(280.0, 60.0, 360.0, 120.0))),
            actor_frame("crossed_box", 1.0, Some(Box2::new(170.0, 130.0, 250.0, 190.0))),
            arrow_frame,
        ],
    );
    sample.draw_order = vec![
        ("main".into(), "stage_panel".into()),
        ("main".into(), "corner_box".into()),
        ("main".into(), "crossed_box".into()),
        ("main".into(), "diag_arrow".into()),
    ];
    facts.frames = vec![sample];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    let clearance: Vec<_> = run
        .issues
        .iter()
        .filter(|issue| issue.rule_id == "connector.border-clearance")
        .collect();
    assert_eq!(
        clearance.len(),
        1,
        "only the actually crossed box should trigger clearance: {clearance:?}"
    );
    assert_eq!(clearance[0].evidence["target"], "crossed_box");
}
