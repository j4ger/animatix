use super::{OVERLAP_RATIO_FLOOR, source_line};
use crate::frame_source::{BOUNDS_PAD, Box2};
use crate::review::facts::{ActorFact, FrameFact, ReviewFacts};
use crate::review::rule_meta::rule_severity;
use crate::review::types::{FixHint, Persistence, RuleIssue, Severity};
use animatix::timeline::ActorCategory;
use std::collections::BTreeMap;

pub(crate) fn rule_build_occluded_by_backdrop(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    for diagnostic in &facts.build_diagnostics {
        if diagnostic.code
            != animatix_syntax::diagnostics::DiagnosticCode::OccludedByBackdrop.as_str()
        {
            continue;
        }
        let scene = diagnostic.scene.clone().or_else(|| {
            let label = diagnostic.actor.as_deref()?;
            let mut scenes = facts
                .actors
                .iter()
                .filter(|actor| actor.label == label)
                .map(|actor| actor.scene.clone());
            let first = scenes.next()?;
            scenes.next().is_none().then_some(first)
        });
        let line = diagnostic.source_line.or_else(|| {
            diagnostic.actor.as_deref().and_then(|label| {
                facts
                    .actors
                    .iter()
                    .find(|actor| {
                        actor.label == label
                            && scene.as_deref().is_none_or(|scene| actor.scene == scene)
                    })
                    .and_then(|actor| actor.source_line)
            })
        });
        out.push(RuleIssue {
            rule_id: "build.occluded-by-backdrop",
            severity: rule_severity("build.occluded-by-backdrop"),
            persistence: Persistence::Held,
            fix_hint: None,
            waived_by: None,
            scene,
            time_s: None,
            actor: diagnostic.actor.clone(),
            source_line: line,
            message: diagnostic.message.clone(),
            evidence: serde_json::json!({
                "diagnostic_code": diagnostic.code,
                "diagnostic_severity": diagnostic.severity.as_str(),
            }),
            suggestion: concat!(
                "Declare full-canvas backdrops (`Backdrop`, `Atmosphere`, or full-viewport ",
                "`Rect` floors) at the very top of the scene before any pre-`#0s` or foreground ",
                "actor declarations, or assign `z_index: -1` (needed when actors are carried via `persist`)."
            )
            .to_string(),
            baseline_state: None,
        });
    }
}

pub(crate) fn rule_build_never_revealed(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    for diagnostic in &facts.build_diagnostics {
        if diagnostic.code != animatix_syntax::diagnostics::DiagnosticCode::NeverRevealed.as_str() {
            continue;
        }
        // The diagnostic may omit its scene in a single-scene build; resolve a
        // unique actor label so suppression and the source line stay scoped.
        let scene = diagnostic.scene.clone().or_else(|| {
            let label = diagnostic.actor.as_deref()?;
            let mut scenes = facts
                .actors
                .iter()
                .filter(|actor| actor.label == label)
                .map(|actor| actor.scene.clone());
            let first = scenes.next()?;
            scenes.next().is_none().then_some(first)
        });
        let line = diagnostic.source_line.or_else(|| {
            diagnostic.actor.as_deref().and_then(|label| {
                facts
                    .actors
                    .iter()
                    .find(|actor| {
                        actor.label == label
                            && scene.as_deref().is_none_or(|scene| actor.scene == scene)
                    })
                    .and_then(|actor| actor.source_line)
            })
        });
        out.push(RuleIssue {
            rule_id: "build.never-revealed",
            severity: rule_severity("build.never-revealed"),
            persistence: Persistence::Held,
            fix_hint: diagnostic.actor.as_ref().map(|actor| FixHint {
                kind: "add_reveal",
                target: Some(actor.clone()),
                source_line: line,
                snippet: Some(format!("fade_in(target: {actor}, duration: 400ms)")),
                marker: None,
                applicability: Some("machine"),
            }),
            waived_by: None,
            scene: scene.clone(),
            time_s: None,
            actor: diagnostic.actor.clone(),
            source_line: line,
            message: diagnostic.message.clone(),
            evidence: serde_json::json!({
                "diagnostic_code": diagnostic.code,
                "diagnostic_severity": diagnostic.severity.as_str(),
            }),
            suggestion: concat!(
                "Add an entrance callable (`fade_in`, `wipe_in`, `draw_in`, `reveal_in`) or an ",
                "explicit opacity assignment so the actor is revealed."
            )
            .to_string(),
            baseline_state: None,
        });
    }
}

fn is_generated_plot_helper(facts: &ReviewFacts, actor: Option<&ActorFact>, _label: &str) -> bool {
    let Some(actor) = actor else {
        return false;
    };
    if actor.generated_by.is_some() {
        return true;
    }
    let under_plot = actor.in_plot_host
        || actor
            .ancestors
            .iter()
            .any(|anc| facts.actor(&actor.scene, anc).is_some_and(|parent| parent.is_plot));
    under_plot && actor.source_line.is_none()
}

