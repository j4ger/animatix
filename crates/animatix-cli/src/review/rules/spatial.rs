//! 3D depth and clearance checks: 2D captions must not sit inside a projected
//! silhouette, and solids in one `Space3D` must not interpenetrate or share a
//! camera-depth face.

use std::collections::BTreeMap;

use super::source_line;
use super::structural::{box_area, box_intersection_area};
use crate::frame_source::Box2;
use crate::review::facts::{ActorFact, ActorFrameFact, FrameFact, ReviewFacts};
use crate::review::rule_meta::rule_severity;
use crate::review::types::{FixHint, Persistence, RuleIssue, Severity};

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
/// Fraction of a 3D actor's projected area outside an unclipped Space3D viewport.
const MIN_VIEWPORT_OVERFLOW: f64 = 0.05;
const MAX_ISSUES: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConflictKind {
    Caption,
    Penetration,
    Coplanar,
    ViewportOverflow,
}

impl ConflictKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Caption => "overlay-silhouette",
            Self::Penetration => "solid-penetration",
            Self::Coplanar => "coplanar-depth",
            Self::ViewportOverflow => "viewport-overflow",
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

        let allow_cross_scene = super::transition::is_full_frame_blend_scene(facts, &frame.scope);
        check_caption_silhouettes(&visible, allow_cross_scene, &mut best);
        check_spatial_pairs(&visible, &mut best);
        check_viewport_overflow(frame, &visible, &mut best);
    }

    let mut conflicts: Vec<Conflict> = best.into_values().collect();
    conflicts.sort_by(|a, b| {
        let a_caption = a.kind == ConflictKind::Caption;
        let b_caption = b.kind == ConflictKind::Caption;
        b_caption.cmp(&a_caption).then_with(|| b.score.total_cmp(&a.score))
    });
    for conflict in conflicts.into_iter().take(MAX_ISSUES) {
        push_conflict(facts, conflict, out);
    }
}

