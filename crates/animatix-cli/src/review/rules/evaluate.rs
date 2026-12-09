use crate::review::facts::ReviewFacts;
use crate::review::markers::{MarkerSet, waiver_for};
use crate::review::rule_meta::{AuditTier, RULE_META, rule_severity};
use crate::review::rules::{basic::*, render_dependent::*, structural::*, time_key};
use crate::review::types::{Persistence, Policy, RenderStatus, RuleIssue, Severity};
use std::collections::BTreeMap;

type HistoryKey = (String, Option<String>, Option<String>);
type History = BTreeMap<HistoryKey, Vec<f64>>;

pub(crate) struct RuleRun {
    pub issues: Vec<RuleIssue>,
    pub skipped: usize,
    pub checked: usize,
    pub skipped_rules: Vec<String>,
}

pub(crate) fn evaluate(
    facts: &ReviewFacts,
    markers: &MarkerSet,
    policy: Policy,
    min_text_height: Option<f64>,
) -> RuleRun {
    let mut issues = Vec::new();
    let render_ready = facts
        .render
        .as_ref()
        .is_some_and(|render| render.status == RenderStatus::Rendered);
    let active_rules: Vec<_> = RULE_META
        .iter()
        .filter(|meta| meta.policy.is_none_or(|required| required == policy))
        .collect();
    let mut skipped_rules = Vec::new();
    for meta in &active_rules {
        let needs_display = meta.id == "text.small-at-display";
        let needs_site_rest = matches!(meta.id, "rest.ink-floor" | "rest.cast-erased");
        let needs_modifier_free = matches!(meta.id, "beat.static" | "beat.static-structural");
        let tier_unavailable = match meta.tier {
            AuditTier::Fast => false,
            AuditTier::Visual | AuditTier::Deep => !render_ready,
        };
        if tier_unavailable
            || (needs_display && facts.display_width.is_none())
            || (needs_site_rest && facts.site_rest.is_none())
            || (needs_modifier_free && facts.has_modifier_programs)
        {
            skipped_rules.push(meta.id.to_string());
        }
    }
    let skipped = skipped_rules.len();
    let checked = active_rules.len() - skipped;

    rule_build_never_revealed(facts, &mut issues);
    rule_opacity_never_positive(facts, &mut issues);
    rule_never_on_frame(facts, &mut issues);
    rule_clipped(facts, &mut issues);
    rule_overlap_candidates(facts, &mut issues);
    rule_text_overflow(facts, &mut issues);
    rule_entrance_not_visible(facts, &mut issues);
    rule_keyframe_redundant(facts, &mut issues);
    rule_scene_duration(facts, &mut issues);
    rule_actor_draw_missing(facts, &mut issues);
    rule_plot_empty_path(facts, &mut issues);
    if facts.display_width.is_some() {
        rule_text_size_at_display(facts, min_text_height, &mut issues);
    }

    for invalid in &markers.invalid {
        issues.push(RuleIssue {
            rule_id: "layout.marker-invalid",
            severity: rule_severity("layout.marker-invalid"),
            persistence: Persistence::Held,
            scene: None,
            time_s: None,
            actor: None,
            source_line: Some(invalid.line),
            message: invalid.message.clone(),
            evidence: serde_json::json!({ "line": invalid.line }),
            fix_hint: None,
            waived_by: None,
            suggestion: "Fix or remove the marker; see docs/audit.md for the syntax.".to_string(),
            baseline_state: None,
        });
    }

    let visual_count = facts.actors.iter().filter(|a| a.visual).count();
    let waived_labels: std::collections::BTreeSet<&str> = markers
        .waivers
        .iter()
        .filter(|w| !w.label.is_empty())
        .map(|w| w.label.as_str())
        .collect();
    if visual_count > 0 && waived_labels.len() * 2 > visual_count {
        issues.push(RuleIssue {
            rule_id: "layout.marker-abuse",
            severity: rule_severity("layout.marker-abuse"),
            persistence: Persistence::Held,
            scene: None,
            time_s: None,
            actor: None,
            source_line: None,
            message: format!(
                "{} of {} visual actors carry layout waivers; blanket opt-outs hide real defects.",
                waived_labels.len(),
                visual_count
            ),
            evidence: serde_json::json!({
                "waived_actors": waived_labels.len(),
                "visual_actors": visual_count,
            }),
            fix_hint: None,
            waived_by: None,
            suggestion:
                "Scope each waiver to the smallest wrapper that owns the intentional layout."
                    .to_string(),
            baseline_state: None,
        });
    }

    rule_beat_static_structural(facts, &mut issues);
    if render_ready {
        rule_frame_blank(facts, &mut issues);
        rule_beat_static(facts, &mut issues);
        rule_transition_endpoint(facts, &mut issues);
        rule_text_occluded(facts, &mut issues);
        rule_actor_ink_missing(facts, &mut issues);
        rule_actor_reveal_missing(facts, &mut issues);
    }
    if policy == Policy::Site && render_ready && facts.site_rest.is_some() {
        rule_site_rest(facts, &mut issues);
    }

    let issues = suppress_root_causes(issues);

    let mut history: History = BTreeMap::new();
    for issue in &issues {
        if let Some(time_s) = issue.time_s {
            history
                .entry((issue.rule_id.to_string(), issue.actor.clone(), issue.scene.clone()))
                .or_default()
                .push(time_s);
        }
    }

    let mut final_issues = Vec::new();
    for issue in issues {
        final_issues.push(apply_waivers_and_persistence(issue, facts, markers, &history));
    }

    final_issues.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| time_key(a).total_cmp(&time_key(b)))
            .then_with(|| a.rule_id.cmp(b.rule_id))
            .then_with(|| a.actor.cmp(&b.actor))
    });

    final_issues.extend(collect_unused_markers(&final_issues, markers));

    RuleRun {
        issues: final_issues,
        skipped,
        checked,
        skipped_rules,
    }
}