pub(crate) fn rule_opacity_never_positive(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    let mut maxima: BTreeMap<(String, String), f32> = facts
        .actors
        .iter()
        .filter(|actor| {
            actor.visual
                && actor.parent.is_none()      // container-driven children live or
                                               // die with their parent's opacity
                && !actor.is_non_content
                && !actor.is_background
                && !actor.label.contains("__")
                && !is_generated_plot_helper(facts, Some(actor), &actor.label)
        })
        .map(|actor| ((actor.scene.clone(), actor.label.clone()), actor.max_effective_opacity))
        .collect();
    for frame in facts.all_frames() {
        for actor_frame in &frame.actors {
            // `for`-generated instances (`seg__10`, `spark__0`) and `Graph`-
            // generated tick/grid/curve helpers are internal fragments of a
            // parent actor, not author-declared targets.
            if actor_frame.label.contains("__") {
                continue;
            }
            let actor = facts.actor(&actor_frame.scene, &actor_frame.label);
            if is_generated_plot_helper(facts, actor, &actor_frame.label) {
                continue;
            }
            let visual = actor.is_some_and(|actor| actor.visual);
            let is_non_content = actor.is_some_and(|actor| actor.is_non_content);
            let is_background = actor.is_some_and(|actor| actor.is_background);
            if !visual || is_non_content || is_background {
                continue;
            }
            let entry = maxima
                .entry((actor_frame.scene.clone(), actor_frame.label.clone()))
                .or_insert(0.0);
            *entry = entry.max(actor_frame.opacity.unwrap_or(0.0));
        }
    }
    for ((scene, label), max_opacity) in maxima {
        if max_opacity > 0.001 {
            continue;
        }
        let line = source_line(facts, &scene, &label);
        // Generated chart/plot labels have no declaration line of their own.
        // A `fade_in(target: ...)` for them cannot be placed mechanically, and
        // the owning actor carries the opacity seed; keep the warning but do
        // not advertise a machine edit that would land before the label exists.
        let fix_hint = line.map(|line| FixHint {
            kind: "add_reveal",
            target: Some(label.clone()),
            source_line: Some(line),
            snippet: Some(format!("fade_in(target: {label}, duration: 400ms)")),
            marker: None,
            applicability: Some("machine"),
        });
        out.push(RuleIssue {
            rule_id: "actor.opacity-never-positive",
            severity: rule_severity("actor.opacity-never-positive"),
            persistence: Persistence::Held,
            fix_hint,
            waived_by: None,
            scene: Some(scene.clone()),
            time_s: None,
            actor: Some(label.clone()),
            source_line: line,
            message: format!(
                "`{label}` never reaches positive rendered opacity across the sampled frames."
            ),
            evidence: serde_json::json!({
                "max_effective_opacity": max_opacity,
                "scene": scene,
            }),
            suggestion: concat!(
                "Add an entrance callable (`fade_in`, `wipe_in`, `draw_in`, `reveal_in`) that ",
                "lifts the seeded opacity, or assign an explicit positive opacity; also check ",
                "ancestor opacities."
            )
            .to_string(),
            baseline_state: None,
        });
    }
}

