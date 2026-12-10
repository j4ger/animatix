//! 3D depth and clearance checks: 2D captions must not sit inside a projected
//! silhouette, and solids in one `Space3D` must not interpenetrate or share a
//! camera-depth face.

use std::collections::BTreeMap;

use super::source_line;
use super::structural::{box_area, box_intersection_area};
use crate::frame_source::Box2;
use crate::review::facts::{ActorFact, ActorFrameFact, FrameFact, ReviewFacts};
use crate::review::rule_meta::rule_severity;
use crate::review::types::{FixHint, Persistence, RuleIssue};

const MIN_OPACITY: f32 = 0.15;
/// A caption must cover at least this much of its own area to be a conflict.
const MIN_CAPTION_OVERLAP: f64 = 0.15;
/// Solids closer than this on any model axis are treated as flush, not fused.
const MIN_PENETRATION_AXIS: f64 = 2.0;
const MIN_PENETRATION_VOLUME_RATIO: f64 = 0.08;
/// Projected overlap needed before two near-equal depth layers z-fight.
const MIN_COPLANAR_OVERLAP: f64 = 0.10;
const MIN_PLANE_COPLANAR_OVERLAP: f64 = 0.15;
/// Midpoint camera-depth difference below which the layers are coplanar.
const MAX_COPLANAR_DEPTH_DELTA: f64 = 0.5;
/// A flat face or thin box has a camera-depth span at most this wide.
const THIN_DEPTH_SPAN: f64 = 0.5;
const MAX_ISSUES: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConflictKind {
    Caption,
    Penetration,
    Coplanar,
}

impl ConflictKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Caption => "overlay-silhouette",
            Self::Penetration => "solid-penetration",
            Self::Coplanar => "coplanar-depth",
        }
    }
}

struct VisibleActor<'a> {
    fact: &'a ActorFact,
    frame: &'a ActorFrameFact,
    time_s: f64,
    bounds: Box2,
    area: f64,
}

struct Conflict {
    kind: ConflictKind,
    scene: String,
    actor_a: String,
    actor_b: String,
    time_s: f64,
    score: f64,
    evidence: serde_json::Value,
    message: String,
    suggestion: String,
}

type ConflictKey = (String, &'static str, String, String);

fn visible_actor<'a>(
    facts: &'a ReviewFacts,
    frame: &'a FrameFact,
    frame_actor: &'a ActorFrameFact,
) -> Option<VisibleActor<'a>> {
    let fact = facts.actor(&frame_actor.scene, &frame_actor.label)?;
    if !fact.visual
        || fact.is_background
        || fact.is_non_content
        || frame_actor.opacity.unwrap_or(0.0) <= MIN_OPACITY
        || frame_actor.on_frame_fraction <= 0.0
    {
        return None;
    }
    let bounds = frame_actor.bounds?;
    let area = box_area(bounds);
    (area > 0.0).then_some(VisibleActor {
        fact,
        frame: frame_actor,
        time_s: frame.time_s,
        bounds,
        area,
    })
}

fn ancestor_pair(a: &ActorFact, b: &ActorFact) -> bool {
    a.ancestors.iter().any(|ancestor| ancestor == &b.label)
        || b.ancestors.iter().any(|ancestor| ancestor == &a.label)
}

fn solid(kind: &str) -> bool {
    matches!(kind, "box" | "sphere" | "cylinder" | "mesh" | "tube")
}

fn depth_span(frame: &ActorFrameFact) -> f64 {
    frame
        .spatial
        .as_ref()
        .map_or(0.0, |spatial| (spatial.camera_depth_max - spatial.camera_depth_min).abs())
}

fn depth_midpoint(frame: &ActorFrameFact) -> f64 {
    frame
        .spatial
        .as_ref()
        .map_or(0.0, |spatial| (spatial.camera_depth_min + spatial.camera_depth_max) * 0.5)
}

fn keep_worst(best: &mut BTreeMap<ConflictKey, Conflict>, key: ConflictKey, conflict: Conflict) {
    let replace = best.get(&key).is_none_or(|existing| conflict.score > existing.score);
    if replace {
        best.insert(key, conflict);
    }
}

pub(crate) fn rule_spatial_clearance(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    let mut best: BTreeMap<ConflictKey, Conflict> = BTreeMap::new();

    for frame in facts.all_frames() {
        let visible: Vec<VisibleActor<'_>> = frame
            .actors
            .iter()
            .filter_map(|frame_actor| visible_actor(facts, frame, frame_actor))
            .collect();

        check_caption_silhouettes(&visible, &mut best);
        check_spatial_pairs(&visible, &mut best);
    }

    let mut conflicts: Vec<Conflict> = best.into_values().collect();
    conflicts.sort_by(|a, b| b.score.total_cmp(&a.score));
    for conflict in conflicts.into_iter().take(MAX_ISSUES) {
        push_conflict(facts, conflict, out);
    }
}

