//! Resolve walk order, transition duration floors, timing maps, and carry rebuilds.

use std::collections::BTreeMap;

use super::builder::SceneCollection;
use super::edges::compute_walk_order;
use super::*;

/// Fit transitions, then rebuild scenes receiving carry. Rebuild diagnostics
/// replace those from the first pass.
pub(super) fn resolve_timing(
    namespaces: &std::collections::HashMap<String, Namespace>,
    options: &BuildOptions<'_>,
    state: &mut SceneCollection,
) {
    // Even a scene without keyframes must last through its incoming transition;
    // otherwise its zero duration clamps playback before outgoing actions finish.
    let mut reverse_edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (from, edge) in &state.edges {
        reverse_edges.entry(edge.to_scene.clone()).or_default().push(from.clone());
    }
    let mut duration_floors = BTreeMap::new();
    for scene in state.scenes.values_mut() {
        if scene.explicit_duration_s.is_some() {
            continue;
        }
        let incoming_s = reverse_edges
            .get(&scene.name)
            .and_then(|preds| preds.first())
            .and_then(|pred| state.edges.get(pred))
            .map(|edge| edge.transition.duration_ms as f64 / 1000.0)
            .unwrap_or(0.0);
        let play_s = state.play_targets.get(&scene.name).map_or(0.0, |play| play.marker_s);
        let floor_s = incoming_s.max(play_s).max(1.0 / 60.0);
        scene.duration_s = scene.duration_s.max(floor_s);
        duration_floors.insert(scene.name.clone(), floor_s);
    }

    let walk_order = compute_walk_order(
        &state.declaration_order,
        &state.edges,
        &state.scenes,
        &mut state.diagnostics,
    );
    state.walk_order = walk_order.clone();

    inject_carried_state(namespaces, options, &walk_order, &reverse_edges, &duration_floors, state);

    for (name, play) in &state.play_targets {
        let Some(span) = play.standalone_marker else {
            continue;
        };
        let Some(scene) = state.scenes.get(name) else {
            continue;
        };
        let marker_ms = crate::time::sample_tick_millis(play.marker_s);
        let end_ms = crate::time::sample_tick_millis(scene.duration_s);
        let overlap_ms = play.transition.as_ref().map_or(0, |t| t.duration_ms);
        if marker_ms != end_ms && marker_ms != end_ms.saturating_sub(overlap_ms) {
            let mut diagnostic = Diagnostic::warning(
                DiagnosticCode::PlayMarkerOutsideSceneEnd,
                DiagnosticPhase::Build,
                format!(
                    "The {}s marker before `play {}` does not schedule the scene change. \
                     Scene '{name}' ends at {}s. Set its duration to choose the cut or transition end.",
                    play.marker_s, play.name, scene.duration_s,
                ),
            )
            .with_ast_span(Some(span))
            .with_subject(name);
            if let Some(path) = &scene.source_path {
                diagnostic = diagnostic.with_path(path);
            }
            state.diagnostics.push(diagnostic);
        }
    }

    // Warn when persistent targets have no successor.
    if let Some(last_scene_name) = walk_order.last()
        && let Some(last_scene) = state.scenes.get(last_scene_name)
    {
        for (label, flag) in last_scene.timeline.persistence_flags_iter() {
            if flag {
                let has_outgoing = state.edges.contains_key(last_scene_name);
                if !has_outgoing {
                    // `persist camera` targets the scene transform, not an actor.
                    let subject = if label == animatix_core::property::CAMERA_TARGET {
                        "The scene camera".to_string()
                    } else {
                        format!("Actor '{}'", label)
                    };
                    state.diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::PersistTargetNotCarried,
                            DiagnosticPhase::Build,
                            format!(
                                "{} is persisted in scene '{}' but has no \
                                     successor scene to carry into.",
                                subject, last_scene_name,
                            ),
                        )
                        .with_subject(last_scene_name),
                    );
                }
            }
        }
    }
}