pub(crate) fn rule_never_on_frame(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    #[derive(Default)]
    struct NeverOnFrameMeasurement {
        max_opacity: f32,
        first_bounds: Option<Box2>,
        first_time: Option<f64>,
    }
    let mut measurements: BTreeMap<(String, String), NeverOnFrameMeasurement> = BTreeMap::new();
    for frame in facts.all_frames() {
        for actor_frame in &frame.actors {
            // `for`-generated instances are internal fragments of a parent
            // animation; the parent is what a fix should point at.
            if actor_frame.label.contains("__") {
                continue;
            }
            let actor = facts.actor(&actor_frame.scene, &actor_frame.label);
            let visual = actor.is_some_and(|actor| actor.visual);
            let is_non_content = actor.is_some_and(|actor| actor.is_non_content);
            let is_background = actor.is_some_and(|actor| actor.is_background);
            if !visual || is_non_content || is_background {
                continue;
            }
            let entry = measurements
                .entry((actor_frame.scene.clone(), actor_frame.label.clone()))
                .or_default();
            entry.max_opacity = entry.max_opacity.max(actor_frame.opacity.unwrap_or(0.0));
            if actor_frame.bounds.is_some() && entry.first_bounds.is_none() {
                entry.first_bounds = actor_frame.bounds;
                entry.first_time = Some(frame.time_s);
            }
        }
    }
    for ((scene, label), measurement) in measurements {
        let Some(bounds) = measurement.first_bounds else {
            continue;
        };
        if measurement.max_opacity <= 0.01 {
            continue;
        }
        let first_time = measurement.first_time;
        let canvas = Box2::new(0.0, 0.0, facts.target.width as f64, facts.target.height as f64);
        let ever_on_frame = facts.all_frames().any(|frame| {
            facts.actor_frame(frame, &scene, &label).is_some_and(|actor_frame| {
                let Some(frame_bounds) = actor_frame.bounds else {
                    return false;
                };
                // Zero-area primitives (Line/Arrow) need padding before the
                // intersection is meaningful; otherwise a perfectly visible
                // hairline reads as "never on frame".
                let intersection_area =
                    box_intersection_area(frame_bounds.padded(BOUNDS_PAD), canvas);
                let draws_content = actor_frame.draw_items.is_none_or(|count| count > 0);
                actor_frame.opacity.unwrap_or(0.0) > 0.01
                    && draws_content
                    && intersection_area > 0.5
            })
        });
        if ever_on_frame {
            continue;
        }
        let line = source_line(facts, &scene, &label);
        out.push(RuleIssue {
            rule_id: "actor.never-on-frame",
            severity: rule_severity("actor.never-on-frame"),
            persistence: Persistence::Held,
            fix_hint: None,
            waived_by: None,
            scene: Some(scene.clone()),
            time_s: first_time,
            actor: Some(label.clone()),
            source_line: line,
            message: format!("`{label}` is evaluated but its bounds never intersect the canvas."),
            evidence: serde_json::json!({
                "bounds": bounds.coordinates(),
                "canvas": [facts.target.width, facts.target.height],
                "scene": scene,
            }),
            suggestion: "Move the actor inside the canvas bounds, or remove it if it is no longer \
                         part of the scene."
                .to_string(),
            baseline_state: None,
        });
    }
}

pub(crate) fn rule_clipped(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    let mut worst: BTreeMap<(String, String), (f64, Box2, f64, bool)> = BTreeMap::new();
    for frame in facts.all_frames() {
        for actor_frame in &frame.actors {
            let Some(actor) = facts.actor(&actor_frame.scene, &actor_frame.label) else {
                continue;
            };
            // Match the engine's build-time sampler: explicitly non-content
            // actors (`legend: false` / hidden) and full-viewport backgrounds
            // are decorative layers whose out-of-frame extents are intentional.
            if !actor.visual
                || actor.is_non_content
                || actor.is_background
                || actor_frame.opacity.unwrap_or(0.0) <= 0.01
                || actor_frame.draw_commands == Some(0)
            {
                continue;
            }
            let Some(bounds) = actor_frame.bounds else {
                continue;
            };
            if actor_frame.on_frame_fraction <= 0.0 || actor_frame.on_frame_fraction >= 0.98 {
                continue;
            }
            let entry = worst
                .entry((actor_frame.scene.clone(), actor_frame.label.clone()))
                .or_insert((1.0, bounds, frame.time_s, actor.is_text || actor.is_plot));
            if actor_frame.on_frame_fraction < entry.0 {
                *entry = (
                    actor_frame.on_frame_fraction,
                    bounds,
                    frame.time_s,
                    actor.is_text || actor.is_plot,
                );
            }
        }
    }
    for ((scene, label), (fraction, bounds, time_s, emphasis)) in worst {
        let line = source_line(facts, &scene, &label);
        out.push(RuleIssue {
            rule_id: "actor.clipped",
            severity: if emphasis {
                Severity::Warning
            } else {
                rule_severity("actor.clipped")
            },
            persistence: Persistence::Held,
            fix_hint: Some(clipped_fix(
                label.clone(),
                line,
                bounds,
                facts.target.width,
                facts.target.height,
            )),
            waived_by: None,
            scene: Some(scene.clone()),
            time_s: Some(time_s),
            actor: Some(label.clone()),
            source_line: line,
            message: format!(
                "`{label}` is {:.1}% on frame at {time_s:.2}s ({:.1}% of its bounds is clipped).",
                fraction * 100.0,
                (1.0 - fraction) * 100.0
            ),
            evidence: serde_json::json!({
                "bounds": bounds.coordinates(),
                "canvas": [facts.target.width, facts.target.height],
                "on_frame_fraction": fraction,
            }),
            suggestion: "Move or resize the actor so its bounds stay inside the canvas."
                .to_string(),
            baseline_state: None,
        });
    }
}

struct OverlapCandidate {
    time_s: f64,
    bounds_a: Box2,
    bounds_b: Box2,
    area: f64,
    ratio_a: f64,
    ratio_b: f64,
    relation: &'static str,
}

struct PairCandidate {
    label_a: String,
    label_b: String,
    candidate: OverlapCandidate,
}

