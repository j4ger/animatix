use super::helpers::*;

#[test]
fn opacity_rule_flags_actors_never_positive() {
    let mut facts = base_facts();
    facts.actors = vec![actor("ghost"), actor("solid")];
    facts.frames = vec![frame(
        0.0,
        vec![
            actor_frame("ghost", 0.0, None),
            actor_frame("solid", 1.0, None),
        ],
    )];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| issue.rule_id == "actor.opacity-never-positive"
        && issue.actor_display().as_deref() == Some("ghost")));
    assert!(!run.issues.iter().any(|issue| issue.actor_display().as_deref() == Some("solid")));
}

#[test]
fn never_on_frame_flags_fully_off_canvas_bounds() {
    let mut facts = base_facts();
    facts.actors = vec![actor("offscreen")];
    let mut offscreen = actor_frame("offscreen", 1.0, Some(Box2::new(200.0, 200.0, 250.0, 250.0)));
    offscreen.on_frame_fraction = 0.0;
    offscreen.padded_on_frame_fraction = 0.0;
    facts.frames = vec![frame(0.0, vec![offscreen])];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| issue.rule_id == "actor.never-on-frame"));
}

#[test]
fn never_revealed_suppresses_never_on_frame_for_the_same_actor() {
    let mut facts = base_facts();
    facts.actors = vec![actor("ghost"), actor("offscreen")];
    facts.build_diagnostics = vec![BuildDiagnosticFact {
        code: "never-revealed".into(),
        severity: Severity::Warning,
        message: "Actor `ghost` is declared before any keyframe".into(),
        scene: Some("main".into()),
        actor: Some("ghost".into()),
        source_line: None,
    }];
    facts.frames = vec![frame(
        0.0,
        vec![
            actor_frame("ghost", 1.0, Some(Box2::new(200.0, 200.0, 250.0, 250.0))),
            actor_frame("offscreen", 1.0, Some(Box2::new(200.0, 200.0, 250.0, 250.0))),
        ],
    )];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| issue.rule_id == "build.never-revealed"
        && issue.actor_display().as_deref() == Some("ghost")));
    assert!(!run.issues.iter().any(|issue| issue.rule_id == "actor.never-on-frame"
        && issue.actor_display().as_deref() == Some("ghost")));
    assert!(run.issues.iter().any(|issue| issue.rule_id == "actor.never-on-frame"
        && issue.actor_display().as_deref() == Some("offscreen")));
}

#[test]
fn clipped_rule_prefers_warning_for_text() {
    let mut facts = base_facts();
    let mut text = actor("caption");
    text.is_text = true;
    facts.actors = vec![text];
    let mut frame_actor = actor_frame("caption", 1.0, Some(Box2::new(-10.0, 10.0, 50.0, 50.0)));
    frame_actor.on_frame_fraction = 0.8;
    facts.frames = vec![
        frame(0.0, vec![frame_actor.clone()]),
        frame(1.0, vec![frame_actor]),
    ];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    let issue = run
        .issues
        .iter()
        .find(|issue| issue.rule_id == "actor.clipped")
        .expect("clipped issue");
    assert_eq!(issue.severity, Severity::Warning);
    let fix = issue.fix_hint.as_ref().expect("clipped fix");
    assert_eq!(fix.kind, "reposition");
    assert!(fix.snippet.as_deref().is_some_and(|snippet| snippet.contains("left +10px")));
}

#[test]
fn overlap_rule_skips_ancestor_and_same_stack_pairs() {
    let mut facts = base_facts();
    let mut parent = actor("card");
    parent.visual = false;
    let mut child = actor("label");
    child.ancestors = vec!["card".into()];
    let mut sibling = actor("badge");
    sibling.parent = Some("card".into());
    sibling.parent_is_stack = true;
    child.parent = Some("card".into());
    facts.actors = vec![parent, child, sibling];
    facts.frames = vec![frame(
        0.0,
        vec![
            actor_frame("label", 1.0, Some(Box2::new(0.0, 0.0, 50.0, 50.0))),
            actor_frame("badge", 1.0, Some(Box2::new(10.0, 10.0, 40.0, 40.0))),
        ],
    )];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(!run.issues.iter().any(|issue| issue.rule_id == "overlap.undeclared"));
    assert!(!run.issues.iter().any(|issue| issue.rule_id == "overlap.cluster"));
    assert!(run.issues.iter().any(|issue| issue.rule_id == "overlap.explained"));
}

