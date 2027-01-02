use super::source_line;
use super::structural::{box_area, is_backdrop_panel_for};
use crate::review::facts::ReviewFacts;
use crate::review::rule_meta::rule_severity;
use crate::review::types::{FixHint, Persistence, RuleIssue};

pub(crate) fn rule_entrance_orphan_text(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    let canvas_area = f64::from(facts.target.width) * f64::from(facts.target.height);
    if canvas_area <= f64::EPSILON {
        return;
    }

    let delayed_entrances: std::collections::BTreeSet<(&str, &str)> = facts
        .actions
        .iter()
        .filter(|act| {
            act.category == animatix::timeline::ActionCategory::Entrance && act.start_s > 0.05
        })
        .flat_map(|act| act.targets.iter().map(move |t| (act.scene.as_str(), t.as_str())))
        .collect();

    let mut seen: std::collections::BTreeSet<(String, String, String)> =
        std::collections::BTreeSet::new();

    for action in &facts.actions {
        if action.category != animatix::timeline::ActionCategory::Entrance || action.start_s <= 0.05
        {
            continue;
        }
        let Some(opening_frame) = facts
            .frames
            .iter()
            .filter(|f| f.scene == action.scene && f.time_s <= 0.05)
            .min_by(|a, b| a.time_s.total_cmp(&b.time_s))
        else {
            continue;
        };
        let after_s = action.start_s + action.duration_s;

        for host_label in &action.targets {
            if facts.is_internal_fragment(&action.scene, host_label) {
                continue;
            }
            let Some(host) = facts.actor(&action.scene, host_label) else {
                continue;
            };
            if host.is_non_content
                || host.is_background
                || host.is_text
                || host.is_connector
                || host.is_plot
            {
                continue;
            }
            // Container must actually be hidden at t=0.
            let host_hidden_at_open = facts
                .actor_frame(opening_frame, &action.scene, host_label)
                .is_none_or(|af| af.opacity.unwrap_or(0.0) <= 0.01);
            if !host_hidden_at_open {
                continue;
            }
            // Find the first frame at/after entrance where the host is visible with bounds.
            let Some((post_frame, host_bounds)) = facts
                .frames
                .iter()
                .chain(facts.probe_frames.iter())
                .filter(|f| f.scene == action.scene && f.time_s + 0.005 >= after_s)
                .filter_map(|f| {
                    let af = facts.actor_frame(f, &action.scene, host_label)?;
                    if af.opacity.unwrap_or(0.0) <= 0.01 {
                        return None;
                    }
                    Some((f, af.bounds?))
                })
                .min_by(|(a, _), (b, _)| a.time_s.total_cmp(&b.time_s))
            else {
                continue;
            };
            // Exclude full-canvas / large stage backdrops (>= 50% of canvas area).
            if box_area(host_bounds) >= 0.5 * canvas_area {
                continue;
            }

            for guest in facts.actors.iter().filter(|a| {
                a.scene == action.scene
                    && a.is_text
                    && !a.is_non_content
                    && !a.is_background
                    && !a.is_internal_fragment()
                    && a.label != *host_label
            }) {
                // Guest text must be visibly painted at t=0.
                let Some(guest_open) =
                    facts.actor_frame(opening_frame, &action.scene, &guest.label)
                else {
                    continue;
                };
                if guest_open.opacity.unwrap_or(0.0) <= 0.01 {
                    continue;
                }
                if guest_open.bounds.is_none() {
                    continue;
                }
                // Skip if the text already has its own delayed entrance action.
                if delayed_entrances.contains(&(action.scene.as_str(), guest.label.as_str())) {
                    continue;
                }
                // Verify guest containment against the same post-entrance timestamp & draw_order.
                let Some(guest_post) = facts.actor_frame(post_frame, &action.scene, &guest.label)
                else {
                    continue;
                };
                if guest_post.opacity.unwrap_or(0.0) <= 0.01 {
                    continue;
                }
                let Some(guest_bounds) = guest_post.bounds else {
                    continue;
                };
                if !is_backdrop_panel_for(host, host_bounds, guest, guest_bounds, post_frame) {
                    continue;
                }
                if !seen.insert((action.scene.clone(), host_label.clone(), guest.label.clone())) {
                    continue;
                }
                let line = source_line(facts, &action.scene, &guest.label);
                out.push(RuleIssue {
                    rule_id: "entrance.orphan-text",
                    severity: rule_severity("entrance.orphan-text"),
                    persistence: Persistence::Held,
                    fix_hint: Some(FixHint {
                        kind: "sync_entrance",
                        target: Some(guest.label.clone()),
                        source_line: line,
                        snippet: Some(format!(
                            "fade_in({}, {:.2}s) // at {:.2}s, or group `{}` and `{}` in a shared Stack/Group",
                            guest.label, action.duration_s, action.start_s, host_label, guest.label
                        )),
                        marker: None,
                        applicability: Some("maybe"),
                    }),
                    waived_by: None,
                    scene: Some(action.scene.clone()),
                    time_s: Some(opening_frame.time_s),
                    actors: vec![guest.label.clone()],
                    source_line: line,
                    message: format!(
                        "`{}` is already visible at {:.2}s before its enclosing card `{}` enters at {:.2}s.",
                        guest.label, opening_frame.time_s, host_label, action.start_s
                    ),
                    evidence: serde_json::json!({
                        "host": host_label,
                        "host_entrance_s": action.start_s,
                        "guest_open_opacity": guest_open.opacity,
                        "bounds": guest_bounds.coordinates(),
                    }),
                    suggestion: format!(
                        "Animate `{}` in with `{}` at {:.2}s, or place both inside a shared container so opacity is inherited.",
                        guest.label, host_label, action.start_s
                    ),
                    baseline_state: None,
                });
            }
        }
    }
}


