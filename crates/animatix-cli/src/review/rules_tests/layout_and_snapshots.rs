use super::helpers::*;

#[test]
fn render_rules_skip_without_render_facts() {
    let facts = base_facts();
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert_eq!(run.skipped, 8);
    assert_eq!(run.checked, 28);
    assert_eq!(
        run.skipped_rules,
        vec![
            "text.small-at-display",
            "frame.blank",
            "beat.static",
            "transition.endpoint",
            "actor.ink-missing",
            "actor.reveal-missing",
            "text.occluded",
            "text.occluded-full",
        ]
    );
    assert!(run.issues.iter().all(|issue| !issue.rule_id.starts_with("frame.")));
}

#[test]
fn frame_blank_rule_uses_render_ink() {
    let mut facts = base_facts();
    facts.render = Some(render_facts(RenderStatus::Rendered, vec![render_sample(1.0, 0.0)]));
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    let issue = run
        .issues
        .iter()
        .find(|issue| issue.rule_id == "frame.blank")
        .expect("frame blank issue");
    assert_eq!(issue.fix_hint.as_ref().expect("blank fix").kind, "check_visibility");
}

#[test]
fn text_occluded_rule_emits_reposition_hint() {
    let mut facts = base_facts();
    let mut text = actor("caption");
    text.is_text = true;
    facts.actors = vec![text];
    facts.frames = vec![frame(
        0.0,
        vec![actor_frame(
            "caption",
            1.0,
            Some(Box2::new(0.0, 0.0, 80.0, 20.0)),
        )],
    )];
    let mut sample = render_sample(0.0, 0.01);
    sample.occlusions.push(crate::review::probe::OcclusionFact {
        scene: "main".into(),
        label: "caption".into(),
        occluder: Some("card".into()),
        probe_coverage: 0.6,
        probed_points: 100,
        covered_points: 60,
    });
    facts.render = Some(render_facts(RenderStatus::Rendered, vec![sample]));

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    let issue = run
        .issues
        .iter()
        .find(|issue| issue.rule_id == "text.occluded")
        .expect("occlusion issue");
    let fix = issue.fix_hint.as_ref().expect("occlusion fix");
    assert_eq!(fix.kind, "reposition_or_zorder");
    assert!(fix.snippet.as_deref().is_some_and(|snippet| snippet.contains("card")));
}

#[test]
fn verify_draw_missing_flags_empty_commands() {
    let mut facts = base_facts();
    facts.actors = vec![actor("box")];
    let mut box_frame = actor_frame("box", 1.0, Some(Box2::new(0.0, 0.0, 50.0, 50.0)));
    box_frame.draw_items = Some(1);
    box_frame.draw_commands = Some(0);
    facts.frames = vec![frame(0.0, vec![box_frame])];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| issue.rule_id == "actor.draw-missing"));
}

#[test]
fn audit_distinguishes_idle_emitters_from_missing_draws() {
    let source = r#"
config {canvas_size:(360,200),duration:3}
pub component Dot() {
  pub fn dim() {
    return #{
      self.dot.opacity = 0.4 [1s, ease:linear]
    }
  }
  dot: Ellipse, size:(12,12), color:hex_color("ff7020")
}
#0s
  scene.background_color = hex_color("102030")
  base: Rect, at:(180,160), size:(280,12), color:hex_color("46627a")
  preset: Emitter, at:(90,70), speed:0, seed:7, lifetime:1s, particle_style:spark
  static_dot: Emitter, at:(180,70), speed:0, seed:7, lifetime:1s, particle_shape:Dot
  animated: Emitter, at:(270,70), speed:0, seed:7, lifetime:1s,
    particle_shape:Dot, particle_animation:(p) => p.dim()
  offstage: Emitter, at:(-40,110), speed:250, heading:180, spread:0, motion:linear,
    seed:7, lifetime:1s, particle_style:dust
#1s
  burst(target:preset,count:1,track:"verify")
  burst(target:static_dot,count:1,track:"verify")
  burst(target:animated,count:1,track:"verify")
  burst(target:offstage,count:1,track:"verify")
