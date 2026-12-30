//! Cross-scene composition checks: actors from two scenes must not collide
//! while their transition is blending.

use std::collections::BTreeMap;

use super::source_line;
use super::structural::{box_area, box_intersection_area};
use crate::frame_source::Box2;
use crate::review::facts::{ActorFact, ActorFrameFact, ReviewFacts};
use crate::review::rule_meta::rule_severity;
use crate::review::types::{FixHint, Persistence, RuleIssue};

const MIN_OVERLAP_RATIO: f64 = 0.15;
const MAX_PLATE_CANVAS_FRACTION: f64 = 0.5;
const COMPACT_WIDTH_FRACTION: f64 = 0.35;

struct Candidate {
    from_scene: String,
    to_scene: String,
    transition_id: String,
    outgoing: String,
    incoming: String,
    outgoing_bounds: Box2,
    incoming_bounds: Box2,
    time_s: f64,
    overlap_area: f64,
    overlap_ratio: f64,
}

fn visible_actor<'a>(
    facts: &'a ReviewFacts,
    frame: &'a crate::review::facts::FrameFact,
    actor_frame: &'a ActorFrameFact,
    canvas_area: f64,
) -> Option<(&'a ActorFact, Box2, f64)> {
    let actor = facts.actor(&actor_frame.scene, &actor_frame.label)?;
    if !actor.visual
        || actor.is_background
        || actor.is_non_content
        || actor_frame.is_internal_fragment()
        || actor_frame.opacity.unwrap_or(0.0) <= 0.15
        || actor_frame.on_frame_fraction <= 0.0
    {
        return None;
    }
    let bounds = actor_frame.bounds?;
    let area = box_area(bounds);
    if area <= 0.0 || area > canvas_area * MAX_PLATE_CANVAS_FRACTION {
        return None;
    }
    if frame.time_s < 0.0 {
        return None;
    }
    Some((actor, bounds, area))
}

/// Returns true for transitions that composite both scenes across the full frame
/// simultaneously (where overlapping actors visibly collide). Spatially partitioned
/// wipes (`wipe_*`, `iris`, `clock_wipe`), displacements (`push_*`), `dip`, and `cut` do
/// not blend full-screen actor regions together.
pub(super) fn is_full_frame_blend_transition(transition_id: &str) -> bool {
    animatix_syntax::transition_registry::is_full_frame_blend(transition_id)
}

pub(super) fn is_full_frame_blend_scene(
    facts: &ReviewFacts,
    scope: &crate::review::facts::FrameScope,
) -> bool {
    let Some((from_scene, _)) = scope.as_transition() else {
        return false;
    };
    let transition_id = facts
        .target
        .scenes
        .iter()
        .find(|scene| scene.name == from_scene)
        .and_then(|scene| scene.transition.as_ref())
        .map(|transition| transition.id.as_str())
        .unwrap_or("fade");
    is_full_frame_blend_transition(transition_id)
}

fn compact(bounds: Box2, canvas_width: f64) -> bool {
    let width = (bounds.x1 - bounds.x0).max(0.0);
    let height = (bounds.y1 - bounds.y0).max(0.0);
    width.max(height) <= canvas_width * COMPACT_WIDTH_FRACTION
}

pub(crate) fn rule_transition_overlap(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    let canvas_width = f64::from(facts.target.width);
    let canvas_area = canvas_width * f64::from(facts.target.height);
    let mut best: BTreeMap<(String, String, String, String), Candidate> = BTreeMap::new();

    for frame in facts.all_frames() {
        let Some((from_scene, to_scene)) = frame.scope.as_transition() else {
            continue;
        };
        let transition_id = facts
            .target
            .scenes
            .iter()
            .find(|scene| scene.name == from_scene)
            .and_then(|scene| scene.transition.as_ref())
            .map(|transition| transition.id.as_str())
            .unwrap_or("fade");
        if !is_full_frame_blend_transition(transition_id) {
            continue;
        }
        let visible: Vec<_> = frame
            .actors
            .iter()
            .filter_map(|frame_actor| visible_actor(facts, frame, frame_actor, canvas_area))
            .collect();
        for (index, (a, bounds_a, area_a)) in visible.iter().enumerate() {
            for (b, bounds_b, area_b) in visible.iter().skip(index + 1) {
                if a.scene == b.scene || a.label == b.label {
                    continue;
                }
                if a.ancestors.contains(&b.label) || b.ancestors.contains(&a.label) {
                    continue;
                }
                let overlap = box_intersection_area(*bounds_a, *bounds_b);
                if overlap <= 0.0 {
                    continue;
                }
                let ratio = overlap / area_a.min(*area_b);
                if ratio < MIN_OVERLAP_RATIO {
                    continue;
                }
                if !(a.is_text
                    || b.is_text
                    || (compact(*bounds_a, canvas_width) && compact(*bounds_b, canvas_width)))
                {
                    continue;
                }
                let (outgoing, incoming, out_bounds, in_bounds) =
                    if a.scene == from_scene && b.scene == to_scene {
                        (a, b, *bounds_a, *bounds_b)
                    } else if b.scene == from_scene && a.scene == to_scene {
                        (b, a, *bounds_b, *bounds_a)
                    } else {
                        continue;
                    };
                let key = (
                    from_scene.to_string(),
                    to_scene.to_string(),
                    outgoing.label.clone(),
                    incoming.label.clone(),
                );
                let replace = best.get(&key).is_none_or(|existing| ratio > existing.overlap_ratio);
                if replace {
                    best.insert(
                        key,
                        Candidate {
                            from_scene: from_scene.to_string(),
                            to_scene: to_scene.to_string(),
                            transition_id: transition_id.to_string(),
                            outgoing: outgoing.label.clone(),
                            incoming: incoming.label.clone(),
                            outgoing_bounds: out_bounds,
                            incoming_bounds: in_bounds,
                            time_s: frame.time_s,
                            overlap_area: overlap,
                            overlap_ratio: ratio,
                        },
                    );
                }
            }
        }
    }

    let mut candidates: Vec<Candidate> = best.into_values().collect();
    candidates.sort_by(|a, b| b.overlap_ratio.total_cmp(&a.overlap_ratio));
    let candidates = drop_container_duplicates(facts, candidates);
    for candidate in candidates.into_iter().take(24) {
        push_transition_issue(facts, &candidate, out);
    }
}

