use super::*;
use crate::frame_source::Box2;
use crate::review::facts::{
    ActorFact, ActorFrameFact, BuildDiagnosticFact, FrameFact, ReviewFacts, TargetFacts,
};
use crate::review::markers::MarkerSet;
use crate::review::rule_meta::AuditTier;
use crate::review::types::{
    Policy, RenderFacts, RenderSampleFacts, RenderStatus, Severity, TargetKind,
};

fn base_facts() -> ReviewFacts {
    ReviewFacts {
        display_width: None,
        target: TargetFacts {
            camera_shots: Vec::new(),
            kind: TargetKind::SingleScene,
            duration_s: 2.0,
            width: 100,
            height: 100,
            scenes: Vec::new(),
        },
        frames: Vec::new(),
        actors: Vec::new(),
        actions: Vec::new(),
        probe_frames: Vec::new(),
        build_diagnostics: Vec::new(),
        redundant_keyframes: Vec::new(),
        has_modifier_programs: false,
        render: None,
        site_rest: None,
    }
}

fn actor(label: &str) -> ActorFact {
    ActorFact {
        scene: "main".into(),
        label: label.into(),
        source_line: Some(3),
        parent: None,
        ancestors: Vec::new(),
        group_ancestors: Vec::new(),
        stack_ancestors: Vec::new(),
        effect_scope_ancestors: Vec::new(),
        parent_is_stack: false,
        max_effective_opacity: 0.0,
        visual: true,
        is_group_like: false,
        category: animatix::timeline::ActorCategory::Shape,
        is_text: false,
        is_plot: false,
        is_connector: false,
        in_plot_host: false,
        is_effect_scope: false,
        is_callout: false,
        is_legend: false,
        is_non_content: false,
        is_background: false,
        in_stack: false,
        in_space3d: false,
    }
}

fn actor_frame(label: &str, opacity: f32, bounds: Option<Box2>) -> ActorFrameFact {
    ActorFrameFact {
        scene: "main".into(),
        label: label.into(),
        opacity: Some(opacity),
        bounds,
        on_frame_fraction: if bounds.is_some() { 1.0 } else { 0.0 },
        padded_on_frame_fraction: if bounds.is_some() { 1.0 } else { 0.0 },
        draw_items: bounds.map(|_| 1),
        draw_commands: bounds.map(|_| 1),
        path_segments: None,
        text_max_width: None,
        text_overflow: None,
        measured_text_width: None,
        text_at_display: None,
        spatial: None,
        spatial_render: None,
    }
}

fn frame(time_s: f64, actors: Vec<ActorFrameFact>) -> FrameFact {
    FrameFact {
        camera_follow_points: None,
        camera_follow_aim: None,
        time_s,
        scene: "main".into(),
        ink_fraction: None,
        state_digest: None,
        cast: actors.len(),
        actors,
        draw_order: Vec::new(),
    }
}

fn render_sample(time_s: f64, ink_fraction: f32) -> RenderSampleFacts {
    RenderSampleFacts {
        time_s,
        ink_fraction,
        changed_from_prev: None,
        actor_ink: Default::default(),
        transition: None,
        occlusions: Vec::new(),
        missed_reveals: Vec::new(),
    }
}

fn render_facts(status: RenderStatus, samples: Vec<RenderSampleFacts>) -> RenderFacts {
    RenderFacts {
        status,
        reason: "test".into(),
        samples,
        site_rest: None,
        requested_tier: AuditTier::Deep,
        tier: AuditTier::Deep,
        gpu_unavailable: false,
        frames: Vec::new(),
        deep_probes_used: 0,
        deep_probes_budget: crate::review::probe::MAX_VARIANTS,
    }
}

