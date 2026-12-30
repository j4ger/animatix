//! Redundant consecutive-keyframe detection and unit tests for [`super::ReviewFacts`].

use animatix::composition::BuildTarget;
use animatix::timeline::{PROPERTY_REGISTRY, PropertyValue};

use super::RedundantKeyframeFact;

const fn verified_property_name(name: &'static str) -> &'static str {
    let _ = animatix_core::property::const_descriptor_id(name);
    name
}

/// Properties whose repeated equal keyframes are worth an informational note,
/// each verified at compile time against [`animatix_core::property::PROPERTY_DESCRIPTORS`].
const AUDITED_KEYFRAME_PROPERTIES: &[&str] = &[
    verified_property_name("opacity"),
    verified_property_name("position"),
    verified_property_name("scale"),
    verified_property_name("rotation"),
    verified_property_name("size"),
    verified_property_name("color"),
    verified_property_name("fill_opacity"),
    verified_property_name("stroke_width"),
    verified_property_name("stroke_progress"),
    verified_property_name("text_max_width"),
    verified_property_name("char_progress"),
];

pub(super) fn collect_redundant_keyframes(target: &BuildTarget) -> Vec<RedundantKeyframeFact> {
    let mut out = Vec::new();
    match target {
        BuildTarget::SingleScene(timeline) => {
            collect_redundant_from_timeline("main", timeline, &mut out);
        },
        BuildTarget::MultiScene(composition) => {
            for (name, scene) in &composition.scenes {
                collect_redundant_from_timeline(name, &scene.timeline, &mut out);
            }
        },
    }
    out
}

fn collect_redundant_from_timeline(
    scene: &str,
    timeline: &animatix::timeline::Timeline,
    out: &mut Vec<RedundantKeyframeFact>,
) {
    let world = timeline.world();
    for label in timeline.actor_labels() {
        let Some(id) = world.get_id(label) else {
            continue;
        };
        for &property in AUDITED_KEYFRAME_PROPERTIES {
            let times = world.list_keyframes(id, property);
            if times.len() < 2 {
                continue;
            }
            let Some(schema) = PROPERTY_REGISTRY.iter().find(|schema| schema.name == property)
            else {
                continue;
            };
            for idx in 1..times.len() {
                let (t0, t1) = (times[idx - 1], times[idx]);
                if t1 <= t0 {
                    continue;
                }
                let mid = t0 + (t1 - t0) / 2;
                let start = world.read_property_value_or_default(id, schema, t0);
                let middle = world.read_property_value_or_default(id, schema, mid);
                let end = world.read_property_value_or_default(id, schema, t1);
                if start != middle || middle != end || matches!(start, PropertyValue::PointList(_))
                {
                    continue;
                }
                // A flat segment ending at `t1` is a required hold anchor whenever the next
                // segment `[t1, t2]` changes value (for example, a delayed `fade_in` starting at
                // `t1`). Only flag `t1` when it is the final keyframe or inside a flat plateau.
                if let Some(&t2) = times.get(idx + 1)
                    && t2 > t1
                {
                    let next_mid = t1 + (t2 - t1) / 2;
                    let after_mid = world.read_property_value_or_default(id, schema, next_mid);
                    let after_end = world.read_property_value_or_default(id, schema, t2);
                    if after_mid != end || after_end != end {
                        continue;
                    }
                }
                out.push(RedundantKeyframeFact {
                    scene: scene.to_string(),
                    label: label.to_string(),
                    property: property.to_string(),
                    previous_time_s: t0 as f64 / 1000.0,
                    time_s: t1 as f64 / 1000.0,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::FrameScope;
    use crate::review::types::RuleIssue;

    #[test]
    fn frame_scope_transition_handles_arrow_and_spaces_in_scene_names() {
        let scope = FrameScope::Transition {
            from_scene: "intro -> part 1".to_string(),
            to_scene: "outro -> part 2".to_string(),
        };
        assert!(scope.is_transition());
        assert_eq!(scope.as_scene(), None);
        assert_eq!(scope.as_transition(), Some(("intro -> part 1", "outro -> part 2")));
        assert_eq!(scope.display_label(), "intro -> part 1 -> outro -> part 2");

        let single = FrameScope::Scene("act 1 -> setup".to_string());
        assert!(!single.is_transition());
        assert_eq!(single.as_scene(), Some("act 1 -> setup"));
        assert_eq!(single.as_transition(), None);
        assert_eq!(single.display_label(), "act 1 -> setup");
    }

    #[test]
    fn rule_issue_actors_preserves_schema_v5_display() {
        let none = RuleIssue {
            actors: Vec::new(),
            ..RuleIssue::default()
        };
        assert_eq!(none.actor_display(), None);
        assert_eq!(none.single_actor(), None);

        let one = RuleIssue {
            actors: vec!["hero__card".to_string()],
            ..RuleIssue::default()
        };
        assert_eq!(one.actor_display().as_deref(), Some("hero__card"));
        assert_eq!(one.single_actor(), Some("hero__card"));

        let two = RuleIssue {
            actors: vec!["card_a".to_string(), "card_b".to_string()],
            ..RuleIssue::default()
        };
        assert_eq!(two.actor_display().as_deref(), Some("card_a, card_b"));
        assert_eq!(two.single_actor(), None);
    }
}
