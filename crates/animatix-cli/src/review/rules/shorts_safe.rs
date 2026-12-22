//! Platform UI safe-area checks for portrait short-form video exports.

use super::source_line;
use crate::review::facts::ReviewFacts;
use crate::review::rule_meta::rule_severity;
use crate::review::types::{Persistence, RuleIssue};

const MIN_VISIBLE_OPACITY: f32 = 0.05;
const RIGHT_RAIL_X_FRAC: f64 = 0.84;
const RIGHT_RAIL_Y_MIN_FRAC: f64 = 0.35;
const RIGHT_RAIL_Y_MAX_FRAC: f64 = 0.88;
const BOTTOM_ZONE_Y_FRAC: f64 = 0.86;

/// Flag visible `Text` and `Captions` actors whose bounds intrude on the
/// standard portrait short-form right action rail or bottom caption/scrub zone.
pub(crate) fn rule_shorts_safe_area(facts: &ReviewFacts, issues: &mut Vec<RuleIssue>) {
    let w = f64::from(facts.target.width);
    let h = f64::from(facts.target.height);
    if h <= w || w <= 0.0 || h <= 0.0 {
        return;
    }

    let rail_x = RIGHT_RAIL_X_FRAC * w;
    let rail_y_min = RIGHT_RAIL_Y_MIN_FRAC * h;
    let rail_y_max = RIGHT_RAIL_Y_MAX_FRAC * h;
    let bottom_y = BOTTOM_ZONE_Y_FRAC * h;

    let mut reported = std::collections::BTreeSet::new();
    for frame in &facts.frames {
        for frame_actor in &frame.actors {
            let Some(fact) = facts.actor(&frame_actor.scene, &frame_actor.label) else {
                continue;
            };
            if fact.is_non_content || fact.is_background {
                continue;
            }
            let is_caption_or_text =
                fact.is_text || matches!(fact.actor_type.as_str(), "Text" | "Captions");
            if !is_caption_or_text {
                continue;
            }
            if frame_actor.opacity.unwrap_or(1.0).partial_cmp(&MIN_VISIBLE_OPACITY)
                != Some(std::cmp::Ordering::Greater)
            {
                continue;
            }
            let Some(bounds) = frame_actor.bounds else {
                continue;
            };

            let hits_right_rail =
                bounds.x1 > rail_x && bounds.y1 > rail_y_min && bounds.y0 < rail_y_max;
            let hits_bottom = bounds.y1 > bottom_y;
            if !hits_right_rail && !hits_bottom {
                continue;
            }

            let zone = match (hits_right_rail, hits_bottom) {
                (true, true) => "right-rail+bottom-chrome",
                (true, false) => "right-rail",
                (false, true) => "bottom-chrome",
                (false, false) => unreachable!(),
            };
            if !reported.insert((frame_actor.scene.clone(), frame_actor.label.clone(), zone)) {
                continue;
            }

            issues.push(RuleIssue {
                rule_id: "layout.platform-safe-area",
                severity: rule_severity("layout.platform-safe-area"),
                persistence: Persistence::Held,
                scene: Some(frame_actor.scene.clone()),
                time_s: Some(frame.time_s),
                actor: Some(frame_actor.label.clone()),
                source_line: source_line(facts, &frame_actor.scene, &frame_actor.label),
                message: format!(
                    "`{}` intrudes on the portrait {zone} UI chrome zone on a {}×{} canvas.",
                    frame_actor.label, facts.target.width, facts.target.height
                ),
                evidence: serde_json::json!({
                    "zone": zone,
                    "canvas": [facts.target.width, facts.target.height],
                    "bounds": bounds.coordinates(),
                    "right_rail_x": rail_x,
                    "bottom_zone_y": bottom_y,
                }),
                fix_hint: None,
                waived_by: None,
                suggestion:
                    "Keep visible Text/Captions left of 84% width (35%–88% height) and above 86% height on portrait exports."
                        .to_string(),
                baseline_state: None,
            });
        }
    }
}