#[test]
fn overlap_rule_omits_decoration_layer_from_explained() {
    let mut facts = base_facts();
    let mut bg = actor("atmo_orb");
    bg.is_background = true;
    let content = actor("headline");
    facts.actors = vec![bg, content];
    facts.frames = vec![frame(
        0.0,
        vec![
            actor_frame("atmo_orb", 1.0, Some(Box2::new(0.0, 0.0, 640.0, 360.0))),
            actor_frame("headline", 1.0, Some(Box2::new(100.0, 100.0, 300.0, 140.0))),
        ],
    )];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(!run.issues.iter().any(|issue| issue.rule_id == "overlap.undeclared"));
    assert!(!run.issues.iter().any(|issue| issue.rule_id == "overlap.explained"));
}

#[test]
fn overlap_rule_flags_independent_content() {
    let mut facts = base_facts();
    facts.actors = vec![actor("a"), actor("b")];
    facts.frames = vec![
        frame(
            0.0,
            vec![
                actor_frame("a", 1.0, Some(Box2::new(0.0, 0.0, 50.0, 50.0))),
                actor_frame("b", 1.0, Some(Box2::new(10.0, 10.0, 40.0, 40.0))),
            ],
        ),
        frame(
            1.0,
            vec![
                actor_frame("a", 1.0, Some(Box2::new(0.0, 0.0, 50.0, 50.0))),
                actor_frame("b", 1.0, Some(Box2::new(10.0, 10.0, 40.0, 40.0))),
            ],
        ),
    ];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    let issue = run
        .issues
        .iter()
        .find(|issue| issue.rule_id == "overlap.undeclared")
        .expect("overlap issue");
    let fix = issue.fix_hint.as_ref().expect("overlap fix");
    assert_eq!(fix.kind, "separate_or_waive");
    assert_eq!(fix.marker.as_deref(), Some("// layout: allow-overlap - <reason>"));
}

#[test]
fn overlap_rule_classifies_enclosing_lower_z_panel_as_backdrop_panel() {
    let mut facts = base_facts();
    facts.target.width = 800;
    facts.target.height = 500;

    let mut panel = actor("card_panel");
    panel.entity_index = 1;
    let mut chip = actor("badge_chip");
    chip.entity_index = 2;
    facts.actors = vec![panel, chip];

    let mut sample = frame(
        0.5,
        vec![
            actor_frame("card_panel", 1.0, Some(Box2::new(40.0, 40.0, 440.0, 300.0))),
            actor_frame("badge_chip", 1.0, Some(Box2::new(80.0, 80.0, 200.0, 130.0))),
        ],
    );
    sample.draw_order = vec![
        ("main".into(), "card_panel".into()),
        ("main".into(), "badge_chip".into()),
    ];
    facts.frames = vec![sample];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(
        !run.issues.iter().any(|issue| issue.rule_id == "overlap.undeclared"),
        "enclosing lower-z panel should not flag overlap.undeclared: {:?}",
        run.issues
    );
    let explained = run
        .issues
        .iter()
        .find(|issue| issue.rule_id == "overlap.explained")
        .expect("enclosing panel overlap should be classified as overlap.explained");
    assert_eq!(explained.evidence["relation"], "backdrop_panel");
}

#[test]
fn text_overflow_rule_uses_max_width_and_overflow_mode() {
    let mut facts = base_facts();
    let mut text = actor("title");
    text.is_text = true;
    facts.actors = vec![text];
    let mut frame_actor = actor_frame("title", 1.0, Some(Box2::new(0.0, 0.0, 200.0, 20.0)));
    frame_actor.text_max_width = Some(100.0);
    frame_actor.text_overflow = Some("visible".into());
    frame_actor.measured_text_width = Some(200.0);
    facts.frames = vec![
        frame(0.0, vec![frame_actor.clone()]),
        frame(1.0, vec![frame_actor]),
    ];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    let issue = run
        .issues
        .iter()
        .find(|issue| issue.rule_id == "text.overflow")
        .expect("text overflow");
    assert_eq!(issue.severity, Severity::Warning);
    let fix = issue.fix_hint.as_ref().expect("overflow fix");
    assert_eq!(fix.kind, "resize_or_wrap");
    let snippet = fix.snippet.as_deref().expect("overflow snippet");
    for expected in [
        "text box",
        "200.0x20.0px",
        "text_max_width",
        "font_size",
        "container",
    ] {
        assert!(snippet.contains(expected), "snippet missing `{expected}`: {snippet}");
    }
    assert_eq!(issue.evidence["text_box_width_px"], 200.0);
    assert_eq!(issue.evidence["text_box_height_px"], 20.0);
    assert_eq!(issue.evidence["text_max_width"], 100.0);
    assert_eq!(issue.evidence["overflow_px"], 100.0);
    assert!(issue.suggestion.contains("font_size"));
}