fn overlap_fix(facts: &ReviewFacts, scene: &str, pair: &PairCandidate) -> FixHint {
    let bounds_a = pair.candidate.bounds_a;
    let bounds_b = pair.candidate.bounds_b;
    let overlap_x = (bounds_a.x1.min(bounds_b.x1) - bounds_a.x0.max(bounds_b.x0)).max(0.0);
    let overlap_y = (bounds_a.y1.min(bounds_b.y1) - bounds_a.y0.max(bounds_b.y0)).max(0.0);
    let (dx, dy) = if overlap_x <= overlap_y {
        let sign = if bounds_a.x0 + bounds_a.x1 <= bounds_b.x0 + bounds_b.x1 {
            -1.0
        } else {
            1.0
        };
        (sign * overlap_x, 0.0)
    } else {
        let sign = if bounds_a.y0 + bounds_a.y1 <= bounds_b.y0 + bounds_b.y1 {
            -1.0
        } else {
            1.0
        };
        (0.0, sign * overlap_y)
    };
    FixHint {
        kind: "separate_or_waive",
        target: Some(format!("{}, {}", pair.label_a, pair.label_b)),
        source_line: source_line(facts, scene, &pair.label_a),
        snippet: Some(format!(
            "// move `{}` by offset: ({dx:.0}, {dy:.0}); overlap area {:.0}px²",
            pair.label_a, pair.candidate.area
        )),
        marker: Some("// layout: allow-overlap - <reason>".to_string()),
        applicability: Some("maybe"),
    }
}

/// Largest overlap per unordered actor pair, grouped per scene into
/// `(independent, explained)` buckets.
fn collect_overlap_candidates(
    facts: &ReviewFacts,
) -> BTreeMap<String, (Vec<PairCandidate>, Vec<PairCandidate>)> {
    let mut best: BTreeMap<(String, String, String), OverlapCandidate> = BTreeMap::new();
    for frame in facts.all_frames() {
        let visible: Vec<&crate::review::facts::ActorFrameFact> = frame
            .actors
            .iter()
            .filter(|actor_frame| {
                let Some(actor) = facts.actor(&actor_frame.scene, &actor_frame.label) else {
                    return false;
                };
                actor.visual
                    && actor_frame.opacity.unwrap_or(0.0) > 0.05
                    && actor_frame.on_frame_fraction > 0.0
                    && actor_frame.bounds.is_some()
            })
            .collect();
        for (index, a) in visible.iter().enumerate() {
            for b in visible.iter().skip(index + 1) {
                if a.scene != b.scene {
                    continue;
                }
                let Some(actor_a) = facts.actor(&a.scene, &a.label) else {
                    continue;
                };
                let Some(actor_b) = facts.actor(&b.scene, &b.label) else {
                    continue;
                };
                let (Some(bounds_a), Some(bounds_b)) = (a.bounds, b.bounds) else {
                    continue;
                };
                let area_a = box_area(bounds_a);
                let area_b = box_area(bounds_b);
                if area_a <= f64::EPSILON || area_b <= f64::EPSILON {
                    continue;
                }
                let overlap = box_intersection_area(bounds_a, bounds_b);
                if overlap <= 1.0 {
                    continue;
                }
                let ratio_a = overlap / area_a;
                let ratio_b = overlap / area_b;
                if ratio_a.max(ratio_b) <= OVERLAP_RATIO_FLOOR {
                    continue;
                }
                let mut relation = overlap_relation(actor_a, actor_b, frame);
                if relation == "independent"
                    && (is_backdrop_panel_for(actor_a, bounds_a, actor_b, bounds_b, frame)
                        || is_backdrop_panel_for(actor_b, bounds_b, actor_a, bounds_a, frame))
                {
                    relation = "backdrop_panel";
                }
                let (label_a, label_b) = if a.label <= b.label {
                    (&a.label, &b.label)
                } else {
                    (&b.label, &a.label)
                };
                let key = (a.scene.clone(), label_a.clone(), label_b.clone());
                let replace = best.get(&key).is_none_or(|candidate| overlap > candidate.area);
                if replace {
                    best.insert(
                        key,
                        OverlapCandidate {
                            time_s: frame.time_s,
                            bounds_a,
                            bounds_b,
                            area: overlap,
                            ratio_a,
                            ratio_b,
                            relation,
                        },
                    );
                }
            }
        }
    }
    let mut by_scene: BTreeMap<String, (Vec<PairCandidate>, Vec<PairCandidate>)> = BTreeMap::new();
    for ((scene, label_a, label_b), candidate) in best {
        let is_independent = matches!(candidate.relation, "independent" | "layout_sibling");
        let pair = PairCandidate {
            label_a,
            label_b,
            candidate,
        };
        let entry = by_scene.entry(scene).or_default();
        if is_independent {
            entry.0.push(pair);
        } else {
            entry.1.push(pair);
        }
    }
    by_scene
}