fn check_caption_silhouettes(
    visible: &[VisibleActor<'_>],
    best: &mut BTreeMap<ConflictKey, Conflict>,
) {
    for text in visible.iter().filter(|item| item.fact.is_text && !item.fact.in_space3d) {
        for spatial in visible.iter().filter(|item| item.frame.spatial.is_some()) {
            if text.fact.label == spatial.fact.label || ancestor_pair(text.fact, spatial.fact) {
                continue;
            }
            let overlap = box_intersection_area(text.bounds, spatial.bounds);
            let ratio = overlap / text.area;
            if ratio < MIN_CAPTION_OVERLAP {
                continue;
            }
            let space = spatial.frame.spatial.as_ref().map_or("", |spatial| spatial.space.as_str());
            let key = (
                text.frame.scene.clone(),
                "caption",
                text.fact.label.clone(),
                spatial.fact.label.clone(),
            );
            keep_worst(
                best,
                key,
                Conflict {
                    kind: ConflictKind::Caption,
                    scene: text.frame.scene.clone(),
                    actor_a: text.fact.label.clone(),
                    actor_b: spatial.fact.label.clone(),
                    time_s: text.time_s,
                    score: ratio,
                    evidence: serde_json::json!({
                        "kind": ConflictKind::Caption.as_str(),
                        "space": space,
                        "text_actor": text.fact.label,
                        "spatial_actor": spatial.fact.label,
                        "overlap_ratio": ratio,
                        "overlap_area": overlap,
                        "text_area": text.area,
                        "time_s": text.time_s,
                    }),
                    message: format!(
                        "2D caption `{}` covers {:.0}% of the projected 3D actor `{}`.",
                        text.fact.label,
                        ratio * 100.0,
                        spatial.fact.label
                    ),
                    suggestion: concat!(
                        "Keep captions in a band clear of the Space3D projection, move the ",
                        "caption outside the silhouette, or attach it to a plane at a distinct ",
                        "depth."
                    )
                    .to_string(),
                },
            );
        }
    }
}

fn check_spatial_pairs(visible: &[VisibleActor<'_>], best: &mut BTreeMap<ConflictKey, Conflict>) {
    for (index, a) in visible.iter().enumerate() {
        for b in visible.iter().skip(index + 1) {
            if a.frame.scene != b.frame.scene
                || a.fact.label == b.fact.label
                || ancestor_pair(a.fact, b.fact)
            {
                continue;
            }
            let (Some(spatial_a), Some(spatial_b)) = (&a.frame.spatial, &b.frame.spatial) else {
                continue;
            };
            if spatial_a.space != spatial_b.space {
                continue;
            }
            if solid(spatial_a.kind) && solid(spatial_b.kind) {
                check_penetration(a, b, best);
            }
            check_coplanar(a, b, best);
        }
    }
}

fn check_penetration(
    a: &VisibleActor<'_>,
    b: &VisibleActor<'_>,
    best: &mut BTreeMap<ConflictKey, Conflict>,
) {
    let (Some(spatial_a), Some(spatial_b)) = (&a.frame.spatial, &b.frame.spatial) else {
        return;
    };
    let mut overlaps = [0.0_f64; 3];
    for (axis, overlap) in overlaps.iter_mut().enumerate() {
        let lower = spatial_a.model_min[axis].max(spatial_b.model_min[axis]);
        let upper = spatial_a.model_max[axis].min(spatial_b.model_max[axis]);
        *overlap = (upper - lower).max(0.0);
        if *overlap <= MIN_PENETRATION_AXIS {
            return;
        }
    }
    let volume_a = model_volume(spatial_a);
    let volume_b = model_volume(spatial_b);
    let min_volume = volume_a.min(volume_b);
    if min_volume <= 0.0 {
        return;
    }
    let ratio = overlaps.iter().product::<f64>() / min_volume;
    if ratio < MIN_PENETRATION_VOLUME_RATIO {
        return;
    }
    let key = pair_key(a, b, "penetration");
    keep_worst(
        best,
        key,
        Conflict {
            kind: ConflictKind::Penetration,
            scene: a.frame.scene.clone(),
            actor_a: a.fact.label.clone(),
            actor_b: b.fact.label.clone(),
            time_s: a.time_s,
            score: ratio,
            evidence: serde_json::json!({
                "kind": ConflictKind::Penetration.as_str(),
                "space": spatial_a.space,
                "actor_a": a.fact.label,
                "actor_b": b.fact.label,
                "kinds": [spatial_a.kind, spatial_b.kind],
                "model_overlap": overlaps,
                "overlap_volume_ratio": ratio,
                "time_s": a.time_s,
            }),
            message: format!(
                "3D solids `{}` and `{}` interpenetrate: {:.0}% of the smaller volume.",
                a.fact.label,
                b.fact.label,
                ratio * 100.0
            ),
            suggestion: concat!(
                "Separate the solids along xyz/depth or trim one size until the shared volume ",
                "is flush, then re-check; use `layout: allow-overlap - <reason>` for an ",
                "intentional embedded assembly."
            )
            .to_string(),
        },
    );
}

fn check_coplanar(
    a: &VisibleActor<'_>,
    b: &VisibleActor<'_>,
    best: &mut BTreeMap<ConflictKey, Conflict>,
) {
    let (Some(spatial_a), Some(spatial_b)) = (&a.frame.spatial, &b.frame.spatial) else {
        return;
    };
    let overlap = box_intersection_area(a.bounds, b.bounds);
    let ratio = overlap / a.area.min(b.area);
    let both_planes = spatial_a.kind == "plane" && spatial_b.kind == "plane";
    let threshold = if both_planes {
        MIN_PLANE_COPLANAR_OVERLAP
    } else {
        MIN_COPLANAR_OVERLAP
    };
    if ratio < threshold {
        return;
    }
    let depth_delta = (depth_midpoint(a.frame) - depth_midpoint(b.frame)).abs();
    let depth_overlap = spatial_a.camera_depth_max >= spatial_b.camera_depth_min
        && spatial_b.camera_depth_max >= spatial_a.camera_depth_min;
    let thin = spatial_a.kind == "plane"
        || spatial_b.kind == "plane"
        || depth_span(a.frame) <= THIN_DEPTH_SPAN
        || depth_span(b.frame) <= THIN_DEPTH_SPAN;
    if !depth_overlap || depth_delta >= MAX_COPLANAR_DEPTH_DELTA || !thin {
        return;
    }
    let key = pair_key(a, b, "coplanar");
    keep_worst(
        best,
        key,
        Conflict {
            kind: ConflictKind::Coplanar,
            scene: a.frame.scene.clone(),
            actor_a: a.fact.label.clone(),
            actor_b: b.fact.label.clone(),
            time_s: a.time_s,
            score: ratio,
            evidence: serde_json::json!({
                "kind": ConflictKind::Coplanar.as_str(),
                "space": spatial_a.space,
                "actor_a": a.fact.label,
                "actor_b": b.fact.label,
                "kinds": [spatial_a.kind, spatial_b.kind],
                "projected_overlap_ratio": ratio,
                "depth_delta": depth_delta,
                "camera_depth_a": [spatial_a.camera_depth_min, spatial_a.camera_depth_max],
                "camera_depth_b": [spatial_b.camera_depth_min, spatial_b.camera_depth_max],
                "time_s": a.time_s,
            }),
            message: format!(
                "`{}` and `{}` share a camera depth ({:.2}) while overlapping on screen, so \
                 they can z-fight.",
                a.fact.label, b.fact.label, depth_delta
            ),
            suggestion: concat!(
                "Offset one face or thin solid along the camera depth axis (or merge the ",
                "layers); coplanar faces flicker as the camera moves."
            )
            .to_string(),
        },
    );
}

fn model_volume(spatial: &animatix::timeline::SpatialActorBox) -> f64 {
    (0..3)
        .map(|axis| (spatial.model_max[axis] - spatial.model_min[axis]).max(0.0))
        .product()
}

fn pair_key(a: &VisibleActor<'_>, b: &VisibleActor<'_>, kind: &'static str) -> ConflictKey {
    let (first, second) = if a.fact.label <= b.fact.label {
        (&a.fact.label, &b.fact.label)
    } else {
        (&b.fact.label, &a.fact.label)
    };
    (a.frame.scene.clone(), kind, first.clone(), second.clone())
}

fn push_conflict(facts: &ReviewFacts, conflict: Conflict, out: &mut Vec<RuleIssue>) {
    let line = source_line(facts, &conflict.scene, &conflict.actor_a);
    out.push(RuleIssue {
        rule_id: "spatial.clearance",
        severity: rule_severity("spatial.clearance"),
        persistence: Persistence::Held,
        scene: Some(conflict.scene),
        time_s: Some(conflict.time_s),
        actor: Some(format!("{}, {}", conflict.actor_a, conflict.actor_b)),
        source_line: line,
        message: conflict.message,
        evidence: conflict.evidence,
        fix_hint: Some(FixHint {
            kind: "separate_or_waive",
            target: Some(format!("{}, {}", conflict.actor_a, conflict.actor_b)),
            source_line: line,
            snippet: Some(format!(
                "// keep `{}` clear of `{}` (or waive: layout: allow-overlap - <reason>)",
                conflict.actor_a, conflict.actor_b
            )),
            marker: Some("layout: allow-overlap - <reason>".to_string()),
            applicability: Some("maybe"),
        }),
        suggestion: conflict.suggestion,
        waived_by: None,
        baseline_state: None,
    });
}
