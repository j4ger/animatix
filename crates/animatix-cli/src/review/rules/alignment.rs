//! Platform-agnostic geometric centering/alignment drift check.
//!
//! Flags visible solo focal blocks that span the canvas centerline and sit away
//! from both canvas edges (so they read as intended to be horizontally centered),
//! yet drift noticeably off the horizontal center axis.

use std::collections::BTreeMap;

use super::source_line;
use crate::frame_source::Box2;
use crate::review::facts::{ActorFact, ReviewFacts};
use crate::review::rule_meta::rule_severity;
use crate::review::types::{Persistence, Policy, RuleIssue};

const MIN_VISIBLE_OPACITY: f32 = 0.15;
const MIN_WIDTH_FRAC: f64 = 0.35;
const MAX_WIDTH_FRAC: f64 = 0.90;
const MIN_EDGE_MARGIN_FRAC: f64 = 0.06;
const MIN_DRIFT_FRAC: f64 = 0.025;
const MAX_DRIFT_FRAC: f64 = 0.14;
const SIBLING_Y_OVERLAP_FRAC: f64 = 0.25;

struct DriftCandidate {
    scene: String,
    actor: String,
    time_s: f64,
    drift_px: f64,
    drift_frac: f64,
    actor_cx: f64,
    canvas_cx: f64,
    left_margin: f64,
    right_margin: f64,
    bounds: Box2,
}

fn is_ancestor_or_descendant(a: &ActorFact, b: &ActorFact) -> bool {
    a.label == b.label
        || a.ancestors.iter().any(|anc| anc == &b.label)
        || b.ancestors.iter().any(|anc| anc == &a.label)
}

fn shares_horizontal_band(a: Box2, b: Box2) -> bool {
    let overlap_y = (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0.0);
    let min_h = (a.y1 - a.y0).min(b.y1 - b.y0);
    min_h > 0.0 && overlap_y > min_h * SIBLING_Y_OVERLAP_FRAC
}

/// Detect horizontal centering drift on solo wide visual blocks without any
/// platform-specific chrome assumptions.
///
/// Skipped under `Policy::Shorts`, where templates intentionally offset content
/// left to clear the portrait right action rail.
pub(crate) fn rule_alignment_drift(
    facts: &ReviewFacts,
    policy: Policy,
    issues: &mut Vec<RuleIssue>,
) {
    if policy == Policy::Shorts {
        return;
    }
    let w = f64::from(facts.target.width);
    let h = f64::from(facts.target.height);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let canvas_cx = w * 0.5;
    let mut worst: BTreeMap<(String, String), DriftCandidate> = BTreeMap::new();

    for frame in &facts.frames {
        let visible: Vec<(&ActorFact, Box2)> = frame
            .actors
            .iter()
            .filter_map(|fa| {
                let fact = facts.actor(&fa.scene, &fa.label)?;
                if !fact.visual
                    || fact.is_background
                    || fact.is_non_content
                    || fact.actor_type == "Emitter"
                {
                    return None;
                }
                if fa.opacity.unwrap_or(1.0).partial_cmp(&MIN_VISIBLE_OPACITY)
                    != Some(std::cmp::Ordering::Greater)
                    || fa.on_frame_fraction.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
                {
                    return None;
                }
                let bounds = fa.bounds?;
                let bw = bounds.x1 - bounds.x0;
                let bh = bounds.y1 - bounds.y0;
                (bw > 0.0 && bh > 0.0).then_some((fact, bounds))
            })
            .collect();

        for &(fact, bounds) in &visible {
            let bw = bounds.x1 - bounds.x0;
            let width_frac = bw / w;
            if !(MIN_WIDTH_FRAC..=MAX_WIDTH_FRAC).contains(&width_frac) {
                continue;
            }
            if !(bounds.x0 < canvas_cx && bounds.x1 > canvas_cx) {
                continue;
            }
            let left_margin = bounds.x0;
            let right_margin = w - bounds.x1;
            if left_margin <= w * MIN_EDGE_MARGIN_FRAC || right_margin <= w * MIN_EDGE_MARGIN_FRAC {
                continue;
            }
            let actor_cx = (bounds.x0 + bounds.x1) * 0.5;
            let drift_px = (actor_cx - canvas_cx).abs();
            let drift_frac = drift_px / w;
            if !(MIN_DRIFT_FRAC..MAX_DRIFT_FRAC).contains(&drift_frac) {
                continue;
            }

            // Skip if another unrelated visible actor shares the same horizontal band
            // (e.g., side-by-side split panes or multi-column rows).
            let has_side_by_side_sibling = visible.iter().any(|&(other, other_bounds)| {
                !is_ancestor_or_descendant(fact, other)
                    && shares_horizontal_band(bounds, other_bounds)
            });
            if has_side_by_side_sibling {
                continue;
            }

            let key = (fact.scene.clone(), fact.label.clone());
            let replace = worst.get(&key).is_none_or(|prev| drift_px > prev.drift_px);
            if replace {
                worst.insert(
                    key,
                    DriftCandidate {
                        scene: fact.scene.clone(),
                        actor: fact.label.clone(),
                        time_s: frame.time_s,
                        drift_px,
                        drift_frac,
                        actor_cx,
                        canvas_cx,
                        left_margin,
                        right_margin,
                        bounds,
                    },
                );
            }
        }
    }

    for cand in worst.into_values() {
        let dir = if cand.actor_cx < cand.canvas_cx {
            "left"
        } else {
            "right"
        };
        issues.push(RuleIssue {
            rule_id: "layout.alignment-drift",
            severity: rule_severity("layout.alignment-drift"),
            persistence: Persistence::Held,
            scene: Some(cand.scene.clone()),
            time_s: Some(cand.time_s),
            actor: Some(cand.actor.clone()),
            source_line: source_line(facts, &cand.scene, &cand.actor),
            message: format!(
                "`{}` sits {:.1}px ({:.1}% of canvas width) {dir} of horizontal center on a {}×{} canvas.",
                cand.actor,
                cand.drift_px,
                cand.drift_frac * 100.0,
                facts.target.width,
                facts.target.height
            ),
            evidence: serde_json::json!({
                "canvas": [facts.target.width, facts.target.height],
                "canvas_center_x": cand.canvas_cx,
                "actor_center_x": cand.actor_cx,
                "drift_px": cand.drift_px,
                "drift_frac": cand.drift_frac,
                "left_margin": cand.left_margin,
                "right_margin": cand.right_margin,
                "bounds": cand.bounds.coordinates(),
            }),
            fix_hint: None,
            waived_by: None,
            suggestion: "Center the block symmetrically at `w / 2` (or waive if an asymmetric offset is intentional)."
                .to_string(),
            baseline_state: None,
        });
    }
}