/// Sort by descending overlap area with a stable label tie-break.
fn sort_by_area(pairs: &mut [PairCandidate]) {
    pairs.sort_by(|a, b| {
        b.candidate
            .area
            .total_cmp(&a.candidate.area)
            .then_with(|| a.label_a.cmp(&b.label_a))
            .then_with(|| a.label_b.cmp(&b.label_b))
    });
}

fn push_overlap_pair(
    facts: &ReviewFacts,
    scene: &str,
    pair: &PairCandidate,
    rule_id: &'static str,
    out: &mut Vec<RuleIssue>,
) {
    let relation = pair.candidate.relation;
    let fix_hint = (rule_id == "overlap.undeclared").then(|| overlap_fix(facts, scene, pair));
    out.push(RuleIssue {
        rule_id,
        severity: rule_severity(rule_id),
        persistence: Persistence::Held,
        fix_hint,
        waived_by: None,
        scene: Some(scene.to_string()),
        time_s: Some(pair.candidate.time_s),
        actor: Some(format!("{}, {}", pair.label_a, pair.label_b)),
        source_line: source_line(facts, scene, &pair.label_a),
        message: format!(
            "`{}` and `{}` overlap by {:.1}px² at {:.2}s ({relation}).",
            pair.label_a, pair.label_b, pair.candidate.area, pair.candidate.time_s
        ),
        evidence: serde_json::json!({
            "pair": [&pair.label_a, &pair.label_b],
            "overlap_area": pair.candidate.area,
            "ratio_a": pair.candidate.ratio_a,
            "ratio_b": pair.candidate.ratio_b,
            "bounds_a": pair.candidate.bounds_a.coordinates(),
            "bounds_b": pair.candidate.bounds_b.coordinates(),
            "relation": pair.candidate.relation,
        }),
        suggestion: "Check whether the overlap is intentional (annotation, decoration, \
                     transition); if not, move one actor or add a container."
            .to_string(),
        baseline_state: None,
    });
}

fn push_overlap_cluster(
    scene: &str,
    independent_total: usize,
    sample_pairs: Vec<[String; 2]>,
    max_time_s: f64,
    out: &mut Vec<RuleIssue>,
) {
    out.push(RuleIssue {
        rule_id: "overlap.cluster",
        severity: rule_severity("overlap.cluster"),
        persistence: Persistence::Held,
        fix_hint: None,
        waived_by: None,
        scene: Some(scene.to_string()),
        time_s: Some(max_time_s),
        actor: None,
        source_line: None,
        message: format!(
            "{independent_total} independent overlapping actor pairs in scene `{scene}`; capped to top 24 largest overlaps."
        ),
        evidence: serde_json::json!({
            "pair_count": independent_total,
            "sample_pairs": sample_pairs,
            "relation": "independent",
            "kept": 24,
        }),
        suggestion: "Organize overlapping actors with a layout container (Row/Col/Stack/Grid) or add local layout waivers (`// layout: allow-overlap`).".to_string(),
        baseline_state: None,
    });
}

pub(crate) fn rule_overlap_candidates(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    for (scene, (mut independent, mut explained)) in collect_overlap_candidates(facts) {
        let independent_total = independent.len();
        if independent_total > 24 {
            sort_by_area(&mut independent);
            let sample_pairs: Vec<[String; 2]> = independent
                .iter()
                .take(5)
                .map(|p| [p.label_a.clone(), p.label_b.clone()])
                .collect();
            independent.truncate(24);
            let max_time_s = independent.iter().map(|p| p.candidate.time_s).fold(0.0_f64, f64::max);
            for pair in &independent {
                push_overlap_pair(facts, &scene, pair, "overlap.undeclared", out);
            }
            push_overlap_cluster(&scene, independent_total, sample_pairs, max_time_s, out);
        } else {
            for pair in &independent {
                push_overlap_pair(facts, &scene, pair, "overlap.undeclared", out);
            }
        }

        // Background and non-content decoration layers overlap foreground actors by design;
        // omit them from `overlap.explained` so candidate reports stay focused on real layout pairs.
        explained.retain(|p| p.candidate.relation != "decoration_layer");
        if explained.len() > 24 {
            sort_by_area(&mut explained);
            explained.truncate(24);
        }
        for pair in &explained {
            push_overlap_pair(facts, &scene, pair, "overlap.explained", out);
        }
    }
}