fn check_caption_silhouettes(
    visible: &[VisibleActor<'_>],
    allow_cross_scene: bool,
    best: &mut BTreeMap<ConflictKey, Conflict>,
) {
    for text in visible.iter().filter(|item| item.fact.is_text && !item.fact.in_space3d) {
        for spatial in visible.iter().filter(|item| item.frame.spatial.is_some()) {
            if (!allow_cross_scene && text.frame.scene != spatial.frame.scene)
                || text.fact.label == spatial.fact.label
                || ancestor_pair(text.fact, spatial.fact)
            {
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
                        "2D caption `{}` overlaps projected 3D actor `{}` ({:.0}% of caption area).",
                        text.fact.label,
                        spatial.fact.label,
                        ratio * 100.0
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

fn check_viewport_overflow(
    frame: &FrameFact,
    visible: &[VisibleActor<'_>],
    best: &mut BTreeMap<ConflictKey, Conflict>,
) {
    let viewports: BTreeMap<&str, Box2> = frame
        .actors
        .iter()
        .filter_map(|actor| {
            let info = actor.spatial_render.as_ref()?;
            if info.clip_viewport {
                return None;
            }
            let [x0, y0, x1, y1] = info.viewport_bounds?;
            let vp = Box2::new(x0, y0, x1, y1);
            (box_area(vp) > 0.0).then_some((actor.label.as_str(), vp))
        })
        .collect();
    if viewports.is_empty() {
        return;
    }
    for item in visible {
        let Some(spatial) = item.frame.spatial.as_ref() else {
            continue;
        };
        let Some(&viewport) = viewports.get(spatial.space.as_str()) else {
            continue;
        };
        let inside = box_intersection_area(item.bounds, viewport);
        let overflow_ratio = (1.0 - inside / item.area).clamp(0.0, 1.0);
        if overflow_ratio < MIN_VIEWPORT_OVERFLOW {
            continue;
        }
        let key = (
            item.frame.scene.clone(),
            "viewport-overflow",
            item.fact.label.clone(),
            spatial.space.clone(),
        );
        keep_worst(
            best,
            key,
            Conflict {
                kind: ConflictKind::ViewportOverflow,
                scene: item.frame.scene.clone(),
                actor_a: item.fact.label.clone(),
                actor_b: spatial.space.clone(),
                time_s: item.time_s,
                score: overflow_ratio,
                evidence: serde_json::json!({
                    "kind": ConflictKind::ViewportOverflow.as_str(),
                    "space": spatial.space,
                    "spatial_actor": item.fact.label,
                    "viewport_bounds": viewport.coordinates(),
                    "actor_bounds": item.bounds.coordinates(),
                    "overflow_ratio": overflow_ratio,
                    "time_s": item.time_s,
                }),
                message: format!(
                    "Projected 3D actor `{}` overflows Space3D `{}` viewport bounds ({:.0}% outside).",
                    item.fact.label,
                    spatial.space,
                    overflow_ratio * 100.0
                ),
                suggestion: concat!(
                    "Enable `clip_viewport: true` on the Space3D, enlarge Space3D `size`, ",
                    "or reframe the camera with `view` / `look_at`."
                )
                .to_string(),
            },
        );
    }
}

fn push_conflict(facts: &ReviewFacts, conflict: Conflict, out: &mut Vec<RuleIssue>) {
    let line = source_line(facts, &conflict.scene, &conflict.actor_a);
    let severity =
        if matches!(conflict.kind, ConflictKind::Caption | ConflictKind::ViewportOverflow) {
            Severity::Warning
        } else {
            rule_severity("spatial.clearance")
        };
    out.push(RuleIssue {
        rule_id: "spatial.clearance",
        severity,
        persistence: Persistence::Held,
        scene: Some(conflict.scene),
        time_s: Some(conflict.time_s),
        actors: vec![conflict.actor_a.to_string(), conflict.actor_b.to_string()],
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::facts::TargetFacts;
    use crate::review::types::TargetKind;
    use animatix::timeline::{ActorCategory, SpatialActorBox};

    fn spatial_actor(label: &str) -> ActorFact {
        ActorFact {
            is_loop_instance: false,
            is_synthesized: false,
            scene: "main".into(),
            label: label.into(),
            actor_id: format!("main:{label}"),
            entity_index: 0,
            actor_type: "Rect".into(),
            shared_id: None,
            generated_by: None,
            source_line: Some(1),
            parent: None,
            ancestors: Vec::new(),
            ancestor_types: Vec::new(),
            group_ancestors: Vec::new(),
            stack_ancestors: Vec::new(),
            effect_scope_ancestors: Vec::new(),
            parent_is_stack: false,
            max_effective_opacity: 1.0,
            visual: true,
            is_group_like: false,
            category: ActorCategory::Shape,
            is_text: false,
            is_plain_text: false,
            is_captions: false,
            is_particle_emitter: false,
            plain_text_strings: Vec::new(),
            is_plot: false,
            is_connector: false,
            in_plot_host: false,
            is_effect_scope: false,
            is_callout: false,
            is_legend: false,
            is_non_content: false,
            is_background: false,
            in_stack: false,
            in_space3d: true,
            explicit_no_entrance: false,
            first_seen_s: Some(0.0),
            has_smooth_entrance_ramp: false,
        }
    }

    fn actor_frame(label: &str, bounds: Box2, spatial: bool) -> ActorFrameFact {
        ActorFrameFact {
            is_loop_instance: false,
            is_synthesized: false,
            scene: "main".into(),
            label: label.into(),
            actor_id: format!("main:{label}"),
            entity_index: Some(0),
            actor_type: "Rect".into(),
            shared_id: None,
            generated_by: None,
            content: None,
            opacity: Some(1.0),
            bounds: Some(bounds),
            on_frame_fraction: 1.0,
            padded_on_frame_fraction: 1.0,
            draw_items: Some(1),
            draw_commands: Some(1),
            path_segments: None,
            text_max_width: None,
            text_overflow: None,
            measured_text_width: None,
            text_at_display: None,
            spatial: spatial.then(|| SpatialActorBox {
                space: "rig".into(),
                kind: "box",
                model_min: [-50.0, -50.0, -50.0],
                model_max: [50.0, 50.0, 50.0],
                camera_depth_min: 0.0,
                camera_depth_max: 100.0,
            }),
            spatial_render: None,
            fill_alpha: None,
            connector_segments: Vec::new(),
        }
    }

    #[test]
    fn caption_warning_survives_more_than_max_issues_penetrations() {
        let mut actors = Vec::new();
        let mut actor_frames = Vec::new();
        for index in 0..9 {
            let label = format!("solid{index:02}");
            let x = index as f64 * 200.0;
            let bounds = Box2::new(x, 500.0, x + 100.0, 600.0);
            actors.push(spatial_actor(&label));
            actor_frames.push(actor_frame(&label, bounds, true));
        }

        let caption_bounds = Box2::new(0.0, 500.0, 100.0, 600.0);
        let caption = ActorFact {
            is_loop_instance: false,
            is_synthesized: false,
            scene: "main".into(),
            label: "caption".into(),
            actor_id: "main:caption".into(),
            entity_index: 1,
            actor_type: "Text".into(),
            shared_id: None,
            generated_by: None,
            source_line: Some(2),
            parent: None,
            ancestors: Vec::new(),
            ancestor_types: Vec::new(),
            group_ancestors: Vec::new(),
            stack_ancestors: Vec::new(),
            effect_scope_ancestors: Vec::new(),
            parent_is_stack: false,
            max_effective_opacity: 1.0,
            visual: true,
            is_group_like: false,
            category: ActorCategory::Text,
            is_text: true,
            is_plain_text: true,
            is_captions: false,
            is_particle_emitter: false,
            plain_text_strings: Vec::new(),
            is_plot: false,
            is_connector: false,
            in_plot_host: false,
            is_effect_scope: false,
            is_callout: false,
            is_legend: false,
            is_non_content: false,
            is_background: false,
            in_stack: false,
            in_space3d: false,
            explicit_no_entrance: false,
            first_seen_s: Some(0.0),
            has_smooth_entrance_ramp: false,
        };
        actors.push(caption);
        actor_frames.push(actor_frame("caption", caption_bounds, false));

        let facts = ReviewFacts {
            target: TargetFacts {
                camera_shots: Vec::new(),
                kind: TargetKind::SingleScene,
                duration_s: 1.0,
                width: 2000,
                height: 1000,
                scenes: Vec::new(),
            },
            display_width: None,
            frames: vec![FrameFact {
                scope: crate::review::facts::FrameScope::Scene("main".to_string()),
                camera_follow_points: None,
                camera_follow_aim: None,
                time_s: 0.0,
                scene: "main".into(),
                cast: actor_frames.len(),
                ink_fraction: None,
                state_digest: None,
                actors: actor_frames,
                draw_order: Vec::new(),
            }],
            probe_frames: Vec::new(),
            actors,
            actions: Vec::new(),
            build_diagnostics: Vec::new(),
            redundant_keyframes: Vec::new(),
            has_modifier_programs: false,
            render: None,
            site_rest: None,
            sampling_caps: crate::review::types::SamplingCaps::default(),
        };

        let mut out = Vec::new();
        rule_spatial_clearance(&facts, &mut out);

        assert_eq!(out.len(), MAX_ISSUES);
        let caption = out
            .iter()
            .find(|issue| issue.evidence["kind"] == "overlay-silhouette")
            .expect("caption warning must survive the issue cap");
        assert_eq!(caption.severity, Severity::Warning);
    }

    #[test]
    fn unclipped_space3d_viewport_overflow_emits_warning_and_clip_suppresses_it() {
        use animatix::timeline::SpatialRenderPathInfo;
        for clip_viewport in [false, true] {
            let space_actor = spatial_actor("rig");
            let solid_actor = spatial_actor("box1");
            let mut space_frame = actor_frame("rig", Box2::new(100.0, 100.0, 200.0, 200.0), false);
            space_frame.spatial_render = Some(SpatialRenderPathInfo {
                render_path: "gpu",
                fallback_reason: None,
                viewport_bounds: Some([100.0, 100.0, 200.0, 200.0]),
                clip_viewport,
            });
            let solid_frame = actor_frame("box1", Box2::new(150.0, 100.0, 260.0, 200.0), true);
            let facts = ReviewFacts {
                target: TargetFacts {
                    camera_shots: Vec::new(),
                    kind: TargetKind::SingleScene,
                    duration_s: 1.0,
                    width: 400,
                    height: 400,
                    scenes: Vec::new(),
                },
                display_width: None,
                frames: vec![FrameFact {
                    scope: crate::review::facts::FrameScope::Scene("main".to_string()),
                    camera_follow_points: None,
                    camera_follow_aim: None,
                    time_s: 0.0,
                    scene: "main".into(),
                    cast: 2,
                    ink_fraction: None,
                    state_digest: None,
                    actors: vec![space_frame, solid_frame],
                    draw_order: Vec::new(),
                }],
                probe_frames: Vec::new(),
                actors: vec![space_actor, solid_actor],
                actions: Vec::new(),
                build_diagnostics: Vec::new(),
                redundant_keyframes: Vec::new(),
                has_modifier_programs: false,
                render: None,
                site_rest: None,
                sampling_caps: crate::review::types::SamplingCaps::default(),
            };
            let mut out = Vec::new();
            rule_spatial_clearance(&facts, &mut out);
            let overflow = out.iter().find(|issue| issue.evidence["kind"] == "viewport-overflow");
            if clip_viewport {
                assert!(overflow.is_none(), "clip_viewport=true should suppress overflow warning");
            } else {
                let issue = overflow.expect("unclipped overflow should emit viewport-overflow");
                assert_eq!(issue.severity, Severity::Warning);
            }
        }
    }
}
