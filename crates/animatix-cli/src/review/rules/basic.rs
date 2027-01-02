use crate::frame_source::Box2;
use crate::review::facts::{FrameFact, ReviewFacts};
use crate::review::rule_meta::rule_severity;
use crate::review::rules::source_line;
use crate::review::rules::structural::{is_backdrop_panel_for, overlap_relation};
use crate::review::types::{FixHint, Persistence, RenderStatus, RuleIssue};
use animatix::timeline::ActorCategory;
use std::collections::BTreeMap;

pub(crate) fn rule_scene_duration(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    if !facts.actors.is_empty() {
        return;
    }
    let duration_ms = (facts.target.duration_s * 1000.0).round() as i64;
    out.push(RuleIssue {
        rule_id: "scene.duration",
        severity: rule_severity("scene.duration"),
        persistence: Persistence::Held,
        fix_hint: Some(FixHint {
            kind: "adjust_duration",
            target: None,
            source_line: None,
            snippet: Some(format!(
                "// add visible content; current timeline {duration_ms}ms, suggested 2000-8000ms"
            )),
            marker: None,
            applicability: Some("maybe"),
        }),
        waived_by: None,
        scene: None,
        time_s: None,
        actors: Vec::new(),
        source_line: None,
        message: "The file contains no visual actors.".to_string(),
        evidence: serde_json::json!({
            "duration_s": facts.target.duration_s,
            "actors": facts.actors.len(),
        }),
        suggestion: "Add visible content and a non-zero timeline length.".to_string(),
        baseline_state: None,
    });
}

pub(crate) fn rule_actor_draw_missing(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    let mut reported: BTreeMap<(String, String), f64> = BTreeMap::new();
    for frame in facts.all_frames() {
        for actor_frame in &frame.actors {
            let Some(actor) = facts.actor(&actor_frame.scene, &actor_frame.label) else {
                continue;
            };
            if !actor.visual
                || actor.is_group_like
                || actor.category != animatix::timeline::ActorCategory::Shape
                || actor.is_effect_scope
                || actor_frame.opacity.unwrap_or(0.0) <= 0.01
                || actor_frame.padded_on_frame_fraction <= 0.0
                || actor_frame.draw_commands != Some(0)
            {
                continue;
            }
            reported
                .entry((actor_frame.scene.clone(), actor_frame.label.clone()))
                .or_insert(frame.time_s);
        }
    }
    for ((scene, label), time_s) in reported {
        out.push(RuleIssue {
            rule_id: "actor.draw-missing",
            severity: rule_severity("actor.draw-missing"),
            persistence: Persistence::Held,
            fix_hint: None,
            waived_by: None,
            scene: Some(scene.clone()),
            time_s: Some(time_s),
            actors: vec![label.clone()],
            source_line: source_line(facts, &scene, &label),
            message: format!(
                "`{label}` is visible in the evaluated program but emitted no draw commands."
            ),
            evidence: serde_json::json!({"time_s": time_s, "scene": scene}),
            suggestion: "Check the primitive's data and draw path; an empty path or empty \
                         text is not visible."
                .to_string(),
            baseline_state: None,
        });
    }
}

pub(crate) fn rule_text_size_at_display(
    facts: &ReviewFacts,
    min_height: Option<f64>,
    out: &mut Vec<RuleIssue>,
) {
    let canvas = animatix::timeline::SceneDimensions {
        width: facts.target.width,
        height: facts.target.height,
    };
    for actor in facts.actors.iter().filter(|actor| !actor.is_non_content) {
        let smallest = facts
            .frames
            .iter()
            .filter_map(|frame| {
                let sample = facts.actor_frame(frame, &actor.scene, &actor.label)?;
                let text = sample.text_at_display.as_ref()?;
                let default_height = if text.role.as_deref() == Some("note") {
                    6.0
                } else {
                    8.0
                };
                let threshold = min_height.unwrap_or(default_height);
                (text.bounds_height_px < threshold
                    && crate::review::facts::on_frame_fraction(text.text_bounds, canvas) > 0.0)
                    .then_some((text.bounds_height_px, text, threshold, frame.time_s))
            })
            .min_by(|left, right| left.0.total_cmp(&right.0));
        let Some((height, text, threshold, time_s)) = smallest else {
            continue;
        };
        let bounds = text.text_bounds;
        out.push(RuleIssue {
            rule_id: "text.small-at-display",
            severity: rule_severity("text.small-at-display"),
            persistence: Persistence::Transient,
            scene: Some(actor.scene.clone()),
            time_s: Some(time_s),
            actors: vec![actor.label.clone()],
            source_line: actor.source_line,
            message: format!(
                "`{}` has {:.1}px-high text bounds at a {}px-wide display.",
                actor.label, height, text.width_px
            ),
            evidence: serde_json::json!({
                "display_width_px": text.width_px,
                "bounds_height_px": height,
                "min_text_height_px": threshold,
                "role": text.role,
                "bounds": bounds.coordinates(),
            }),
            fix_hint: None,
            waived_by: None,
            suggestion: "Check the text at the intended display size. Enlarge important labels or give them more space.".to_string(),
            baseline_state: None,
        });
    }
}