#[test]
fn text_overflow_within_a_non_visible_overflow_mode_is_info() {
    let mut facts = base_facts();
    let mut text = actor("title");
    text.is_text = true;
    facts.actors = vec![text];
    let mut frame_actor = actor_frame("title", 1.0, Some(Box2::new(0.0, 0.0, 200.0, 20.0)));
    frame_actor.text_max_width = Some(100.0);
    frame_actor.text_overflow = Some("clip".into());
    frame_actor.measured_text_width = Some(200.0);
    facts.frames = vec![frame(1.0, vec![frame_actor])];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    let issue = run
        .issues
        .iter()
        .find(|issue| issue.rule_id == "text.overflow")
        .expect("text overflow");
    assert_eq!(issue.severity, Severity::Info);
    assert_eq!(issue.evidence["overflow"], "clip");
}

#[test]
fn entrance_rule_flags_actor_not_visible_after_action() {
    let mut facts = base_facts();
    facts.actors = vec![actor("title")];
    facts.actions = vec![crate::review::facts::ActionFact {
        scene: "main".into(),
        verb: "fade-in".into(),
        targets: vec!["title".into()],
        start_s: 0.0,
        duration_s: 1.0,
        category: animatix::timeline::ActionCategory::Entrance,
    }];
    facts.frames = vec![
        frame(0.0, vec![actor_frame("title", 0.0, None)]),
        frame(1.05, vec![actor_frame("title", 0.0, None)]),
    ];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    let issue = run
        .issues
        .iter()
        .find(|issue| issue.rule_id == "entrance.not-visible")
        .expect("entrance issue");
    assert_eq!(issue.fix_hint.as_ref().expect("entrance fix").kind, "adjust_timing");
}

#[test]
fn never_revealed_rule_maps_build_diagnostic() {
    let mut facts = base_facts();
    facts.build_diagnostics = vec![BuildDiagnosticFact {
        code: "never-revealed".into(),
        severity: Severity::Warning,
        message: "Actor `ghost` is declared before any keyframe".into(),
        scene: Some("main".into()),
        actor: Some("ghost".into()),
        source_line: None,
    }];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    let issue = run
        .issues
        .iter()
        .find(|issue| issue.rule_id == "build.never-revealed")
        .expect("never-revealed issue");
    let fix = issue.fix_hint.as_ref().expect("reveal fix");
    assert_eq!(fix.kind, "add_reveal");
    assert_eq!(fix.target.as_deref(), Some("ghost"));
}

#[test]
fn never_revealed_suppresses_same_actor_visibility_noise() {
    let mut facts = base_facts();
    facts.actors = vec![actor("ghost"), actor("title")];
    facts.build_diagnostics = vec![BuildDiagnosticFact {
        code: "never-revealed".into(),
        severity: Severity::Warning,
        message: "Actor `ghost` is declared before any keyframe".into(),
        scene: Some("main".into()),
        actor: Some("ghost".into()),
        source_line: None,
    }];
    let entrance = |target: &str| crate::review::facts::ActionFact {
        scene: "main".into(),
        verb: "fade-in".into(),
        targets: vec![target.into()],
        start_s: 0.0,
        duration_s: 1.0,
        category: animatix::timeline::ActionCategory::Entrance,
    };
    facts.actions = vec![entrance("ghost"), entrance("title")];
    facts.frames = vec![
        frame(
            0.0,
            vec![
                actor_frame("ghost", 0.0, None),
                actor_frame("title", 0.0, None),
            ],
        ),
        frame(
            1.05,
            vec![
                actor_frame("ghost", 0.0, None),
                actor_frame("title", 0.0, None),
            ],
        ),
    ];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| issue.rule_id == "build.never-revealed"
        && issue.actor_display().as_deref() == Some("ghost")));
    assert!(!run.issues.iter().any(|issue| {
        issue.actor_display().as_deref() == Some("ghost")
            && matches!(issue.rule_id, "actor.opacity-never-positive" | "entrance.not-visible")
    }));
    assert!(run.issues.iter().any(|issue| {
        issue.rule_id == "actor.opacity-never-positive"
            && issue.actor_display().as_deref() == Some("title")
    }));
    assert!(run.issues.iter().any(|issue| {
        issue.rule_id == "entrance.not-visible" && issue.actor_display().as_deref() == Some("title")
    }));
}

