//! Declarative semantic assertions (`// audit: assert-*`).

use crate::frame_source::Box2;
use crate::review::facts::{ActorFact, ReviewFacts};
use crate::review::markers::{AssertionKind, AuditAssertion, MarkerSet};
use crate::review::rule_meta::rule_severity;
use crate::review::types::{Persistence, RuleIssue};

pub(crate) fn rule_assertions(facts: &ReviewFacts, markers: &MarkerSet, out: &mut Vec<RuleIssue>) {
    for assertion in &markers.assertions {
        match &assertion.kind {
            AssertionKind::InstanceCount { target, expected } => {
                evaluate_instance_count(facts, assertion, target, *expected, out);
            },
            AssertionKind::MinGap { target, min_px } => {
                evaluate_min_gap(facts, assertion, target, *min_px, out);
            },
        }
    }
}

fn match_target_actors<'a>(
    facts: &'a ReviewFacts,
    scene_filter: Option<&str>,
    target: &str,
) -> Vec<&'a ActorFact> {
    let in_scene = |actor: &ActorFact| scene_filter.is_none_or(|scene| actor.scene == scene);

    // Explicit comma-separated actor list: `a, b`
    if target.contains(',') {
        let names: Vec<&str> = target.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
        return facts
            .actors
            .iter()
            .filter(|actor| in_scene(actor) && names.iter().any(|name| actor.label == *name))
            .collect();
    }

    // Container target (Row/Col/Grid/Stack/Group/etc.): direct children
    let children: Vec<&ActorFact> = facts
        .actors
        .iter()
        .filter(|actor| in_scene(actor) && actor.parent.as_deref() == Some(target))
        .collect();
    if !children.is_empty() {
        return children;
    }

    // Generated/indexed family (`target__0`, `target[0]`, `target.0`)
    let prefix_dunder = format!("{target}__");
    let prefix_bracket = format!("{target}[");
    let family: Vec<&ActorFact> = facts
        .actors
        .iter()
        .filter(|actor| {
            in_scene(actor)
                && (actor.label.starts_with(&prefix_dunder)
                    || actor.label.starts_with(&prefix_bracket))
        })
        .collect();
    if !family.is_empty() {
        return family;
    }

    // Exact actor label match
    facts
        .actors
        .iter()
        .filter(|actor| in_scene(actor) && actor.label == target)
        .collect()
}

fn evaluate_instance_count(
    facts: &ReviewFacts,
    assertion: &AuditAssertion,
    target: &str,
    expected: usize,
    out: &mut Vec<RuleIssue>,
) {
    let matched = match_target_actors(facts, assertion.scene.as_deref(), target);
    let actual = matched.len();
    if actual == expected {
        return;
    }
    let matched_labels: Vec<String> = matched.iter().map(|a| a.label.clone()).collect();
    let scene = assertion.scene.clone().or_else(|| matched.first().map(|a| a.scene.clone()));
    out.push(RuleIssue {
        rule_id: "assert.instance-count",
        severity: rule_severity("assert.instance-count"),
        persistence: Persistence::Held,
        scene,
        time_s: None,
        actors: vec![target.to_string()],
        source_line: Some(assertion.line),
        message: format!(
            "Assertion failed: expected `{target}` to have {expected} instance(s), found {actual}."
        ),
        evidence: serde_json::json!({
            "target": target,
            "expected": expected,
            "actual": actual,
            "matched": matched_labels,
            "assertion": assertion.raw,
        }),
        fix_hint: None,
        waived_by: None,
        suggestion: format!(
            "Adjust the scene or loop so `{target}` produces {expected} instance(s), or update the assertion."
        ),
        baseline_state: None,
    });
}

fn box_edge_gap(a: Box2, b: Box2) -> f64 {
    let gx = (a.x0 - b.x1).max(b.x0 - a.x1).max(0.0);
    let gy = (a.y0 - b.y1).max(b.y0 - a.y1).max(0.0);
    gx.hypot(gy)
}

