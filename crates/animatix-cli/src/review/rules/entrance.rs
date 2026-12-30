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