#3s
"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("delayed.amx");
    std::fs::write(&path, source).unwrap();
    let (target, diagnostics) =
        crate::build::try_load_and_build(&path, &crate::build::BuildOverrides::default()).unwrap();
    assert!(!diagnostics.iter().any(|d| d.is_error()), "{diagnostics:?}");
    let mut facts = crate::review::facts::collect_facts(
        &target,
        animatix::timeline::SceneDimensions {
            width: 360,
            height: 200,
        },
        vec![0.9, 1.2, 2.0, 2.2],
        &diagnostics,
        None,
    )
    .unwrap();
    for label in ["preset", "static_dot", "animated"] {
        let fact_at =
            |index: usize| facts.actor_frame(&facts.frames[index], "main", label).unwrap();
        for index in [0, 2, 3] {
            assert!(fact_at(index).bounds.is_none(), "{label} frame {index}");
            assert_eq!(fact_at(index).draw_commands, None, "{label} frame {index}");
        }
        assert!(fact_at(1).bounds.is_some(), "{label}");
        assert!(fact_at(1).draw_commands.unwrap() > 0, "{label}");
    }
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(
        !run.issues
            .iter()
            .any(|issue| { matches!(issue.rule_id, "actor.draw-missing" | "actor.clipped") }),
        "{:?}",
        run.issues
    );

    assert!(run.issues.iter().any(|issue| issue.rule_id == "actor.never-on-frame"
        && issue.actor_display().as_deref() == Some("offstage")
        && issue.time_s == Some(1.2)));

    // The general rule still catches a genuinely empty draw item on a live frame.
    let live = facts.frames[1].actors.iter_mut().find(|f| f.label == "preset").unwrap();
    live.draw_commands = Some(0);
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| issue.rule_id == "actor.draw-missing"
        && issue.actor_display().as_deref() == Some("preset")
        && issue.time_s == Some(1.2)));
}

#[test]
fn plot_empty_path_is_a_candidate_between_drawn_samples() {
    let source = r#"
config { duration: 3 }
#0s
g: Graph, at: (50, 50), size: (100, 100), y_domain: (-1, 1) {
  curve: PlotCurve, func: (x) => if t >= 1 && t < 2 { 25 } else { 0 }
}
"#;
    let (statements, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = animatix::composition::BuildTarget::build_with_options(
        &statements.unwrap(),
        &Default::default(),
        None,
        Default::default(),
    );
    let dimensions = animatix::timeline::SceneDimensions {
        width: 100,
        height: 100,
    };
    let facts = crate::review::facts::collect_facts(
        &report.output,
        dimensions,
        vec![0.0, 1.5, 2.5],
        &report.diagnostics,
        None,
    )
    .unwrap();
    let samples: Vec<_> = facts
        .frames
        .iter()
        .map(|f| facts.actor_frame(f, "main", "curve").unwrap())
        .collect();
    assert_eq!(samples[1].draw_commands, Some(1));
    assert_eq!(samples[1].path_segments, Some(0));
    assert!(samples[0].path_segments.unwrap() > 0 && samples[2].path_segments.unwrap() > 0);

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    let issue = run.issues.iter().find(|issue| issue.rule_id == "plot.empty-path").unwrap();
    assert_eq!(issue.severity, Severity::Info);
    assert_eq!(issue.time_s, Some(1.5));
    assert_eq!(issue.actor_display().as_deref(), Some("curve"));
}

#[test]
fn beat_static_structural_merges_a_plateau_into_one_finding() {
    let mut facts = base_facts();
    facts.frames = vec![
        frame_with_digest(0.0, 1),
        frame_with_digest(0.4, 2),
        frame_with_digest(0.7, 2),
        frame_with_digest(1.0, 2),
        frame_with_digest(1.3, 3),
    ];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    let findings: Vec<_> = run
        .issues
        .iter()
        .filter(|issue| issue.rule_id == "beat.static-structural")
        .collect();
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].time_s, Some(1.0));
    assert_eq!(findings[0].evidence["from_s"], 0.4);
    assert_eq!(findings[0].evidence["to_s"], 1.0);
}

#[test]
fn beat_static_structural_skips_a_resting_hold() {
    let mut facts = base_facts();
    facts.frames = vec![
        frame_with_digest(0.0, 1),
        frame_with_digest(0.4, 2),
        frame_with_digest(0.7, 2),
        frame_with_digest(1.0, 2),
    ];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(
        !run.issues.iter().any(|issue| issue.rule_id == "beat.static-structural"),
        "{:?}",
        run.issues
    );
}

#[test]
fn verify_ink_missing_flags_positive_opacity_without_ink() {
    let mut facts = base_facts();
    facts.actors = vec![actor("box")];
    let mut box_frame = actor_frame("box", 1.0, Some(Box2::new(0.0, 0.0, 50.0, 50.0)));
    // No draw telemetry: only pixel ink can decide this actor paints nothing.
    // A zero draw-command count is a distinct root cause handled by
    // `actor.draw-missing`, which suppresses ink-missing for the same actor.
    box_frame.draw_commands = None;
    facts.frames = vec![frame(0.0, vec![box_frame])];
    facts.render = Some(render_facts(RenderStatus::Rendered, vec![render_sample(0.0, 0.01)]));
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| issue.rule_id == "actor.ink-missing"));
}