const ROOT_CAUSE_RULES: &[&str] = &["build.never-revealed", "actor.draw-missing"];
const ROOT_SUPPRESSED_RULES: &[&str] = &[
    "actor.opacity-never-positive",
    "actor.never-on-frame",
    "entrance.not-visible",
    "actor.ink-missing",
    "actor.reveal-missing",
];

fn suppress_root_causes(issues: Vec<RuleIssue>) -> Vec<RuleIssue> {
    let blank_frame = issues.iter().any(|issue| issue.rule_id == "frame.blank");
    // Only a fully-scoped (scene, actor) root may suppress: an unknown scene
    // must never act as a wildcard across scenes that reuse a label.
    let roots: Vec<(String, String)> = issues
        .iter()
        .filter(|issue| ROOT_CAUSE_RULES.contains(&issue.rule_id))
        .filter_map(|issue| Some((issue.scene.clone()?, issue.actor.clone()?)))
        .collect();

    issues
        .into_iter()
        .filter(|issue| {
            if blank_frame && issue.rule_id == "actor.ink-missing" {
                return false;
            }
            if !ROOT_SUPPRESSED_RULES.contains(&issue.rule_id) {
                return true;
            }
            let (Some(actor), Some(scene)) = (issue.actor.as_deref(), issue.scene.as_deref())
            else {
                return true;
            };
            !roots
                .iter()
                .any(|(root_scene, root_actor)| root_scene == scene && root_actor == actor)
        })
        .collect()
}

fn apply_waivers_and_persistence(
    mut issue: RuleIssue,
    facts: &ReviewFacts,
    markers: &MarkerSet,
    history: &History,
) -> RuleIssue {
    let waiver = if let Some(actor_str) = &issue.actor {
        if actor_str.contains(", ") {
            actor_str.split(", ").find_map(|single_actor| {
                let ancestors = issue
                    .scene
                    .as_ref()
                    .and_then(|s| facts.actor(s, single_actor))
                    .map(|a| a.ancestors.clone())
                    .unwrap_or_default();
                waiver_for(markers, single_actor, &ancestors, issue.rule_id)
            })
        } else {
            let ancestors = issue
                .scene
                .as_ref()
                .and_then(|s| facts.actor(s, actor_str))
                .map(|a| a.ancestors.clone())
                .unwrap_or_default();
            waiver_for(markers, actor_str, &ancestors, issue.rule_id)
        }
    } else {
        waiver_for(markers, "", &[], issue.rule_id)
    };

    if let Some(w) = waiver {
        issue.waived_by = Some(w.raw.clone());
        issue.severity = Severity::Info;
    }

    if let Some(times) =
        history.get(&(issue.rule_id.to_string(), issue.actor.clone(), issue.scene.clone()))
    {
        issue.persistence = if times.len() >= 2 {
            Persistence::Held
        } else {
            Persistence::Transient
        };
    }
    issue
}

fn collect_unused_markers(issues: &[RuleIssue], markers: &MarkerSet) -> Vec<RuleIssue> {
    let mut out = Vec::new();
    let mut waived_by_set = std::collections::HashSet::new();
    for issue in issues {
        if let Some(waived_by) = &issue.waived_by {
            waived_by_set.insert(waived_by.to_string());
        }
    }

    for waiver in &markers.waivers {
        if !waived_by_set.contains(&waiver.raw) {
            out.push(RuleIssue {
                rule_id: "layout.marker-unused",
                severity: rule_severity("layout.marker-unused"),
                persistence: Persistence::Held,
                scene: None,
                time_s: None,
                actor: Some(waiver.label.clone()),
                source_line: Some(waiver.line),
                message: format!(
                    "`{}` no longer matches any finding (reason: {})",
                    waiver.raw, waiver.reason
                ),
                evidence: serde_json::json!({
                    "kind": "marker-unused",
                    "reason": waiver.reason,
                    "raw": waiver.raw,
                }),
                fix_hint: None,
                waived_by: None,
                suggestion:
                    "Delete the marker or confirm it remains for future regression prevention."
                        .to_string(),
                baseline_state: None,
            });
        }
    }
    out
}