fn evaluate_min_gap(
    facts: &ReviewFacts,
    assertion: &AuditAssertion,
    target: &str,
    min_px: f64,
    out: &mut Vec<RuleIssue>,
) {
    let matched = match_target_actors(facts, assertion.scene.as_deref(), target);
    if matched.len() < 2 {
        out.push(RuleIssue {
            rule_id: "assert.min-gap",
            severity: rule_severity("assert.min-gap"),
            persistence: Persistence::Held,
            scene: assertion.scene.clone(),
            time_s: None,
            actors: vec![target.to_string()],
            source_line: Some(assertion.line),
            message: format!(
                "Assertion failed: `{target}` matched only {} instance(s); need at least 2 to verify min-gap >= {min_px:.1}px.",
                matched.len()
            ),
            evidence: serde_json::json!({
                "target": target,
                "min_gap_px": min_px,
                "matched_count": matched.len(),
                "assertion": assertion.raw,
            }),
            fix_hint: None,
            waived_by: None,
            suggestion: format!(
                "Ensure `{target}` resolves to at least two visible actors or container children."
            ),
            baseline_state: None,
        });
        return;
    }

    let mut worst: Option<(f64, f64, String, String, String, Box2, Box2)> = None;
    let mut observed_pair = false;

    for frame in facts.all_frames() {
        let visible: Vec<(&ActorFact, Box2)> = matched
            .iter()
            .filter_map(|&actor| {
                let af = facts.actor_frame(frame, &actor.scene, &actor.label)?;
                let bounds = af.bounds?;
                (af.opacity.unwrap_or(0.0) > 0.01).then_some((actor, bounds))
            })
            .collect();
        for (i, &(a, bounds_a)) in visible.iter().enumerate() {
            for &(b, bounds_b) in visible.iter().skip(i + 1) {
                if a.scene != b.scene {
                    continue;
                }
                observed_pair = true;
                let gap = box_edge_gap(bounds_a, bounds_b);
                if worst.as_ref().is_none_or(|current| gap < current.0) {
                    worst = Some((
                        gap,
                        frame.time_s,
                        a.scene.clone(),
                        a.label.clone(),
                        b.label.clone(),
                        bounds_a,
                        bounds_b,
                    ));
                }
            }
        }
    }

    if !observed_pair {
        out.push(RuleIssue {
            rule_id: "assert.min-gap",
            severity: rule_severity("assert.min-gap"),
            persistence: Persistence::Held,
            scene: assertion.scene.clone(),
            time_s: None,
            actors: vec![target.to_string()],
            source_line: Some(assertion.line),
            message: format!(
                "Assertion failed: `{target}` never had 2 simultaneously visible instances to verify min-gap >= {min_px:.1}px."
            ),
            evidence: serde_json::json!({
                "target": target,
                "min_gap_px": min_px,
                "assertion": assertion.raw,
            }),
            fix_hint: None,
            waived_by: None,
            suggestion: "Check that the target instances become visible together on sampled frames."
                .to_string(),
            baseline_state: None,
        });
        return;
    }

    if let Some((observed_gap, time_s, scene, label_a, label_b, bounds_a, bounds_b)) = worst
        && observed_gap + 1e-3 < min_px
    {
        out.push(RuleIssue {
            rule_id: "assert.min-gap",
            severity: rule_severity("assert.min-gap"),
            persistence: Persistence::Held,
            scene: Some(scene),
            time_s: Some(time_s),
            actors: vec![label_a.to_string(), label_b.to_string()],
            source_line: Some(assertion.line),
            message: format!(
                "Assertion failed: `{label_a}` and `{label_b}` have gap {observed_gap:.1}px at {time_s:.2}s, below required >= {min_px:.1}px."
            ),
            evidence: serde_json::json!({
                "target": target,
                "min_gap_px": min_px,
                "observed_gap_px": observed_gap,
                "pair": [label_a, label_b],
                "bounds_a": bounds_a.coordinates(),
                "bounds_b": bounds_b.coordinates(),
                "assertion": assertion.raw,
            }),
            fix_hint: None,
            waived_by: None,
            suggestion: format!(
                "Increase spacing or layout gap so `{target}` maintains at least {min_px:.1}px between instances."
            ),
            baseline_state: None,
        });
    }
}