pub(crate) fn rule_plot_empty_path(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    for actor in facts.actors.iter().filter(|actor| actor.is_plot && !actor.is_non_content) {
        let mut had_segments = false;
        let mut first_empty = None;
        for frame in facts.frames.iter().filter(|frame| frame.scene == actor.scene) {
            match facts
                .actor_frame(frame, &actor.scene, &actor.label)
                .filter(|sample| sample.opacity.is_some_and(|value| value > 0.01))
                .and_then(|sample| sample.path_segments)
            {
                None => {
                    had_segments = false;
                    first_empty = None;
                },
                Some(0) => {
                    if had_segments {
                        first_empty.get_or_insert(frame.time_s);
                    }
                },
                Some(_) => {
                    if let Some(time_s) = first_empty {
                        out.push(RuleIssue {
                            rule_id: "plot.empty-path",
                            severity: rule_severity("plot.empty-path"),
                            persistence: Persistence::Transient,
                            scene: Some(actor.scene.clone()),
                            time_s: Some(time_s),
                            actors: vec![actor.label.clone()],
                            source_line: actor.source_line,
                            message: format!(
                                "`{}` emitted a path with no segments between samples where it drew geometry.",
                                actor.label
                            ),
                            evidence: serde_json::json!({ "path_segments": 0 }),
                            fix_hint: None,
                            waived_by: None,
                            suggestion: "Check whether the plot intentionally leaves the viewport or has an empty domain at this time.".to_string(),
                            baseline_state: None,
                        });
                        break;
                    }
                    had_segments = true;
                },
            }
        }
    }
}

pub(crate) fn rule_actor_ink_missing(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    if facts.render.as_ref().is_none_or(|r| r.status != RenderStatus::Rendered) {
        return;
    }
    let Some(render) = &facts.render else {
        return;
    };
    struct ActorInkMeasurement {
        max_ink: f32,
        first_time: f64,
        occurrences: usize,
        /// The engine emitted draw commands for this actor at some sample, so
        /// the pixel probe's inability to resolve thin strokes is not a defect.
        engine_drew: bool,
    }
    let mut measurements: BTreeMap<(String, String), ActorInkMeasurement> = BTreeMap::new();
    for sample in &render.samples {
        if sample.transition.is_some() {
            continue;
        }
        let Some(frame) = facts.all_frames().find(|frame| frame.time_s == sample.time_s) else {
            continue;
        };
        for actor_frame in &frame.actors {
            let Some(actor) = facts.actor(&actor_frame.scene, &actor_frame.label) else {
                continue;
            };
            if !actor.visual
                || actor.is_non_content
                || actor.is_background
                || actor.is_group_like
                || actor.is_effect_scope
                || actor_frame.is_internal_fragment()
            {
                continue;
            }
            // Only samples where the actor is expected to paint can prove
            // "never emits ink"; an invisible actor is judged by other rules.
            if actor_frame.opacity.unwrap_or(0.0) <= 0.01
                || actor_frame.padded_on_frame_fraction <= 0.0
            {
                continue;
            }
            let ink = sample
                .actor_ink
                .get(&(actor_frame.scene.clone(), actor_frame.label.clone()))
                .copied()
                .unwrap_or(0.0);
            let entry = measurements
                .entry((actor_frame.scene.clone(), actor_frame.label.clone()))
                .or_insert(ActorInkMeasurement {
                    max_ink: ink,
                    first_time: sample.time_s,
                    occurrences: 0,
                    engine_drew: false,
                });
            entry.max_ink = entry.max_ink.max(ink);
            entry.engine_drew |= actor_frame.draw_commands.unwrap_or(0) > 0;
            if ink <= 0.001 {
                entry.occurrences += 1;
            }
        }
    }
    for ((scene, label), measurement) in measurements {
        if measurement.engine_drew || measurement.max_ink > 0.001 {
            continue;
        }
        out.push(RuleIssue {
            rule_id: "actor.ink-missing",
            severity: rule_severity("actor.ink-missing"),
            persistence: Persistence::Held,
            fix_hint: None,
            waived_by: None,
            scene: Some(scene.clone()),
            time_s: Some(measurement.first_time),
            actors: vec![label.clone()],
            source_line: source_line(facts, &scene, &label),
            message: format!("`{label}` has never emitted any ink across all sampled frames."),
            evidence: serde_json::json!({
                "time_s": measurement.first_time,
                "scene": scene,
                "occurrences": measurement.occurrences,
            }),
            suggestion: "Add an entrance or verify the actor's draw data; the actor is in the \
                         frame graph but paints nothing."
                .to_string(),
            baseline_state: None,
        });
    }
}