pub(crate) fn overlap_relation(a: &ActorFact, b: &ActorFact, frame: &FrameFact) -> &'static str {
    if a.ancestors.contains(&b.label) || b.ancestors.contains(&a.label) {
        return "ancestor";
    }
    // Classify by Lowest Common Ancestor (LCA) so layout siblings inside a
    // Row/Col/Grid still report as `layout_sibling` even when wrapped inside an
    // outer Stack or Group.
    if let Some((lca_label, lca_type)) =
        a.ancestor_types.iter().find(|(label, _)| b.ancestors.contains(label))
    {
        if let Some(layout) = animatix_core::caps::LayoutKind::from_type_name(lca_type) {
            return if layout.is_flow() {
                "layout_sibling"
            } else {
                "same_stack"
            };
        }
        if animatix_core::builtins::caps_for_type(lca_type).is_some_and(|caps| caps.is_group_like())
        {
            return "same_group";
        }
        return if a.effect_scope_ancestors.contains(lca_label) {
            "same_stack"
        } else {
            "same_group"
        };
    }
    if a.stack_ancestors.iter().any(|stack| b.stack_ancestors.contains(stack)) {
        return "same_stack";
    }
    if a.parent.is_some() && a.parent == b.parent && (a.parent_is_stack || b.parent_is_stack) {
        return "same_stack";
    }
    if a.effect_scope_ancestors
        .iter()
        .any(|scope| b.effect_scope_ancestors.contains(scope))
    {
        // One Filter scope composites its children as a unit.
        return "same_stack";
    }
    if a.group_ancestors.iter().any(|group| b.group_ancestors.contains(group)) {
        return "same_group";
    }
    if a.is_callout || b.is_callout {
        return "callout_target";
    }
    if a.is_legend || b.is_legend {
        return "legend_host";
    }
    if a.in_stack && (b.is_non_content || b.is_background) {
        return "stack_layer";
    }
    if b.in_stack && (a.is_non_content || a.is_background) {
        return "stack_layer";
    }
    if a.is_non_content || a.is_background || b.is_non_content || b.is_background {
        return "decoration_layer";
    }
    if frame.scene.contains(" -> ") {
        return "during_transition";
    }
    if a.label.contains('.')
        || b.label.contains('.')
        || (a.source_line.is_none() && b.source_line.is_none())
    {
        return "generated_batch";
    }
    "independent"
}

fn is_painted_before(host: &ActorFact, guest: &ActorFact, frame: &FrameFact) -> bool {
    if !frame.draw_order.is_empty() {
        let host_pos = frame
            .draw_order
            .iter()
            .position(|(scene, label)| scene == &host.scene && label == &host.label);
        let guest_pos = frame
            .draw_order
            .iter()
            .position(|(scene, label)| scene == &guest.scene && label == &guest.label);
        if let (Some(h), Some(g)) = (host_pos, guest_pos) {
            return h < g;
        }
    }
    if host.entity_index != guest.entity_index {
        return host.entity_index < guest.entity_index;
    }
    let host_pos = frame
        .actors
        .iter()
        .position(|af| af.scene == host.scene && af.label == host.label);
    let guest_pos = frame
        .actors
        .iter()
        .position(|af| af.scene == guest.scene && af.label == guest.label);
    matches!((host_pos, guest_pos), (Some(h), Some(g)) if h < g)
}

fn nonzero_extent_box(bounds: Box2) -> Box2 {
    let (x0, x1) = if (bounds.x1 - bounds.x0).abs() < 1.0 {
        let mid = (bounds.x0 + bounds.x1) * 0.5;
        (mid - 0.5, mid + 0.5)
    } else {
        (bounds.x0, bounds.x1)
    };
    let (y0, y1) = if (bounds.y1 - bounds.y0).abs() < 1.0 {
        let mid = (bounds.y0 + bounds.y1) * 0.5;
        (mid - 0.5, mid + 0.5)
    } else {
        (bounds.y0, bounds.y1)
    };
    Box2::new(x0, y0, x1, y1)
}

/// Returns `true` when `host` is a lower-z-order panel/card backdrop enclosing `guest`.
pub(crate) fn is_backdrop_panel_for(
    host: &ActorFact,
    host_bounds: Box2,
    guest: &ActorFact,
    guest_bounds: Box2,
    frame: &FrameFact,
) -> bool {
    const MIN_PANEL_AREA_PX2: f64 = 10_000.0;
    const MIN_AREA_RATIO: f64 = 2.5;
    const MIN_CONTAINMENT_RATIO: f64 = 0.85;

    if !matches!(host.category, ActorCategory::Shape | ActorCategory::Container)
        || host.is_text
        || host.is_connector
        || host.is_plot
    {
        return false;
    }
    let host_area = box_area(host_bounds);
    let eff_guest = nonzero_extent_box(guest_bounds);
    let guest_area = box_area(eff_guest);
    if host_area < MIN_PANEL_AREA_PX2
        || guest_area <= f64::EPSILON
        || host_area < guest_area * MIN_AREA_RATIO
    {
        return false;
    }
    let overlap = box_intersection_area(host_bounds, eff_guest);
    if overlap / guest_area < MIN_CONTAINMENT_RATIO {
        return false;
    }
    is_painted_before(host, guest, frame)
}