pub(crate) fn rule_entrance_fade_only_scene(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    let mut per_scene: std::collections::BTreeMap<&str, (usize, usize)> =
        std::collections::BTreeMap::new();
    for action in &facts.actions {
        if action.category != animatix::timeline::ActionCategory::Entrance {
            continue;
        }
        let is_fade = matches!(action.verb.as_str(), "fade_in" | "fade-in");
        let entry = per_scene.entry(action.scene.as_str()).or_insert((0, 0));
        entry.0 += 1;
        if is_fade {
            entry.1 += 1;
        }
    }
    for (scene, (total, fades)) in per_scene {
        if total >= 4 && fades == total {
            out.push(RuleIssue {
                rule_id: "entrance.fade-only-scene",
                severity: rule_severity("entrance.fade-only-scene"),
                persistence: Persistence::Held,
                fix_hint: Some(FixHint {
                    kind: "diversify_entrances",
                    target: None,
                    source_line: None,
                    snippet: Some(
                        "// Use semantic entrances (`#t [0.45s, stagger: 0.15s]` or `@slot [semantic, 0.45s]`)".to_string()
                    ),
                    marker: None,
                    applicability: Some("maybe"),
                }),
                waived_by: None,
                scene: Some(scene.to_string()),
                time_s: None,
                actors: Vec::new(),
                source_line: None,
                message: format!(
                    "Scene `{scene}` uses only `fade_in` across all {total} entrance actions."
                ),
                evidence: serde_json::json!({
                    "scene": scene,
                    "entrance_count": total,
                    "fade_in_count": fades,
                }),
                suggestion: "Mix semantic entrances (`settle_in`, `reveal_in`, `draw_in`, `pop_in`) or use `[semantic, 0.45s, stagger: 0.15s]` on Beat/slot scopes.".to_string(),
                baseline_state: None,
            });
        }
    }
}

pub(crate) fn rule_entrance_hard_cut_mid_scene(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    let entrance_targets: std::collections::BTreeSet<(&str, &str)> = facts
        .actions
        .iter()
        .filter(|a| a.category == animatix::timeline::ActionCategory::Entrance)
        .flat_map(|a| a.targets.iter().map(move |t| (a.scene.as_str(), t.as_str())))
        .collect();

    for actor in &facts.actors {
        if !actor.visual
            || actor.is_non_content
            || actor.is_background
            || actor.is_group_like
            || actor.is_effect_scope
            || actor.is_captions
            || actor.is_particle_emitter
            || actor.is_internal_fragment()
            || actor.explicit_no_entrance
            || actor.has_smooth_entrance_ramp
        {
            continue;
        }
        let Some(first_s) = actor.first_seen_s else {
            continue;
        };
        if first_s <= 0.1 {
            continue;
        }
        if entrance_targets.contains(&(actor.scene.as_str(), actor.label.as_str()))
            || actor
                .ancestors
                .iter()
                .any(|anc| entrance_targets.contains(&(actor.scene.as_str(), anc.as_str())))
        {
            continue;
        }
        out.push(RuleIssue {
            rule_id: "entrance.hard-cut-mid-scene",
            severity: rule_severity("entrance.hard-cut-mid-scene"),
            persistence: Persistence::Held,
            fix_hint: Some(FixHint {
                kind: "add_entrance",
                target: Some(actor.label.clone()),
                source_line: actor.source_line,
                snippet: Some(format!(
                    "// Add `[0.45s, stagger: 0.15s]` on the Beat, `[semantic]` on `{}` or `[none]` if intentional",
                    actor.label
                )),
                marker: None,
                applicability: Some("maybe"),
            }),
            waived_by: None,
            scene: Some(actor.scene.clone()),
            time_s: Some(first_s),
            actors: vec![actor.label.clone()],
            source_line: actor.source_line,
            message: format!(
                "`{}` appears mid-scene at {:.2}s with no entrance animation.",
                actor.label, first_s
            ),
            evidence: serde_json::json!({
                "first_seen_s": first_s,
                "actor_type": actor.actor_type,
            }),
            suggestion: format!(
                "Add `[0.45s, stagger: 0.15s]` to the Beat or `[semantic]` to `{}`; add `[none]` if an instant cut is intentional.",
                actor.label
            ),
            baseline_state: None,
        });
    }
}
