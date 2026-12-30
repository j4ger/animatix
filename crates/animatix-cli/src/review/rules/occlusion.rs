use std::collections::BTreeMap;

use animatix::timeline::ActorCategory;

use super::source_line;
use super::structural::{box_area, box_intersection_area};
use crate::frame_source::Box2;
use crate::review::facts::ReviewFacts;
use crate::review::rule_meta::rule_severity;
use crate::review::types::{FixHint, Persistence, RuleIssue};

const MIN_TEXT_OPACITY: f32 = 0.2;
const MIN_OCCLUDER_OPACITY: f32 = 0.8;
const MIN_OCCLUDER_FILL_ALPHA: f32 = 0.8;
const MIN_OCCLUSION_COVERAGE: f64 = 0.90;

struct StructuralOcclusionHit {
    time_s: f64,
    coverage: f64,
    text_bounds: Box2,
    occ_bounds: Box2,
    text_draw_index: usize,
    occ_draw_index: usize,
    occ_opacity: f32,
    occ_fill_alpha: f32,
}

/// Fast/visual-tier structural occlusion check: catches visible 2D `Text`/`Math`
/// actors completely covered by a later-drawn opaque shape (most commonly when
/// delayed text is declared before `#0s` while its card `Rect` is declared in `#0s`).
pub(crate) fn rule_text_occluded_structural(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    let mut worst: BTreeMap<(String, String, String), StructuralOcclusionHit> = BTreeMap::new();
    let mut visible_frames: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut occluded_frames: BTreeMap<(String, String, String), usize> = BTreeMap::new();

    for frame in facts.all_frames() {
        if frame.scope.is_transition() || frame.draw_order.is_empty() {
            continue;
        }
        let draw_index: BTreeMap<(&str, &str), usize> = frame
            .draw_order
            .iter()
            .enumerate()
            .map(|(idx, (scene, label))| ((scene.as_str(), label.as_str()), idx))
            .collect();

        for text_frame in &frame.actors {
            let Some(text_actor) = facts.actor(&text_frame.scene, &text_frame.label) else {
                continue;
            };
            if !text_actor.is_text
                || text_actor.in_space3d
                || text_actor.is_non_content
                || text_actor.is_background
            {
                continue;
            }
            if !matches!(
                text_frame.opacity.unwrap_or(0.0).partial_cmp(&MIN_TEXT_OPACITY),
                Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
            ) || text_frame.on_frame_fraction.partial_cmp(&0.0)
                != Some(std::cmp::Ordering::Greater)
            {
                continue;
            }
            let Some(text_bounds) = text_frame.bounds else {
                continue;
            };
            let text_area = box_area(text_bounds);
            if !text_area.is_finite() || text_area <= 1.0 {
                continue;
            }
            let Some(&text_draw_index) =
                draw_index.get(&(text_frame.scene.as_str(), text_frame.label.as_str()))
            else {
                continue;
            };

            let text_key = (text_frame.scene.clone(), text_frame.label.clone());
            *visible_frames.entry(text_key).or_insert(0) += 1;
            let mut frame_occluders = std::collections::BTreeSet::new();

            for occ_frame in &frame.actors {
                if occ_frame.scene != text_frame.scene || occ_frame.label == text_frame.label {
                    continue;
                }
                let Some(&occ_draw_index) =
                    draw_index.get(&(occ_frame.scene.as_str(), occ_frame.label.as_str()))
                else {
                    continue;
                };
                if occ_draw_index <= text_draw_index {
                    continue;
                }
                let Some(occ_actor) = facts.actor(&occ_frame.scene, &occ_frame.label) else {
                    continue;
                };
                let is_surface_container =
                    occ_actor.is_group_like || occ_actor.category == ActorCategory::Container;
                if (!occ_actor.visual && !is_surface_container)
                    || occ_actor.is_text
                    || occ_actor.is_effect_scope
                    || occ_actor.in_space3d
                    || occ_actor.is_connector
                    || (!is_surface_container && occ_actor.category != ActorCategory::Shape)
                {
                    continue;
                }
                if text_actor.ancestors.contains(&occ_actor.label)
                    || occ_actor.ancestors.contains(&text_actor.label)
                {
                    continue;
                }
                let occ_opacity = occ_frame.opacity.unwrap_or(0.0);
                let occ_fill_alpha = occ_frame.fill_alpha.unwrap_or(0.0);
                if !matches!(
                    occ_opacity.partial_cmp(&MIN_OCCLUDER_OPACITY),
                    Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
                ) || !matches!(
                    occ_fill_alpha.partial_cmp(&MIN_OCCLUDER_FILL_ALPHA),
                    Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
                ) {
                    continue;
                }
                let Some(occ_bounds) = occ_frame.bounds else {
                    continue;
                };
                let coverage = box_intersection_area(text_bounds, occ_bounds) / text_area;
                if !coverage.is_finite() || coverage < MIN_OCCLUSION_COVERAGE {
                    continue;
                }

                let key =
                    (text_frame.scene.clone(), text_frame.label.clone(), occ_frame.label.clone());
                frame_occluders.insert(key.clone());
                let replace = worst.get(&key).is_none_or(|prev| coverage > prev.coverage);
                if replace {
                    worst.insert(
                        key,
                        StructuralOcclusionHit {
                            time_s: frame.time_s,
                            coverage,
                            text_bounds,
                            occ_bounds,
                            text_draw_index,
                            occ_draw_index,
                            occ_opacity,
                            occ_fill_alpha,
                        },
                    );
                }
            }
            for occ_key in frame_occluders {
                *occluded_frames.entry(occ_key).or_insert(0) += 1;
            }
        }
    }

    for ((scene, label, occluder), hit) in worst {
        let vis = visible_frames.get(&(scene.clone(), label.clone())).copied().unwrap_or(0);
        let occ = occluded_frames
            .get(&(scene.clone(), label.clone(), occluder.clone()))
            .copied()
            .unwrap_or(0);
        if vis == 0 || occ < vis {
            continue;
        }
        let line = source_line(facts, &scene, &label);
        out.push(RuleIssue {
            rule_id: "text.occluded",
            severity: rule_severity("text.occluded"),
            persistence: Persistence::Held,
            fix_hint: Some(FixHint {
                kind: "reposition_or_zorder",
                target: Some(label.clone()),
                source_line: line,
                snippet: Some(format!(
                    "declare `{label}` after `{occluder}` with `opacity: 0`, or move it outside `{occluder}`"
                )),
                marker: Some("// layout: allow-occlusion - <reason>".to_string()),
                applicability: Some("maybe"),
            }),
            waived_by: None,
            scene: Some(scene.clone()),
            time_s: Some(hit.time_s),
            actors: vec![label.clone()],
            source_line: line,
            message: format!(
                "`{label}` is occluded by later-drawn opaque shape `{occluder}` ({:.1}% covered at {:.2}s); \
                 it may be declared before an opaque card in `#0s` — move it after `{occluder}` with `opacity: 0`.",
                hit.coverage * 100.0,
                hit.time_s
            ),
            evidence: serde_json::json!({
                "occluder": occluder,
                "coverage": hit.coverage,
                "bounds": hit.text_bounds.coordinates(),
                "bounds_a": hit.text_bounds.coordinates(),
                "bounds_b": hit.occ_bounds.coordinates(),
                "text_draw_index": hit.text_draw_index,
                "occluder_draw_index": hit.occ_draw_index,
                "occluder_opacity": hit.occ_opacity,
                "occluder_fill_alpha": hit.occ_fill_alpha,
                "source": "structural",
            }),
            suggestion: format!(
                "Move `{label}` after `{occluder}` (with `opacity: 0` if revealed later), \
                 or make `{occluder}` unfilled/transparent."
            ),
            baseline_state: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::review::markers::MarkerSet;
    use crate::review::rule_meta::AuditTier;
    use crate::review::rules::evaluate;
    use crate::review::types::{Policy, Severity};

    fn eval_source(source: &str, times: Vec<f64>) -> Vec<crate::review::types::RuleIssue> {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("scene.amx");
        std::fs::write(&path, source).expect("write scene");
        let (target, diagnostics) =
            crate::build::try_load_and_build(&path, &crate::build::BuildOverrides::default())
                .expect("build");
        assert!(
            !diagnostics.iter().any(|d| d.is_error()),
            "unexpected build errors: {diagnostics:?}"
        );
        let dimensions = target.canvas_dimensions();
        let facts =
            crate::review::facts::collect_facts(&target, dimensions, times, &diagnostics, None)
                .expect("collect facts");
        evaluate(&facts, &MarkerSet::default(), Policy::Default, None, AuditTier::Fast).issues
    }

    #[test]
    fn text_occluded_fires_for_pre_zero_text_behind_opaque_card() {
        let source = r#"
config { canvas_size: (480, 270), duration: 2 }
label: Text, at: (240, 135), text: "HIDDEN", font_size: 28, color: hex_color("ffffff")
#0s
scene.background_color = hex_color("101828")
card: Rect, at: (240, 135), size: (260, 100), color: hex_color("1e293b")
#0.5s
fade_in(target: label, duration: 300ms)
#2s
"#;
        let issues = eval_source(source, vec![0.0, 1.0, 2.0]);
        let occluded = issues
            .iter()
            .find(|issue| {
                issue.rule_id == "text.occluded"
                    && issue.actor_display().as_deref() == Some("label")
            })
            .expect("expected text.occluded warning for pre-#0s text covered by #0s card");
        assert_eq!(occluded.severity, Severity::Warning);
        assert!(
            occluded.message.contains("card") && occluded.message.contains("#0s"),
            "unexpected message: {}",
            occluded.message
        );
    }

    #[test]
    fn text_occluded_does_not_fire_when_text_declared_after_card() {
        let source = r#"
config { canvas_size: (480, 270), duration: 2 }
#0s
scene.background_color = hex_color("101828")
card: Rect, at: (240, 135), size: (260, 100), color: hex_color("1e293b")
label: Text, at: (240, 135), text: "VISIBLE", font_size: 28, color: hex_color("ffffff"), opacity: 0
#0.5s
fade_in(target: label, duration: 300ms)
#2s
"#;
        let issues = eval_source(source, vec![0.0, 1.0, 2.0]);
        assert!(
            !issues.iter().any(|issue| issue.rule_id == "text.occluded"),
            "did not expect text.occluded when text is declared after card: {issues:?}"
        );
    }

    #[test]
    fn text_occluded_does_not_fire_for_hollow_stroked_rect() {
        let source = r#"
config { canvas_size: (480, 270), duration: 2 }
label: Text, at: (240, 135), text: "FRAMED", font_size: 28, color: hex_color("ffffff")
#0s
scene.background_color = hex_color("101828")
frame: Rect, at: (240, 135), size: (260, 100), stroke: hex_color("e9d4a8"), stroke_width: 2, fill_opacity: 0
#0.5s
fade_in(target: label, duration: 300ms)
#2s
"#;
        let issues = eval_source(source, vec![0.0, 1.0, 2.0]);
        assert!(
            !issues.iter().any(|issue| issue.rule_id == "text.occluded"),
            "did not expect text.occluded for hollow stroked rect: {issues:?}"
        );
    }

    #[test]
    fn text_occluded_ignores_transient_occlusion_when_text_is_visible_on_other_frames() {
        let source = r#"
config { canvas_size: (480, 270), duration: 2 }
#0s
scene.background_color = hex_color("101828")
label: Text, at: (240, 135), text: "SIGN", font_size: 28, color: hex_color("ffffff")
canopy: Rect, at: (40, 135), size: (180, 100), color: hex_color("1e293b")
#1s
canopy.at = (240, 135) [0.4s]
#2s
"#;
        let issues = eval_source(source, vec![0.0, 1.5, 2.0]);
        assert!(
            !issues.iter().any(|issue| issue.rule_id == "text.occluded"),
            "did not expect text.occluded when text is cleanly visible before transient occlusion: {issues:?}"
        );
    }

    #[test]
    fn text_occluded_fires_for_opaque_backdrop_group_container() {
        let source = r#"
config { canvas_size: (480, 270), duration: 2 }
#0s
scene.background_color = hex_color("101828")
label: Text, at: (240, 135), text: "COVERED", font_size: 28, color: hex_color("ffffff")
panel: Col, at: (240, 135), anchor: center, backdrop: true, backdrop_padding: (40, 30), backdrop_color: hex_color("1e293b") {
    inner: Text, text: "FRONT CARD TEXT", font_size: 28, color: hex_color("f8fafc")
}
#2s
"#;
        let issues = eval_source(source, vec![0.0, 1.0, 2.0]);
        let occluded = issues
            .iter()
            .find(|issue| {
                issue.rule_id == "text.occluded"
                    && issue.actor_display().as_deref() == Some("label")
            })
            .expect("expected text.occluded warning when opaque backdrop Col covers earlier Text");
        assert_eq!(occluded.severity, Severity::Warning);
        assert!(
            occluded.message.contains("panel"),
            "expected occluder `panel` in message: {}",
            occluded.message
        );
    }

    #[test]
    fn text_occluded_ignores_transparent_group_without_backdrop() {
        let source = r#"
config { canvas_size: (480, 270), duration: 2 }
#0s
scene.background_color = hex_color("101828")
label: Text, at: (240, 135), text: "VISIBLE", font_size: 28, color: hex_color("ffffff")
overlay: Group, at: (240, 135) {
    badge: Rect, at: (160, 0), size: (20, 20), color: hex_color("38bdf8")
}
#2s
"#;
        let issues = eval_source(source, vec![0.0, 1.0, 2.0]);
        assert!(
            !issues.iter().any(|issue| issue.rule_id == "text.occluded"),
            "did not expect text.occluded for transparent Group without backdrop: {issues:?}"
        );
    }
}