fn drop_container_duplicates(facts: &ReviewFacts, candidates: Vec<Candidate>) -> Vec<Candidate> {
    let mut kept: Vec<Candidate> = Vec::new();
    for candidate in candidates {
        let duplicate = kept.iter().position(|existing| {
            existing.from_scene == candidate.from_scene
                && existing.to_scene == candidate.to_scene
                && ((existing.incoming == candidate.incoming
                    && same_side_container(
                        facts,
                        &candidate.from_scene,
                        &existing.outgoing,
                        &candidate.outgoing,
                    ))
                    || (existing.outgoing == candidate.outgoing
                        && same_side_container(
                            facts,
                            &candidate.to_scene,
                            &existing.incoming,
                            &candidate.incoming,
                        )))
        });
        match duplicate {
            Some(index) if is_ancestor_pair(facts, &kept[index], &candidate) => {
                // Keep the deeper child, which is the actionable visual pair.
                kept[index] = candidate;
            },
            Some(_) => {},
            None => kept.push(candidate),
        }
    }
    kept
}

fn same_side_container(facts: &ReviewFacts, scene: &str, a: &str, b: &str) -> bool {
    facts
        .actor(scene, a)
        .is_some_and(|actor| actor.ancestors.iter().any(|ancestor| ancestor == b))
        || facts
            .actor(scene, b)
            .is_some_and(|actor| actor.ancestors.iter().any(|ancestor| ancestor == a))
}

fn is_ancestor_pair(facts: &ReviewFacts, existing: &Candidate, candidate: &Candidate) -> bool {
    facts
        .actor(&candidate.from_scene, &candidate.outgoing)
        .is_some_and(|actor| actor.ancestors.iter().any(|ancestor| ancestor == &existing.outgoing))
        || facts.actor(&candidate.to_scene, &candidate.incoming).is_some_and(|actor| {
            actor.ancestors.iter().any(|ancestor| ancestor == &existing.incoming)
        })
}

fn push_transition_issue(facts: &ReviewFacts, candidate: &Candidate, out: &mut Vec<RuleIssue>) {
    let line = source_line(facts, &candidate.from_scene, &candidate.outgoing);
    out.push(RuleIssue {
        rule_id: "transition.overlap",
        severity: rule_severity("transition.overlap"),
        persistence: Persistence::Held,
        scene: Some(candidate.from_scene.clone()),
        time_s: Some(candidate.time_s),
        actors: vec![
            candidate.outgoing.to_string(),
            candidate.incoming.to_string(),
        ],
        source_line: line,
        message: format!(
            "During `{}` → `{}`, `{}` overlaps `{}` by {:.0}% of the smaller actor.",
            candidate.from_scene,
            candidate.to_scene,
            candidate.outgoing,
            candidate.incoming,
            candidate.overlap_ratio * 100.0
        ),
        evidence: serde_json::json!({
            "from_scene": candidate.from_scene,
            "to_scene": candidate.to_scene,
            "transition": candidate.transition_id,
            "outgoing_actor": candidate.outgoing,
            "incoming_actor": candidate.incoming,
            "overlap_ratio": candidate.overlap_ratio,
            "overlap_area": candidate.overlap_area,
            "time_s": candidate.time_s,
            "outgoing_bounds": candidate.outgoing_bounds.coordinates(),
            "incoming_bounds": candidate.incoming_bounds.coordinates(),
        }),
        fix_hint: Some(FixHint {
            kind: "separate_or_waive",
            target: Some(format!("{}, {}", candidate.outgoing, candidate.incoming)),
            source_line: line,
            snippet: Some(format!(
                "// separate `{}` and `{}` before the transition midpoint",
                candidate.outgoing, candidate.incoming
            )),
            marker: Some("layout: allow-overlap - <reason>".to_string()),
            applicability: Some("maybe"),
        }),
        suggestion: concat!(
            "Switch to a non-overlapping transition (`dip` or `wipe_left`), or fade outgoing ",
            "text before the dissolve starts / reveal incoming text after the midpoint (and ",
            "carry shared anchors across with `persist`)."
        )
        .to_string(),
        waived_by: None,
        baseline_state: None,
    });
}