pub(crate) fn rule_actor_reveal_missing(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    if facts.render.as_ref().is_none_or(|r| r.status != RenderStatus::Rendered) {
        return;
    }
    let Some(render) = &facts.render else {
        return;
    };
    for missed in render.samples.iter().flat_map(|sample| &sample.missed_reveals) {
        let scene = &missed.scene;
        let label = &missed.label;
        let hidden_time = missed.hidden_s;
        let visible_time = missed.visible_s;
        out.push(RuleIssue {
            rule_id: "actor.reveal-missing",
            severity: rule_severity("actor.reveal-missing"),
            persistence: Persistence::Held,
            fix_hint: None,
            waived_by: None,
            scene: Some(scene.to_string()),
            time_s: Some(visible_time),
            actors: vec![label.to_string()],
            source_line: source_line(facts, scene, label),
            message: format!(
                "`{label}` is hidden at {hidden_time:.2}s and visible at {visible_time:.2}s, \
                 but it contributes no detectable pixels to the composed frame."
            ),
            evidence: serde_json::json!({
                "hidden_time_s": hidden_time,
                "visible_time_s": visible_time,
                "same_time_paint_comparison": true,
            }),
            suggestion: "Check its paint, clipping and whether another layer covers it."
                .to_string(),
            baseline_state: None,
        });
    }
}

pub(crate) fn rule_beat_static_structural(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    if facts.has_modifier_programs {
        return;
    }
    let frames: Vec<&FrameFact> = facts
        .frames
        .iter()
        .filter(|frame| frame.state_digest.is_some() && !frame.scope.is_transition())
        .collect();
    let mut index = 0usize;
    while index + 1 < frames.len() {
        let before = frames[index];
        let after = frames[index + 1];
        if before.scene != after.scene
            || before.state_digest != after.state_digest
            || before.cast == 0
            || after.cast == 0
            || after.time_s - before.time_s <= 0.05
        {
            index += 1;
            continue;
        }
        // Structural sampling cannot tell an intentional establishing hold from
        // dead air, so this stays a candidate (Info) like the pixel-level
        // `beat.static`; only unambiguous interior plateaus are reported.
        let mut end = index + 1;
        while end + 1 < frames.len()
            && frames[end + 1].scene == after.scene
            && frames[end + 1].state_digest == after.state_digest
        {
            end += 1;
        }
        let plateau_end = frames[end];
        let duration_s = plateau_end.time_s - before.time_s;
        // A plateau that runs to the end of its scene is a resting hold, which
        // is expected for embedded loops; only interior dead beats are flagged.
        // Sub-0.3s gaps between adjacent cues are authored pacing, not dead air.
        let is_hold = end + 1 >= frames.len() || frames[end + 1].scene != after.scene;
        if !is_hold && duration_s > 0.3 {
            out.push(RuleIssue {
                rule_id: "beat.static-structural",
                severity: rule_severity("beat.static-structural"),
                persistence: Persistence::Held,
                fix_hint: None,
                waived_by: None,
                scene: Some(after.scene.clone()),
                time_s: Some(plateau_end.time_s),
                actors: Vec::new(),
                source_line: None,
                message: format!(
                    "{:.2}s -> {:.2}s changes no evaluated actor state; this interior beat is static.",
                    before.time_s, plateau_end.time_s
                ),
                evidence: serde_json::json!({
                    "from_s": before.time_s,
                    "to_s": plateau_end.time_s,
                    "duration_s": duration_s,
                }),
                suggestion: "Add a value change, motion, or content change at this beat."
                    .to_string(),
                baseline_state: None,
            });
        }
        index = end + 1;
    }
}