/// Rebuild a scene with its walk predecessor’s carry bag. If nothing persists,
/// the first-pass timeline is already authoritative.
fn inject_carried_state(
    namespaces: &std::collections::HashMap<String, Namespace>,
    options: &BuildOptions<'_>,
    walk_order: &[String],
    reverse_edges: &BTreeMap<String, Vec<String>>,
    duration_floors: &BTreeMap<String, f64>,
    state: &mut SceneCollection,
) {
    let default_dims = [
        crate::timeline::SceneDimensions::default().width as f64,
        crate::timeline::SceneDimensions::default().height as f64,
    ];

    for i in 1..walk_order.len() {
        let scene_name = walk_order[i].clone();
        let pred_name = walk_order[i - 1].clone();

        let has_successor = i + 1 < walk_order.len();

        if let Some(preds) = reverse_edges.get(&scene_name)
            && preds.len() > 1
        {
            state.diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::CarryAmbiguousPredecessor,
                    DiagnosticPhase::Build,
                    format!(
                        "Scene '{}' is targeted by {} predecessor scenes; \
                             carry bag uses walk-order predecessor '{}' only.",
                        scene_name,
                        preds.len(),
                        pred_name,
                    ),
                )
                .with_subject(&scene_name),
            );
        }

        if !has_successor && let Some(pred) = state.scenes.get(&pred_name) {
            for (label, flag) in pred.timeline.persistence_flags_iter() {
                if flag {
                    state.diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::PersistTargetNotCarried,
                            DiagnosticPhase::Build,
                            format!(
                                "Actor '{}' is persisted in scene '{}' but has no \
                                     successor scene to carry into.",
                                label, pred_name,
                            ),
                        )
                        .with_subject(&pred_name),
                    );
                }
            }
        }

        let (carry_bag, pred_duration_ms, pred_timeline_clone) = {
            let pred = match state.scenes.get(&pred_name) {
                Some(s) => s,
                None => continue,
            };
            let ms = crate::time::sample_tick_millis(pred.duration_s);
            let bag = pred.timeline.compute_carry_bag(ms, has_successor);
            // Camera-only carry also requires rebuilding, despite an empty actor bag.
            if bag.entries.is_empty() && bag.camera.is_none() {
                continue; // nothing to carry — keep existing timeline
            }
            (bag, ms, pred.timeline.clone())
        };

        let merged_body = match state.merged_bodies.get(&scene_name) {
            Some(body) => body.clone(),
            None => continue,
        };

        // Use only the carry-aware diagnostics for the rebuilt scene.
        let scene_subject = format!("scene '{}'", scene_name);
        state
            .diagnostics
            .retain(|d| d.location.subject.as_deref() != Some(scene_subject.as_str()));

        let source = state.scene_sources.get(&scene_name).cloned();
        let mut scoped_options = super::builder::source_options(options, source.as_deref());
        scoped_options.instance_methods = state.scene_instance_methods.get(&scene_name);
        if let Some(context) = state.scene_function_contexts.get(&scene_name) {
            scoped_options.function_context = Some(context);
        }
        let scene_options = BuildOptions {
            draft_cue_times: scoped_options.draft_cue_times.for_scene(&scene_name),
            carry: Some(crate::timeline::CarryInput {
                bag: &carry_bag,
                source_timeline: &pred_timeline_clone,
                source_duration_ms: pred_duration_ms,
                dims: default_dims,
            }),
            ..scoped_options
        };
        let build_report = Timeline::build_with_options(&merged_body, namespaces, scene_options);

        state.diagnostics.extend(
            build_report
                .diagnostics
                .into_iter()
                .map(|d| d.with_subject(format!("scene '{}'", scene_name))),
        );

        let new_timeline = build_report.output;
        let inferred = new_timeline.duration_seconds();

        if let Some(scene) = state.scenes.get_mut(&scene_name) {
            let duration_s = scene.explicit_duration_s.unwrap_or_else(|| {
                inferred.max(duration_floors.get(&scene_name).copied().unwrap_or_default())
            });
            scene.timeline = new_timeline;
            scene.duration_s = duration_s;
        }
    }
}

/// Compute global start times, total duration and pause points.
pub(super) fn finalize_global_timeline(
    scenes: BTreeMap<String, CompositionScene>,
    walk_order: &[String],
    declaration_order: &[String],
    edges: &BTreeMap<String, SceneEdge>,
) -> Composition {
    let mut scene_start_times: BTreeMap<String, f64> = BTreeMap::new();
    let mut current_time: f64 = 0.0;

    for name in walk_order {
        if let Some(scene) = scenes.get(name) {
            scene_start_times.insert(name.clone(), current_time);
            current_time = crate::time::add_seconds(current_time, scene.duration_s);

            if let Some(edge) = edges.get(name)
                && edge.transition.duration_ms > 0
            {
                let overlap_s = (edge.transition.duration_ms as f64 / 1000.0).min(scene.duration_s);
                current_time = crate::time::add_seconds(current_time, -overlap_s);
            }
        }
    }

    let global_duration_s = current_time;

    let mut pause_points: Vec<f64> = Vec::new();
    for (name, start_s) in &scene_start_times {
        if let Some(scene) = scenes.get(name) {
            for &local_p in &scene.timeline.pause_points {
                pause_points.push(crate::time::add_seconds(*start_s, local_p as f64 / 1000.0));
            }
        }
    }
    pause_points.sort_unstable_by(f64::total_cmp);
    pause_points.dedup();

    Composition {
        scenes,
        declaration_order: declaration_order.to_vec(),
        playback_order: walk_order.to_vec(),
        edges: edges.clone(),
        global_duration_s,
        scene_start_times,
        pause_points,
    }
}