fn test_issue(
    rule_id: &'static str,
    severity: Severity,
    actor: &str,
    message: &str,
    waived_by: Option<&str>,
) -> RuleIssue {
    RuleIssue {
        rule_id,
        severity,
        persistence: crate::review::types::Persistence::Held,
        scene: None,
        time_s: Some(0.0),
        actor: Some(actor.into()),
        source_line: None,
        message: message.into(),
        evidence: serde_json::json!({}),
        fix_hint: None,
        waived_by: waived_by.map(str::to_string),
        suggestion: String::new(),
        baseline_state: None,
    }
}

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
        && issue.actor.as_deref() == Some("ghost")));
    assert!(!run.issues.iter().any(|issue| issue.actor.as_deref() == Some("solid")));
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
    assert!(
        run.issues.iter().any(|issue| issue.rule_id == "build.never-revealed"
            && issue.actor.as_deref() == Some("ghost"))
    );
    assert!(
        !run.issues.iter().any(|issue| issue.rule_id == "actor.never-on-frame"
            && issue.actor.as_deref() == Some("ghost"))
    );
    assert!(run.issues.iter().any(|issue| issue.rule_id == "actor.never-on-frame"
        && issue.actor.as_deref() == Some("offscreen")));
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
    assert!(
        run.issues.iter().any(|issue| issue.rule_id == "build.never-revealed"
            && issue.actor.as_deref() == Some("ghost"))
    );
    assert!(!run.issues.iter().any(|issue| {
        issue.actor.as_deref() == Some("ghost")
            && matches!(issue.rule_id, "actor.opacity-never-positive" | "entrance.not-visible")
    }));
    assert!(run.issues.iter().any(|issue| {
        issue.rule_id == "actor.opacity-never-positive" && issue.actor.as_deref() == Some("title")
    }));
    assert!(run.issues.iter().any(|issue| {
        issue.rule_id == "entrance.not-visible" && issue.actor.as_deref() == Some("title")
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
            && issue.actor.as_deref() == Some("title")
    }));
    assert!(!run.issues.iter().any(|issue| {
        issue.scene.as_deref() == Some("intro")
            && issue.actor.as_deref() == Some("title")
            && matches!(issue.rule_id, "actor.opacity-never-positive" | "entrance.not-visible")
    }));
    for rule_id in ["actor.opacity-never-positive", "entrance.not-visible"] {
        assert!(
            run.issues.iter().any(|issue| {
                issue.rule_id == rule_id
                    && issue.scene.as_deref() == Some("outro")
                    && issue.actor.as_deref() == Some("title")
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
fn render_rules_skip_without_render_facts() {
    let facts = base_facts();
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert_eq!(run.skipped, 8);
    assert_eq!(run.checked, 21);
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
  preset: Emitter, at:(90,70), speed:0, seed:7, lifetime:1, particle_style:"spark"
  static_dot: Emitter, at:(180,70), speed:0, seed:7, lifetime:1, particle_shape:Dot
  animated: Emitter, at:(270,70), speed:0, seed:7, lifetime:1,
    particle_shape:Dot, particle_animation:(p) => p.dim()
  offstage: Emitter, at:(-40,110), speed:250, heading:180, spread:0, motion:"linear",
    seed:7, lifetime:1, particle_style:"dust"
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
        crate::build::try_load_and_build(&path, &Default::default(), &[]).unwrap();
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
        && issue.actor.as_deref() == Some("offstage")
        && issue.time_s == Some(1.2)));

    // The general rule still catches a genuinely empty draw item on a live frame.
    let live = facts.frames[1].actors.iter_mut().find(|f| f.label == "preset").unwrap();
    live.draw_commands = Some(0);
    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Deep);
    assert!(run.issues.iter().any(|issue| issue.rule_id == "actor.draw-missing"
        && issue.actor.as_deref() == Some("preset")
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
    assert_eq!(issue.actor.as_deref(), Some("curve"));
}

fn frame_with_digest(time_s: f64, digest: u64) -> FrameFact {
    let mut frame = frame(
        time_s,
        vec![actor_frame(
            "box",
            1.0,
            Some(Box2::new(0.0, 0.0, 10.0, 10.0)),
        )],
    );
    frame.state_digest = Some(digest);
    frame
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
    assert_eq!(cluster.actor, None);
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
            skipped: 0,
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
            checks_run: 10,
            checks_skipped: 0,
        },
        failed_stage: None,
        pipeline: crate::review::types::PipelineCounters::default(),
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

// Exercise the same CPU-only review as scene-budget-audit. Keep these separate
// from synthetic rule tests so a failing CI test retains the real evidence.
fn explain_figure_audit_report() -> crate::review::report::AuditReport {
    use crate::review::types::{Detail, FailOn, ReviewOptions, SampleSpec};

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let run_dir = tempfile::tempdir().expect("temporary run directory");
    let options = ReviewOptions {
        display_width: None,
        min_text_height: None,
        policy: Policy::Default,
        samples: SampleSpec::Auto,
        max_frames: 24,
        tier: AuditTier::Fast,
        facts_only: false,
        detail: Detail::Full,
        fail_on: FailOn::Error,
        frames_dir: None,
        times: None,
        anchors: 10,
        candidates: false,
        delta: None,
        budget: None,
        update_budget: false,
        storyboard: None,
        run_dir: Some(run_dir.path().to_path_buf()),
        no_run_dir: false,
        verify_frames: None,
    };
    let mut report = crate::review::run_review(
        &root.join("crates/animatix-cli/tests/fixtures/amx/templates/explain-figure.amx"),
        &[],
        &crate::extensions::CliExtensions::default(),
        &options,
        "audit",
        false,
        None,
    )
    .expect("explain-figure must build and complete the CPU audit");
    // The CLI gate uses this exact relative key; an absolute input path would
    // otherwise miss existing budget entries. Never change the process cwd.
    let budget_path = root.join("tools/quality/audit-budget.json");
    let mut budget_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&budget_path).expect("read existing audit budget"),
    )
    .expect("parse existing audit budget");
    budget_json["schema_version"] = serde_json::json!(4);
    budget_json["tier"] = serde_json::json!("fast");
    budget_json.as_object_mut().expect("budget object").remove("render");
    let upgraded = run_dir.path().join("audit-budget.json");
    std::fs::write(&upgraded, budget_json.to_string()).expect("write upgraded budget");
    let budget = crate::review::budget::load(&upgraded).expect("load upgraded audit budget");
    report.budget = Some(
        crate::review::budget::check(
            &budget,
            "crates/animatix-cli/tests/fixtures/amx/templates/explain-figure.amx",
            &report.findings,
            options.policy,
            options.tier,
        )
        .expect("audit budget policy and tier must match the gate"),
    );
    report
}

fn explain_figure_evidence(report: &crate::review::report::AuditReport) -> serde_json::Value {
    let json = report.to_json(crate::review::types::Detail::Full);
    serde_json::json!({
        "summary": json["summary"],
        "budget": json["budget"],
        "findings": json["findings"],
        "note_and_plot_frames": report.frames.iter().map(|frame| {
            serde_json::json!({
                "time_s": frame.time_s,
                "actors": frame.actors.iter()
                    .filter(|actor| actor.label == "note" || actor.label == "plot")
                    .map(|actor| serde_json::json!({
                        "label": actor.label,
                        "opacity": actor.opacity,
                        "on_frame_fraction": actor.on_frame_fraction,
                        "bounds": actor.bounds.map(|b| [b.x0, b.y0, b.x1, b.y1]),
                    })).collect::<Vec<_>>(),
            })
        }).collect::<Vec<_>>(),
    })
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

fn explain_figure_assert_visible_actor_on_frame(label: &str, minimum: f64) {
    let report = explain_figure_audit_report();
    let visible: Vec<_> = report
        .frames
        .iter()
        .filter(|frame| frame.time_s >= 3.0)
        .flat_map(|frame| &frame.actors)
        .filter(|actor| actor.label == label && actor.opacity.unwrap_or(0.0) > 0.01)
        .collect();
    assert!(
        !visible.is_empty(),
        "missing visible {label}: {}",
        explain_figure_evidence(&report)
    );
    assert!(
        visible
            .iter()
            .all(|actor| actor.bounds.is_some() && actor.on_frame_fraction >= minimum),
        "{label} must be at least {minimum} on frame: {}",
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
            finding.rule_id == "actor.clipped" && finding.actor.as_deref() == Some("note")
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
    assert!(low_issues.iter().any(|issue| issue.actor.as_deref() == Some("subtitle")));
    assert!(low_issues.iter().any(|issue| issue.actor.as_deref() == Some("footnote")));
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
    let flagged: Vec<Option<&str>> = run
        .issues
        .iter()
        .filter(|issue| issue.rule_id == "actor.opacity-never-positive")
        .map(|issue| issue.actor.as_deref())
        .collect();
    assert_eq!(flagged, vec![Some("ghost")]);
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
    assert!(clearance.iter().any(|issue| issue.actor.as_deref() == Some("link_arrow, card")));
    assert!(clearance.iter().any(|issue| issue.actor.as_deref() == Some("thin_arrow, card")));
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
            actor_frame("stack_card", 1.0, Some(Box2::new(200.0, 40.0, 320.0, 140.0))),
            actor_frame("stack_arrow", 1.0, Some(Box2::new(220.0, 80.0, 300.0, 96.0))),
        ],
    )];

    let run = evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast);
    assert!(
        !run.issues.iter().any(|issue| issue.rule_id == "connector.border-clearance"),
        "1px endpoint touch, clean gap, hidden arrow, and same-stack sibling must not flag: {:?}",
        run.issues
    );
}