pub(crate) fn rule_text_low_opacity(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    const LOW_OPACITY_MIN: f32 = 0.01;
    const LOW_OPACITY_MAX: f32 = 0.45;
    const STEADY_EPSILON: f32 = 0.02;

    for actor in facts.actors.iter().filter(|actor| {
        actor.visual
            && actor.is_text
            && !actor.is_non_content
            && !actor.is_background
            && !actor.is_internal_fragment()
    }) {
        let mut samples: Vec<(f64, f32, Option<Box2>)> = facts
            .frames
            .iter()
            .filter(|frame| frame.scope.as_scene() == Some(actor.scene.as_str()))
            .filter_map(|frame| {
                let sample = facts.actor_frame(frame, &actor.scene, &actor.label)?;
                if sample.draw_commands == Some(0) {
                    return None;
                }
                if sample.bounds.is_some() && sample.padded_on_frame_fraction <= 0.0 {
                    return None;
                }
                let opacity = sample.opacity?;
                Some((frame.time_s, opacity, sample.bounds))
            })
            .collect();
        samples.sort_by(|a, b| a.0.total_cmp(&b.0));
        if samples.is_empty() {
            continue;
        }

        let mut steady_count = 0usize;
        let mut first_steady: Option<(f64, f32, Option<Box2>)> = None;
        for pair in samples.windows(2) {
            let (_, o0, _) = pair[0];
            let (t1, o1, b1) = pair[1];
            if o0 > LOW_OPACITY_MIN
                && o0 < LOW_OPACITY_MAX
                && o1 > LOW_OPACITY_MIN
                && o1 < LOW_OPACITY_MAX
                && (o1 - o0).abs() <= STEADY_EPSILON
            {
                steady_count += 1;
                first_steady.get_or_insert((t1, o1, b1));
            }
        }

        let &(last_t, last_o, last_bounds) = samples.last().expect("non-empty samples");
        let resting_final = last_o > LOW_OPACITY_MIN && last_o < LOW_OPACITY_MAX;
        let Some((report_time_s, opacity, bounds)) =
            first_steady.or_else(|| resting_final.then_some((last_t, last_o, last_bounds)))
        else {
            continue;
        };

        out.push(RuleIssue {
            rule_id: "text.low-opacity",
            severity: rule_severity("text.low-opacity"),
            persistence: Persistence::Held,
            fix_hint: Some(FixHint {
                kind: "raise_opacity",
                target: Some(actor.label.clone()),
                source_line: actor.source_line,
                snippet: Some(format!(
                    "// raise `{}` opacity above 0.45 (currently {:.2}) or increase text contrast",
                    actor.label, opacity
                )),
                marker: None,
                applicability: Some("maybe"),
            }),
            waived_by: None,
            scene: Some(actor.scene.clone()),
            time_s: Some(report_time_s),
            actors: vec![actor.label.clone()],
            source_line: actor.source_line,
            message: format!(
                "`{}` rests at low opacity ({:.2}) at {:.2}s, which may reduce legibility.",
                actor.label, opacity, report_time_s
            ),
            evidence: serde_json::json!({
                "opacity": opacity,
                "threshold": LOW_OPACITY_MAX,
                "steady_samples": steady_count,
                "resting_final": resting_final,
                "bounds": bounds.map(Box2::coordinates),
            }),
            suggestion: "Raise the text opacity (e.g. >= 0.6) or increase contrast against the                          background so resting labels stay legible."
                .to_string(),
            baseline_state: None,
        });
    }
}

fn connector_border_intrusion(conn_bounds: Box2, other_bounds: Box2) -> Option<(f64, f64, f64)> {
    const MIN_INTRUSION_PX: f64 = 4.0;
    const MIN_TARGET_EXTENT_PX: f64 = 8.0;

    let other_w = (other_bounds.x1 - other_bounds.x0).max(0.0);
    let other_h = (other_bounds.y1 - other_bounds.y0).max(0.0);
    if other_w < MIN_TARGET_EXTENT_PX || other_h < MIN_TARGET_EXTENT_PX {
        return None;
    }

    let raw_w = (conn_bounds.x1 - conn_bounds.x0).max(0.0);
    let raw_h = (conn_bounds.y1 - conn_bounds.y0).max(0.0);
    let (cx0, cx1) = if raw_w < 1.0 {
        let mid = (conn_bounds.x0 + conn_bounds.x1) * 0.5;
        (mid - 0.5, mid + 0.5)
    } else {
        (conn_bounds.x0, conn_bounds.x1)
    };
    let (cy0, cy1) = if raw_h < 1.0 {
        let mid = (conn_bounds.y0 + conn_bounds.y1) * 0.5;
        (mid - 0.5, mid + 0.5)
    } else {
        (conn_bounds.y0, conn_bounds.y1)
    };
    let eff_w = cx1 - cx0;
    let eff_h = cy1 - cy0;

    let ix = (cx1.min(other_bounds.x1) - cx0.max(other_bounds.x0)).max(0.0);
    let iy = (cy1.min(other_bounds.y1) - cy0.max(other_bounds.y0)).max(0.0);
    if ix <= 0.0 || iy <= 0.0 {
        return None;
    }

    let x_sig = ix > MIN_INTRUSION_PX || (raw_w <= MIN_INTRUSION_PX && ix >= eff_w * 0.9);
    let y_sig = iy > MIN_INTRUSION_PX || (raw_h <= MIN_INTRUSION_PX && iy >= eff_h * 0.9);
    if !(x_sig && y_sig && ix.max(iy) > MIN_INTRUSION_PX) {
        return None;
    }

    let intrusion = if raw_w <= MIN_INTRUSION_PX {
        iy
    } else if raw_h <= MIN_INTRUSION_PX {
        ix
    } else {
        ix.min(iy)
    };
    (intrusion > MIN_INTRUSION_PX).then_some((intrusion, ix, iy))
}