pub(crate) fn box_area(bounds: Box2) -> f64 {
    (bounds.x1 - bounds.x0).max(0.0) * (bounds.y1 - bounds.y0).max(0.0)
}

pub(crate) fn box_intersection_area(a: Box2, b: Box2) -> f64 {
    let width = (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0.0);
    let height = (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0.0);
    width * height
}

fn clipped_fix(
    label: String,
    line: Option<usize>,
    bounds: Box2,
    width: u32,
    height: u32,
) -> FixHint {
    let canvas_width = f64::from(width);
    let canvas_height = f64::from(height);
    let mut overflow = Vec::new();
    if bounds.x0 < 0.0 {
        overflow.push(format!("left +{:.0}px", -bounds.x0));
    }
    if bounds.y0 < 0.0 {
        overflow.push(format!("top +{:.0}px", -bounds.y0));
    }
    if bounds.x1 > canvas_width {
        overflow.push(format!("right +{:.0}px", bounds.x1 - canvas_width));
    }
    if bounds.y1 > canvas_height {
        overflow.push(format!("bottom +{:.0}px", bounds.y1 - canvas_height));
    }
    let direction = if overflow.is_empty() {
        "outside the canvas".to_string()
    } else {
        overflow.join(", ")
    };
    FixHint {
        kind: "reposition",
        target: Some(label.clone()),
        source_line: line,
        snippet: Some(format!(
            "// `{label}` clips {direction}; pull it inside or check camera.zoom"
        )),
        marker: None,
        applicability: Some("maybe"),
    }
}

pub(crate) fn rule_text_overflow(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    struct Candidate {
        time_s: f64,
        measured: f32,
        max_width: f32,
        text_box_height: f64,
        overflow: String,
    }
    let mut worst: BTreeMap<(String, String), Candidate> = BTreeMap::new();
    for frame in facts.all_frames() {
        for actor_frame in &frame.actors {
            let Some(actor) = facts.actor(&actor_frame.scene, &actor_frame.label) else {
                continue;
            };
            if !actor.is_text {
                continue;
            }
            let (Some(max_width), Some(measured)) =
                (actor_frame.text_max_width, actor_frame.measured_text_width)
            else {
                continue;
            };
            if max_width <= 0.0 || measured <= max_width * 1.02 + 1.0 {
                continue;
            }
            let overflow = actor_frame.text_overflow.clone().unwrap_or_else(|| "visible".into());
            let text_box_height =
                actor_frame.bounds.map(|bounds| (bounds.y1 - bounds.y0).max(0.0)).unwrap_or(0.0);
            let key = (actor_frame.scene.clone(), actor_frame.label.clone());
            let replace = worst.get(&key).is_none_or(|candidate| {
                measured / max_width > candidate.measured / candidate.max_width
            });
            if replace {
                worst.insert(
                    key,
                    Candidate {
                        time_s: frame.time_s,
                        measured,
                        max_width,
                        text_box_height,
                        overflow,
                    },
                );
            }
        }
    }
    for ((scene, label), candidate) in worst {
        out.push(RuleIssue {
            rule_id: "text.overflow",
            severity: if candidate.overflow == "visible" {
                rule_severity("text.overflow")
            } else {
                Severity::Info
            },
            persistence: Persistence::Held,
            fix_hint: Some(FixHint {
                kind: "resize_or_wrap",
                target: Some(label.clone()),
                source_line: source_line(facts, &scene, &label),
                snippet: Some(format!(
                    "// text box {:.1}x{:.1}px exceeds text_max_width {:.1}px by {:.1}px \
                     horizontally; raise text_max_width to at least {:.0}, reduce font_size, \
                     shorten the text, or widen the container",
                    candidate.measured,
                    candidate.text_box_height,
                    candidate.max_width,
                    candidate.measured - candidate.max_width,
                    candidate.measured.ceil()
                )),
                marker: None,
                applicability: Some("maybe"),
            }),
            waived_by: None,
            scene: Some(scene.clone()),
            time_s: Some(candidate.time_s),
            actor: Some(label.clone()),
            source_line: source_line(facts, &scene, &label),
            message: format!(
                "`{label}` measures {:.1}px wide against text_max_width {:.1}px \
                 (overflow: {}).",
                candidate.measured, candidate.max_width, candidate.overflow
            ),
            evidence: serde_json::json!({
                "measured_width": candidate.measured,
                "text_box_width_px": candidate.measured,
                "text_box_height_px": candidate.text_box_height,
                "text_max_width": candidate.max_width,
                "overflow_px": candidate.measured - candidate.max_width,
                "overflow": candidate.overflow,
            }),
            suggestion: format!(
                "Raise `text_max_width` to at least {:.0}px, reduce `font_size`, shorten the \
                 text, or widen the container; `overflow: ellipsis` can cap visible text.",
                candidate.measured.ceil()
            ),
            baseline_state: None,
        });
    }
}