#[test]
fn site_rest_rule_ports_the_035_plateau() {
    let mut facts = base_facts();
    facts.render = Some(RenderFacts {
        status: RenderStatus::Rendered,
        reason: "test".into(),
        samples: vec![],
        site_rest: Some(crate::review::types::SiteRestFacts {
            held_time_s: 2.0,
            held_ink_fraction: 0.01,
            peak_ink_fraction: 0.10,
            peak_time_s: 1.0,
        }),
        requested_tier: AuditTier::Deep,
        tier: AuditTier::Deep,
        gpu_unavailable: false,
        frames: Vec::new(),
        deep_probes_used: 0,
        deep_probes_budget: crate::review::probe::MAX_VARIANTS,
    });
    facts.site_rest = facts.render.as_ref().and_then(|render| render.site_rest.clone());
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Site, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| issue.rule_id == "rest.cast-erased"));
}

#[test]
fn test_render_not_rendered_zero_output() {
    for status in [RenderStatus::Skipped, RenderStatus::Failed] {
        let mut facts = base_facts();
        facts.actors = vec![actor("box")];
        let box_frame = actor_frame("box", 1.0, Some(Box2::new(0.0, 0.0, 50.0, 50.0)));
        facts.frames = vec![frame(0.0, vec![box_frame])];
        facts.render = Some(render_facts(status, vec![render_sample(0.0, 0.0)]));
        let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
        let render_rule_ids = [
            "frame.blank",
            "beat.static",
            "transition.endpoint",
            "text.occluded",
            "text.occluded-full",
            "actor.ink-missing",
            "actor.reveal-missing",
        ];
        for id in render_rule_ids {
            assert!(
                !run.issues.iter().any(|issue| issue.rule_id == id),
                "expected no issue for {id} when render status is {status:?}"
            );
        }
    }
}

#[test]
fn test_overlap_aggregation_cap_24_and_cluster_warning_in_generated_policy() {
    let mut facts = base_facts();
    let mut actors = Vec::new();
    let mut actor_frames = Vec::new();
    for i in 0..10 {
        let name = format!("act_{i}");
        let mut a = actor(&name);
        a.source_line = Some(10 + i);
        actors.push(a);
        actor_frames.push(actor_frame(
            &name,
            1.0,
            Some(Box2::new(0.0, 0.0, 50.0 + i as f64, 50.0 + i as f64)),
        ));
    }
    facts.actors = actors;
    facts.frames = vec![frame(0.5, actor_frames)];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);

    let undeclared: Vec<_> =
        run.issues.iter().filter(|i| i.rule_id == "overlap.undeclared").collect();
    assert_eq!(undeclared.len(), 24);
    for u in &undeclared {
        assert_eq!(u.severity, Severity::Info);
    }

    let clusters: Vec<_> = run.issues.iter().filter(|i| i.rule_id == "overlap.cluster").collect();
    assert_eq!(clusters.len(), 1);
    let cluster = clusters[0];
    assert_eq!(cluster.severity, Severity::Info);
    assert!(cluster.actors.is_empty());
    assert_eq!(cluster.evidence["pair_count"], 45);
    assert_eq!(cluster.evidence["kept"], 24);
    assert_eq!(cluster.evidence["relation"], "independent");
    assert_eq!(
        cluster.evidence["sample_pairs"].as_array().expect("sample_pairs array").len(),
        5
    );
}

#[test]
fn test_generated_batch_relation() {
    let mut comp_child = actor("comp.child");
    comp_child.source_line = Some(10);
    let mut plain_box = actor("box");
    plain_box.source_line = Some(20);
    let dummy_frame = frame(0.0, vec![]);

    assert_eq!(
        structural::overlap_relation(&comp_child, &plain_box, &dummy_frame),
        "generated_batch"
    );
    assert_eq!(
        structural::overlap_relation(&plain_box, &comp_child, &dummy_frame),
        "generated_batch"
    );

    let mut none_a = actor("spark_0");
    none_a.source_line = None;
    let mut none_b = actor("spark_1");
    none_b.source_line = None;
    assert_eq!(structural::overlap_relation(&none_a, &none_b, &dummy_frame), "generated_batch");

    let mut plain_a = actor("box_a");
    plain_a.source_line = Some(1);
    let mut plain_b = actor("box_b");
    plain_b.source_line = Some(2);
    assert_eq!(structural::overlap_relation(&plain_a, &plain_b, &dummy_frame), "independent");

    let mut stack_actor = actor("stack_item");
    stack_actor.in_stack = true;
    let mut background_actor = actor("bg");
    background_actor.is_background = true;
    assert_eq!(
        structural::overlap_relation(&stack_actor, &background_actor, &dummy_frame),
        "stack_layer"
    );

    let content_actor = actor("content");
    let mut decoration_actor = actor("decoration");
    decoration_actor.is_non_content = true;
    assert_eq!(
        structural::overlap_relation(&content_actor, &decoration_actor, &dummy_frame),
        "decoration_layer"
    );
}