fn clip_segment_to_box(p0: [f64; 2], p1: [f64; 2], rect: Box2) -> Option<([f64; 2], [f64; 2])> {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;

    let clip = |p: f64, q: f64, t0: &mut f64, t1: &mut f64| -> bool {
        if p.abs() <= f64::EPSILON {
            return q >= 0.0;
        }
        let r = q / p;
        if p < 0.0 {
            if r > *t1 {
                return false;
            }
            if r > *t0 {
                *t0 = r;
            }
        } else {
            if r < *t0 {
                return false;
            }
            if r < *t1 {
                *t1 = r;
            }
        }
        true
    };

    if !clip(-dx, p0[0] - rect.x0, &mut t0, &mut t1)
        || !clip(dx, rect.x1 - p0[0], &mut t0, &mut t1)
        || !clip(-dy, p0[1] - rect.y0, &mut t0, &mut t1)
        || !clip(dy, rect.y1 - p0[1], &mut t0, &mut t1)
    {
        return None;
    }
    if t1 <= t0 {
        return None;
    }
    let a = [p0[0] + t0 * dx, p0[1] + t0 * dy];
    let b = [p0[0] + t1 * dx, p0[1] + t1 * dy];
    Some((a, b))
}

fn connector_border_intrusion_with_segments(
    conn_bounds: Box2,
    connector_segments: &[([f64; 2], [f64; 2])],
    other_bounds: Box2,
) -> Option<(f64, f64, f64)> {
    const MIN_INTRUSION_PX: f64 = 4.0;
    const MIN_TARGET_EXTENT_PX: f64 = 8.0;

    let other_w = (other_bounds.x1 - other_bounds.x0).max(0.0);
    let other_h = (other_bounds.y1 - other_bounds.y0).max(0.0);
    if other_w < MIN_TARGET_EXTENT_PX || other_h < MIN_TARGET_EXTENT_PX {
        return None;
    }
    if connector_segments.is_empty() {
        return connector_border_intrusion(conn_bounds, other_bounds);
    }

    let mut total_len = 0.0_f64;
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for &(p0, p1) in connector_segments {
        if let Some((a, b)) = clip_segment_to_box(p0, p1, other_bounds) {
            total_len += (b[0] - a[0]).hypot(b[1] - a[1]);
            min_x = min_x.min(a[0]).min(b[0]);
            max_x = max_x.max(a[0]).max(b[0]);
            min_y = min_y.min(a[1]).min(b[1]);
            max_y = max_y.max(a[1]).max(b[1]);
        }
    }

    if total_len <= MIN_INTRUSION_PX {
        return None;
    }
    let overlap_x = (max_x - min_x).max(0.0);
    let overlap_y = (max_y - min_y).max(0.0);
    Some((total_len, overlap_x, overlap_y))
}