#[test]
fn never_revealed_does_not_suppress_a_same_label_in_another_scene() {
    let mut facts = base_facts();
    let mut intro = actor("title");
    intro.scene = "intro".into();
    let mut outro = actor("title");
    outro.scene = "outro".into();
    facts.actors = vec![intro, outro];
    facts.build_diagnostics = vec![BuildDiagnosticFact {
        code: "never-revealed".into(),
        severity: Severity::Warning,
        message: "Actor `title` is declared before any keyframe".into(),
        scene: Some("intro".into()),
        actor: Some("title".into()),
        source_line: None,
    }];
    let entrance = |scene: &str| crate::review::facts::ActionFact {
        scene: scene.into(),
        verb: "fade-in".into(),
        targets: vec!["title".into()],
        start_s: 0.0,
        duration_s: 1.0,
        category: animatix::timeline::ActionCategory::Entrance,
    };
    facts.actions = vec![entrance("intro"), entrance("outro")];
    let mut intro_frames: Vec<FrameFact> = [0.0, 1.05]
        .into_iter()
        .map(|time_s| {
            let mut actor_frame = actor_frame("title", 0.0, None);
            actor_frame.scene = "intro".into();
            frame(time_s, vec![actor_frame])
        })
        .collect();
    for frame in &mut intro_frames {
        frame.scene = "intro".into();
    }
    let mut outro_frames: Vec<FrameFact> = [0.0, 1.05]
        .into_iter()
        .map(|time_s| {
            let mut actor_frame = actor_frame("title", 0.0, None);
            actor_frame.scene = "outro".into();
            frame(time_s, vec![actor_frame])
        })
        .collect();
    for frame in &mut outro_frames {
        frame.scene = "outro".into();
    }
    facts.frames = intro_frames.into_iter().chain(outro_frames).collect();

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| {
        issue.rule_id == "build.never-revealed"
            && issue.scene.as_deref() == Some("intro")
            && issue.actor_display().as_deref() == Some("title")
    }));
    assert!(!run.issues.iter().any(|issue| {
        issue.scene.as_deref() == Some("intro")
            && issue.actor_display().as_deref() == Some("title")
            && matches!(issue.rule_id, "actor.opacity-never-positive" | "entrance.not-visible")
    }));
    for rule_id in ["actor.opacity-never-positive", "entrance.not-visible"] {
        assert!(
            run.issues.iter().any(|issue| {
                issue.rule_id == rule_id
                    && issue.scene.as_deref() == Some("outro")
                    && issue.actor_display().as_deref() == Some("title")
            }),
            "outro `title` must keep {rule_id}: {:?}",
            run.issues
        );
    }
}

#[test]
fn draw_missing_suppresses_ink_missing_for_same_actor() {
    let mut facts = base_facts();
    facts.actors = vec![actor("box")];
    let mut box_frame = actor_frame("box", 1.0, Some(Box2::new(0.0, 0.0, 50.0, 50.0)));
    box_frame.draw_commands = Some(0);
    facts.frames = vec![frame(0.0, vec![box_frame])];
    facts.render = Some(render_facts(RenderStatus::Rendered, vec![render_sample(0.0, 0.01)]));

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| issue.rule_id == "actor.draw-missing"));
    assert!(!run.issues.iter().any(|issue| issue.rule_id == "actor.ink-missing"));
}

#[test]
fn blank_frame_suppresses_actor_ink_missing() {
    let mut facts = base_facts();
    facts.actors = vec![actor("box")];
    let mut box_frame = actor_frame("box", 1.0, Some(Box2::new(0.0, 0.0, 50.0, 50.0)));
    box_frame.draw_commands = None;
    facts.frames = vec![frame(0.0, vec![box_frame])];
    facts.render = Some(render_facts(RenderStatus::Rendered, vec![render_sample(0.0, 0.0)]));

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| issue.rule_id == "frame.blank"));
    assert!(!run.issues.iter().any(|issue| issue.rule_id == "actor.ink-missing"));
}

#[test]
fn occluded_by_backdrop_rule_maps_build_diagnostic() {
    let mut facts = base_facts();
    facts.actors = vec![actor("card"), actor("bg")];
    facts.build_diagnostics = vec![BuildDiagnosticFact {
        code: "occluded-by-backdrop".into(),
        severity: Severity::Warning,
        message: "Full-canvas opaque backdrop `bg` is ordered after `card`".into(),
        scene: Some("main".into()),
        actor: Some("bg".into()),
        source_line: Some(8),
    }];
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    let issue = run
        .issues
        .iter()
        .find(|issue| issue.rule_id == "build.occluded-by-backdrop")
        .expect("build.occluded-by-backdrop finding");
    assert_eq!(issue.severity, Severity::Warning);
    assert_eq!(issue.actor_display().as_deref(), Some("bg"));
    assert_eq!(issue.source_line, Some(8));
}