#[test]
fn entrance_orphan_text_flags_visible_text_over_delayed_card_and_skips_stage_backdrop() {
    let mut facts = base_facts();
    facts.target.width = 1280;
    facts.target.height = 720;
    let card = actor("card");
    let mut label = actor("card_title");
    label.is_text = true;
    let stage = actor("stage_bg");
    let mut hero = actor("hero");
    hero.is_text = true;
    facts.actors = vec![card, label, stage, hero];
    facts.actions = vec![crate::review::facts::ActionFact {
        scene: "main".to_string(),
        verb: "fade_in".to_string(),
        targets: vec!["card".to_string(), "stage_bg".to_string()],
        start_s: 0.5,
        duration_s: 0.4,
        category: animatix::timeline::ActionCategory::Entrance,
    }];
    let mut f0 = frame(
        0.0,
        vec![
            actor_frame("card", 0.0, Some(Box2::new(100.0, 100.0, 420.0, 260.0))),
            actor_frame("card_title", 1.0, Some(Box2::new(130.0, 130.0, 320.0, 170.0))),
            actor_frame("stage_bg", 0.0, Some(Box2::new(0.0, 0.0, 1280.0, 720.0))),
            actor_frame("hero", 1.0, Some(Box2::new(500.0, 500.0, 700.0, 540.0))),
        ],
    );
    f0.draw_order = vec![
        ("main".to_string(), "stage_bg".to_string()),
        ("main".to_string(), "card".to_string()),
        ("main".to_string(), "card_title".to_string()),
        ("main".to_string(), "hero".to_string()),
    ];
    let mut f1 = frame(
        1.0,
        vec![
            actor_frame("card", 1.0, Some(Box2::new(100.0, 100.0, 420.0, 260.0))),
            actor_frame("card_title", 1.0, Some(Box2::new(130.0, 130.0, 320.0, 170.0))),
            actor_frame("stage_bg", 1.0, Some(Box2::new(0.0, 0.0, 1280.0, 720.0))),
            actor_frame("hero", 1.0, Some(Box2::new(500.0, 500.0, 700.0, 540.0))),
        ],
    );
    f1.draw_order = f0.draw_order.clone();
    facts.frames = vec![f0, f1];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    let orphans: Vec<_> =
        run.issues.iter().filter(|i| i.rule_id == "entrance.orphan-text").collect();
    assert_eq!(orphans.len(), 1, "expected only card_title orphan, got: {orphans:?}");
    assert_eq!(orphans[0].actor_display().as_deref(), Some("card_title"));
    assert_eq!(orphans[0].severity, Severity::Info);
}

#[test]
fn text_small_at_display_flags_small_text_as_info_at_default_width() {
    let mut facts = base_facts();
    facts.display_width = Some(960);
    let mut micro = actor("micro_badge");
    micro.is_text = true;
    let mut small = actor("eyebrow");
    small.is_text = true;
    facts.actors = vec![micro, small];

    let mut af_micro = actor_frame("micro_badge", 1.0, Some(Box2::new(10.0, 10.0, 60.0, 16.0)));
    af_micro.text_at_display = Some(crate::review::facts::DisplayTextFact {
        width_px: 960,
        bounds_height_px: 5.2,
        text_bounds: Box2::new(10.0, 10.0, 60.0, 16.0),
        role: None,
    });
    let mut af_small = actor_frame("eyebrow", 1.0, Some(Box2::new(10.0, 40.0, 120.0, 50.0)));
    af_small.text_at_display = Some(crate::review::facts::DisplayTextFact {
        width_px: 960,
        bounds_height_px: 7.2,
        text_bounds: Box2::new(10.0, 40.0, 120.0, 50.0),
        role: None,
    });
    facts.frames = vec![frame(0.0, vec![af_micro, af_small])];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    let micro_issue = run
        .issues
        .iter()
        .find(|i| {
            i.rule_id == "text.small-at-display"
                && i.actor_display().as_deref() == Some("micro_badge")
        })
        .expect("micro_badge issue");
    let small_issue = run
        .issues
        .iter()
        .find(|i| {
            i.rule_id == "text.small-at-display" && i.actor_display().as_deref() == Some("eyebrow")
        })
        .expect("eyebrow issue");
    assert_eq!(micro_issue.severity, Severity::Info);
    assert_eq!(small_issue.severity, Severity::Info);
}