pub(crate) fn rule_connector_border_clearance(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    struct ClearanceHit {
        time_s: f64,
        intrusion_px: f64,
        overlap_x: f64,
        overlap_y: f64,
        conn_bounds: Box2,
        other_bounds: Box2,
    }

    const MAX_ISSUES_PER_SCENE: usize = 24;
    let mut best: BTreeMap<(String, String, String), ClearanceHit> = BTreeMap::new();

    for frame in facts.all_frames() {
        if frame.scope.is_transition() {
            continue;
        }
        let connectors: Vec<_> = frame
            .actors
            .iter()
            .filter_map(|af| {
                let actor = facts.actor(&af.scene, &af.label)?;
                let bounds = af.bounds?;
                (actor.is_connector
                    && actor.visual
                    && !actor.is_non_content
                    && !actor.is_background
                    && !actor.in_space3d
                    && af.opacity.unwrap_or(0.0) > 0.01
                    && af.padded_on_frame_fraction > 0.0
                    && af.draw_commands != Some(0))
                .then_some((actor, bounds, af.connector_segments.as_slice()))
            })
            .collect();
        if connectors.is_empty() {
            continue;
        }
        let shapes: Vec<_> = frame
            .actors
            .iter()
            .filter_map(|af| {
                let actor = facts.actor(&af.scene, &af.label)?;
                let bounds = af.bounds?;
                (actor.visual
                    && !actor.is_connector
                    && !actor.is_text
                    && !actor.is_non_content
                    && !actor.is_background
                    && !actor.is_group_like
                    && !actor.is_effect_scope
                    && !actor.in_space3d
                    && matches!(
                        actor.category,
                        ActorCategory::Shape | ActorCategory::Container | ActorCategory::Plot
                    )
                    && af.opacity.unwrap_or(0.0) > 0.01
                    && af.on_frame_fraction > 0.0
                    && af.draw_commands != Some(0))
                .then_some((actor, bounds))
            })
            .collect();

        for &(conn_actor, conn_bounds, conn_segments) in &connectors {
            for &(other_actor, other_bounds) in &shapes {
                if conn_actor.scene != other_actor.scene || conn_actor.label == other_actor.label {
                    continue;
                }
                if overlap_relation(conn_actor, other_actor, frame) != "independent" {
                    continue;
                }
                if is_backdrop_panel_for(other_actor, other_bounds, conn_actor, conn_bounds, frame)
                {
                    continue;
                }
                let Some((intrusion_px, overlap_x, overlap_y)) =
                    connector_border_intrusion_with_segments(
                        conn_bounds,
                        conn_segments,
                        other_bounds,
                    )
                else {
                    continue;
                };
                let key =
                    (conn_actor.scene.clone(), conn_actor.label.clone(), other_actor.label.clone());
                let replace =
                    best.get(&key).is_none_or(|existing| intrusion_px > existing.intrusion_px);
                if replace {
                    best.insert(
                        key,
                        ClearanceHit {
                            time_s: frame.time_s,
                            intrusion_px,
                            overlap_x,
                            overlap_y,
                            conn_bounds,
                            other_bounds,
                        },
                    );
                }
            }
        }
    }

    let mut by_scene: BTreeMap<String, Vec<(String, String, ClearanceHit)>> = BTreeMap::new();
    for ((scene, conn_label, other_label), hit) in best {
        by_scene.entry(scene).or_default().push((conn_label, other_label, hit));
    }
    for (scene, mut hits) in by_scene {
        hits.sort_by(|a, b| {
            b.2.intrusion_px
                .total_cmp(&a.2.intrusion_px)
                .then_with(|| a.0.cmp(&b.0))
                .then_with(|| a.1.cmp(&b.1))
        });
        hits.truncate(MAX_ISSUES_PER_SCENE);
        for (conn_label, other_label, hit) in hits {
            let line = source_line(facts, &scene, &conn_label);
            out.push(RuleIssue {
                rule_id: "connector.border-clearance",
                severity: rule_severity("connector.border-clearance"),
                persistence: Persistence::Held,
                fix_hint: Some(FixHint {
                    kind: "add_clearance",
                    target: Some(conn_label.clone()),
                    source_line: line,
                    snippet: Some(format!(
                        "// shorten `{conn_label}` or add ~{:.0}px endpoint clearance/padding away from `{other_label}`",
                        hit.intrusion_px.ceil() + 4.0
                    )),
                    marker: None,
                    applicability: Some("maybe"),
                }),
                waived_by: None,
                scene: Some(scene.clone()),
                time_s: Some(hit.time_s),
                actors: vec![conn_label.to_string(), other_label.to_string()],
                source_line: line,
                message: format!(
                    "`{conn_label}` intrudes {:.1}px into `{other_label}` at {:.2}s; add endpoint clearance or padding.",
                    hit.intrusion_px, hit.time_s
                ),
                evidence: serde_json::json!({
                    "connector": conn_label,
                    "target": other_label,
                    "intrusion_px": hit.intrusion_px,
                    "overlap_x_px": hit.overlap_x,
                    "overlap_y_px": hit.overlap_y,
                    "connector_bounds": hit.conn_bounds.coordinates(),
                    "target_bounds": hit.other_bounds.coordinates(),
                }),
                suggestion: "Shorten the arrow/connector endpoints or add clearance/padding so it                              stops cleanly outside the sibling shape/panel border."
                    .to_string(),
                baseline_state: None,
            });
        }
    }
}