pub(crate) fn rule_entrance_not_visible(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    for action in &facts.actions {
        if action.category != animatix::timeline::ActionCategory::Entrance {
            continue;
        }
        let after_s = action.start_s + action.duration_s;
        for target in &action.targets {
            let actor = facts.actor(&action.scene, target);
            if target.contains("__")
                || actor.is_some_and(|actor| actor.is_non_content || actor.is_background)
            {
                continue;
            }
            let Some(frame) = facts
                .frames
                .iter()
                .chain(facts.probe_frames.iter())
                .filter(|frame| {
                    frame.time_s + 0.005 >= after_s
                        && facts.actor_frame(frame, &action.scene, target).is_some()
                })
                .min_by(|a, b| a.time_s.total_cmp(&b.time_s))
            else {
                continue;
            };
            // `delay` and easing are not part of `start_s + duration_s`, so a
            // correctly authored entrance can still be invisible at that exact
            // instant. Only report actors that never become visible at or after
            // the entrance.
            let became_visible = facts
                .frames
                .iter()
                .chain(facts.probe_frames.iter())
                .filter(|candidate| candidate.time_s + 0.005 >= after_s)
                .any(|candidate| {
                    facts.actor_frame(candidate, &action.scene, target).is_some_and(|actor_frame| {
                        actor_frame.opacity.unwrap_or(0.0) > 0.01
                            && actor_frame.bounds.is_some()
                            && actor_frame.padded_on_frame_fraction > 0.0
                    })
                });
            if became_visible {
                continue;
            }
            let Some(actor_frame) = facts.actor_frame(frame, &action.scene, target) else {
                continue;
            };
            let opacity = actor_frame.opacity.unwrap_or(0.0);
            let line = source_line(facts, &action.scene, target);
            out.push(RuleIssue {
                rule_id: "entrance.not-visible",
                severity: rule_severity("entrance.not-visible"),
                persistence: Persistence::Held,
                fix_hint: Some(FixHint {
                    kind: "adjust_timing",
                    target: Some(target.clone()),
                    source_line: line,
                    snippet: Some(format!(
                        "// `{}` ends at {:.2}s; check parent opacity or extend the entrance",
                        action.verb, after_s
                    )),
                    marker: None,
                    applicability: Some("maybe"),
                }),
                waived_by: None,
                scene: Some(action.scene.clone()),
                time_s: Some(frame.time_s),
                actor: Some(target.clone()),
                source_line: line,
                message: format!(
                    "`{target}` is still not visible at {:.2}s after `{}` (opacity {:.2}).",
                    frame.time_s, action.verb, opacity
                ),
                evidence: serde_json::json!({
                    "verb": action.verb,
                    "start_s": action.start_s,
                    "duration_s": action.duration_s,
                    "probe_time_s": frame.time_s,
                    "opacity": opacity,
                    "bounds": actor_frame.bounds.map(Box2::coordinates),
                    "on_frame_fraction": actor_frame.on_frame_fraction,
                }),
                suggestion: "Extend the entrance, raise its end opacity, or move the actor on \
                             frame before the entrance ends."
                    .to_string(),
                baseline_state: None,
            });
        }
    }
}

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
            if host_label.contains("__") {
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
                    && !a.label.contains("__")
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
                    actor: Some(guest.label.clone()),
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

pub(crate) fn rule_keyframe_redundant(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    for fact in facts.redundant_keyframes.iter().take(40) {
        out.push(RuleIssue {
            rule_id: "keyframe.redundant",
            severity: rule_severity("keyframe.redundant"),
            persistence: Persistence::Held,
            fix_hint: None,
            waived_by: None,
            scene: Some(fact.scene.clone()),
            time_s: Some(fact.time_s),
            actor: Some(fact.label.clone()),
            source_line: source_line(facts, &fact.scene, &fact.label),
            message: format!(
                "`{}` keyframe at {:.2}s repeats the value from {:.2}s (property `{}`).",
                fact.label, fact.time_s, fact.previous_time_s, fact.property
            ),
            evidence: serde_json::json!({
                "property": fact.property,
                "previous_time_s": fact.previous_time_s,
                "time_s": fact.time_s,
            }),
            suggestion: "Remove the redundant keyframe or change its value.".to_string(),
            baseline_state: None,
        });
    }
}
