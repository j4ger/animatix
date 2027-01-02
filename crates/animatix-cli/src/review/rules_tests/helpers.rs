#![allow(unused_imports, dead_code)]

pub(super) use super::super::*;
pub(super) use crate::frame_source::Box2;
pub(super) use crate::review::facts::{
    ActorFact, ActorFrameFact, BuildDiagnosticFact, FrameFact, ReviewFacts, TargetFacts,
};
pub(super) use crate::review::markers::MarkerSet;
pub(super) use crate::review::rule_meta::AuditTier;
pub(super) use crate::review::types::{
    Policy, RenderFacts, RenderSampleFacts, RenderStatus, Severity, TargetKind,
};

pub(super) fn base_facts() -> ReviewFacts {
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
        sampling_caps: crate::review::types::SamplingCaps::default(),
    }
}

pub(super) fn actor(label: &str) -> ActorFact {
    ActorFact {
        is_loop_instance: false,
        is_synthesized: false,
        scene: "main".into(),
        label: label.into(),
        actor_id: format!("main:{label}"),
        entity_index: 0,
        actor_type: "Rect".into(),
        shared_id: None,
        generated_by: None,
        source_line: Some(3),
        parent: None,
        ancestors: Vec::new(),
        ancestor_types: Vec::new(),
        group_ancestors: Vec::new(),
        stack_ancestors: Vec::new(),
        effect_scope_ancestors: Vec::new(),
        parent_is_stack: false,
        max_effective_opacity: 0.0,
        visual: true,
        is_group_like: false,
        category: animatix::timeline::ActorCategory::Shape,
        is_text: false,
        is_plain_text: false,
        is_captions: false,
        is_particle_emitter: false,
        plain_text_strings: Vec::new(),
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
            explicit_no_entrance: false,
            first_seen_s: Some(0.0),
            has_smooth_entrance_ramp: false,
    }
}

pub(super) fn actor_frame(label: &str, opacity: f32, bounds: Option<Box2>) -> ActorFrameFact {
    ActorFrameFact {
        is_loop_instance: false,
        is_synthesized: false,
        scene: "main".into(),
        label: label.into(),
        actor_id: format!("main:{label}"),
        entity_index: Some(0),
        actor_type: "Rect".into(),
        shared_id: None,
        generated_by: None,
        content: None,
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
        fill_alpha: None,
        connector_segments: Vec::new(),
    }
}

pub(super) fn frame(time_s: f64, actors: Vec<ActorFrameFact>) -> FrameFact {
    FrameFact {
        scope: crate::review::facts::FrameScope::Scene("main".to_string()),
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

pub(super) fn render_sample(time_s: f64, ink_fraction: f32) -> RenderSampleFacts {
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

pub(super) fn render_facts(status: RenderStatus, samples: Vec<RenderSampleFacts>) -> RenderFacts {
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

pub(super) fn test_issue(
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
        actors: vec![actor.into()],
        source_line: None,
        message: message.into(),
        evidence: serde_json::json!({}),
        fix_hint: None,
        waived_by: waived_by.map(str::to_string),
        suggestion: String::new(),
        baseline_state: None,
    }
}

pub(super) fn frame_with_digest(time_s: f64, digest: u64) -> FrameFact {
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

// Exercise the same CPU-only review as scene-audit. Keep these separate
// from synthetic rule tests so a failing CI test retains the real evidence.
pub(super) fn explain_figure_audit_report() -> crate::review::report::AuditReport {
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
        times: None,
        anchors: 10,
        candidates: false,
        delta: None,
        budget: None,
        update_budget: false,
        storyboard: None,
        run_dir: Some(run_dir.path().to_path_buf()),
        verify_frames: None,
        scene: None,
    };
    let mut report = crate::review::run_review(
        &root.join("crates/animatix-cli/tests/fixtures/amx/templates/explain-figure.amx"),
        &crate::build::BuildOverrides::default(),
        &options,
        "audit",
        None,
    )
    .expect("explain-figure must build and complete the CPU audit");
    // Verify against a zero-debt budget matching the scene-audit CI gate.
    let zero_budget = run_dir.path().join("audit-budget.json");
    std::fs::write(
        &zero_budget,
        serde_json::json!({
            "schema_version": 4,
            "policy": "default",
            "tier": "fast",
            "files": {}
        })
        .to_string(),
    )
    .expect("write zero-debt audit budget");
    let budget = crate::review::budget::load(&zero_budget).expect("load zero-debt audit budget");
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

pub(super) fn explain_figure_evidence(
    report: &crate::review::report::AuditReport,
) -> serde_json::Value {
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

pub(super) fn explain_figure_assert_visible_actor_on_frame(label: &str, minimum: f64) {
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