const RAW_LATEX_COMMANDS: &[&str] = &[
    "frac",
    "dfrac",
    "tfrac",
    "sqrt",
    "sum",
    "prod",
    "int",
    "oint",
    "lim",
    "infty",
    "partial",
    "nabla",
    "cdot",
    "times",
    "pm",
    "mp",
    "leq",
    "le",
    "geq",
    "ge",
    "neq",
    "ne",
    "approx",
    "equiv",
    "sim",
    "propto",
    "to",
    "rightarrow",
    "leftarrow",
    "Rightarrow",
    "Leftarrow",
    "iff",
    "forall",
    "exists",
    "in",
    "notin",
    "subset",
    "subseteq",
    "cup",
    "cap",
    "hat",
    "bar",
    "vec",
    "tilde",
    "overline",
    "underline",
    "mathbb",
    "mathcal",
    "mathrm",
    "mathbf",
    "text",
    "left",
    "right",
    "alpha",
    "beta",
    "gamma",
    "delta",
    "epsilon",
    "varepsilon",
    "zeta",
    "eta",
    "theta",
    "vartheta",
    "iota",
    "kappa",
    "lambda",
    "mu",
    "nu",
    "xi",
    "pi",
    "rho",
    "sigma",
    "tau",
    "phi",
    "varphi",
    "chi",
    "psi",
    "omega",
    "Gamma",
    "Delta",
    "Theta",
    "Lambda",
    "Xi",
    "Pi",
    "Sigma",
    "Phi",
    "Psi",
    "Omega",
];

pub(crate) fn detect_raw_math_token(text: &str) -> Option<(String, &'static str)> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        // 1. Raw LaTeX command such as `\frac`, `\alpha`, `\leq`.
        if bytes[i] == b'\\' && (i == 0 || bytes[i - 1] != b'\\') {
            let mut end = i + 1;
            while end < len && bytes[end].is_ascii_alphabetic() {
                end += 1;
            }
            if end > i + 1 {
                let cmd = &text[i + 1..end];
                if RAW_LATEX_COMMANDS.contains(&cmd) {
                    return Some((text[i..end].to_string(), "latex_command"));
                }
            }
            i = end.max(i + 1);
            continue;
        }

        // 2. Raw TeX braced superscript `^{...}` attached to an identifier or closing paren.
        if bytes[i] == b'^'
            && i > 0
            && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b')')
            && i + 2 < len
            && bytes[i + 1] == b'{'
            && let Some(close_rel) = text[i + 2..].find('}')
            && close_rel > 0
        {
            let start = i - 1;
            let end = i + 2 + close_rel + 1;
            return Some((text[start..end].to_string(), "ascii_superscript"));
        }

        // 3. Standalone single-letter ASCII subscript such as `x_A`, `h_1`, `a_{i+1}`.
        // Reject multi-letter snake_case prefixes (`max_x`, `fig_1`) and long word suffixes (`x_axis`).
        if bytes[i] == b'_' && i > 0 && bytes[i - 1].is_ascii_alphabetic() {
            let prev_is_ident =
                i >= 2 && (bytes[i - 2].is_ascii_alphanumeric() || bytes[i - 2] == b'_');
            if !prev_is_ident && i + 1 < len {
                if bytes[i + 1] == b'{'
                    && let Some(close_rel) = text[i + 2..].find('}')
                    && close_rel > 0
                {
                    let end = i + 2 + close_rel + 1;
                    return Some((text[i - 1..end].to_string(), "ascii_subscript"));
                }
                let mut end = i + 1;
                while end < len && bytes[end].is_ascii_alphanumeric() {
                    end += 1;
                }
                let sub_len = end - (i + 1);
                let next_is_underscore = end < len && bytes[end] == b'_';
                if (1..=2).contains(&sub_len) && !next_is_underscore {
                    return Some((text[i - 1..end].to_string(), "ascii_subscript"));
                }
            }
        }
        i += 1;
    }
    None
}

pub(crate) fn rule_text_raw_math_syntax(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    for actor in facts
        .actors
        .iter()
        .filter(|actor| !actor.is_non_content && !actor.plain_text_strings.is_empty())
    {
        let Some((sample_text, token, kind)) = actor
            .plain_text_strings
            .iter()
            .find_map(|s| detect_raw_math_token(s).map(|(tok, kind)| (s, tok, kind)))
        else {
            continue;
        };
        out.push(RuleIssue {
            rule_id: "text.raw-math-syntax",
            severity: rule_severity("text.raw-math-syntax"),
            persistence: Persistence::Held,
            fix_hint: Some(FixHint {
                kind: "use_math_or_unicode",
                target: Some(actor.label.clone()),
                source_line: actor.source_line,
                snippet: Some(format!(
                    "// replace raw math token `{token}` in `{}` with `Math(...)` or Unicode glyphs",
                    actor.label
                )),
                marker: None,
                applicability: Some("maybe"),
            }),
            waived_by: None,
            scene: Some(actor.scene.clone()),
            time_s: None,
            actors: vec![actor.label.clone()],
            source_line: actor.source_line,
            message: format!(
                "`{}` contains raw math syntax `{token}` inside plain `Text(...)`.",
                actor.label
            ),
            evidence: serde_json::json!({
                "token": token,
                "kind": kind,
                "text": sample_text,
            }),
            suggestion: "Use `Math(...)` for TeX expressions or Unicode glyphs (e.g. `x₁`, `α`, `≤`) in `Text(...)`."
                .to_string(),
            baseline_state: None,
        });
    }
}

#[cfg(test)]
mod raw_math_tests {
    use super::detect_raw_math_token;

    #[test]
    fn detects_raw_ascii_subscripts_and_latex_commands() {
        assert_eq!(
            detect_raw_math_token("Flow x_A + x_B = 1"),
            Some(("x_A".to_string(), "ascii_subscript"))
        );
        assert_eq!(
            detect_raw_math_token("Hash h_1(k) = 3"),
            Some(("h_1".to_string(), "ascii_subscript"))
        );
        assert_eq!(
            detect_raw_math_token("a_{i+1} = b"),
            Some(("a_{i+1}".to_string(), "ascii_subscript"))
        );
        assert_eq!(
            detect_raw_math_token(r"P = \frac{1}{2}"),
            Some((r"\frac".to_string(), "latex_command"))
        );
        assert_eq!(
            detect_raw_math_token(r"Rate \alpha = 0.01"),
            Some((r"\alpha".to_string(), "latex_command"))
        );
        assert_eq!(
            detect_raw_math_token("O(n^{2})"),
            Some(("n^{2}".to_string(), "ascii_superscript"))
        );
    }

    #[test]
    fn ignores_snake_case_and_unicode_math() {
        assert_eq!(detect_raw_math_token("max_width = 320"), None);
        assert_eq!(detect_raw_math_token("fig_1_example.gif"), None);
        assert_eq!(detect_raw_math_token("x_axis and y_pos"), None);
        assert_eq!(detect_raw_math_token("h₁(k) = 3, xₐ + xᵦ = 1, α ≤ 0.05"), None);
        assert_eq!(detect_raw_math_token("2^n states"), None);
    }
}


pub(crate) fn rule_audio_tail_buffer(facts: &ReviewFacts, out: &mut Vec<RuleIssue>) {
    for scene in &facts.target.scenes {
        let Some(audio_end_s) = scene.audio_max_end_s else {
            continue;
        };
        let min_duration_s = audio_end_s + 1.0;
        if scene.duration_s + 1e-6 < min_duration_s {
            let suggested_s = audio_end_s + 1.5;
            out.push(RuleIssue {
                rule_id: "audio.tail-buffer",
                severity: rule_severity("audio.tail-buffer"),
                persistence: Persistence::Held,
                fix_hint: Some(FixHint {
                    kind: "extend_duration",
                    target: None,
                    source_line: None,
                    snippet: Some(format!("config {{ duration: {suggested_s:.1} }}")),
                    marker: None,
                    applicability: Some("maybe"),
                }),
                waived_by: None,
                scene: Some(scene.name.clone()),
                time_s: Some(scene.start_s + scene.duration_s),
                actors: Vec::new(),
                source_line: None,
                message: format!(
                    "Scene `{}` ends at {:.2}s with less than 1.0s tail buffer after audio ends at {:.2}s.",
                    scene.name, scene.duration_s, audio_end_s
                ),
                evidence: serde_json::json!({
                    "scene": scene.name,
                    "scene_duration_s": scene.duration_s,
                    "audio_end_s": audio_end_s,
                    "recommended_min_s": min_duration_s,
                }),
                suggestion: format!(
                    "Extend scene duration to at least {:.1}s so narration settles cleanly before cutting.",
                    suggested_s
                ),
                baseline_state: None,
            });
        }
    }
}
