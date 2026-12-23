//! Freeze actor handles inside plot and variable captures after the build
//! environment is bound to the completed World.

use crate::timeline::Timeline;
use crate::timeline::env::{ActorCaptureRebinder, Value};
use crate::timeline::plan_value::ActorRef;
use crate::timeline::plot::FuncSource;

/// Resolve against the completed environment before applying any writes. Only
/// changed tracks/payloads are touched, so the frame cache is invalidated once.
pub(super) fn rebind_plot_actor_captures(timeline: &mut Timeline) {
    let mut rebinder = ActorCaptureRebinder::new(|label| match timeline.env.get_ref(label) {
        Some(Value::ActorRef(bound)) => Some(bound.clone()),
        _ => None,
    });
    let mut plots = Vec::new();
    let mut transitions = Vec::new();
    let mut variables = Vec::new();
    let world = timeline.world();
    for (_, id) in world.tracks.iter() {
        let Some(payload) = world.plot_payload(id) else {
            continue;
        };
        if let Some(plot) = &payload.procedural_plot
            && let Some(updated) = rebinder.captures(&plot.extra_captures)
        {
            plots.push((id, updated));
        }
        for (index, transition) in payload.func_transitions.iter().enumerate() {
            let from = rebind_source(&transition.from, &mut rebinder);
            let to = rebind_source(&transition.to, &mut rebinder);
            if from.is_some() || to.is_some() {
                transitions.push((id, index, from, to));
            }
        }
    }
    for (name, track) in timeline.variable_tracks.iter() {
        for (&time_ms, value) in &track.keyframes {
            if let Some(updated) = rebinder.value(value) {
                variables.push((name.clone(), time_ms, updated));
            }
        }
    }

    if !plots.is_empty() || !transitions.is_empty() {
        let world = timeline.world_mut();
        for (id, updated) in plots {
            if let Some(plot) = world.plot_payload_mut(id).and_then(|p| p.procedural_plot.as_mut())
            {
                plot.extra_captures = updated;
            }
        }
        for (id, index, from, to) in transitions {
            if let Some(payload) = world.plot_payload_mut(id) {
                let transition = &mut payload.func_transitions[index];
                if let Some(source) = from {
                    transition.from = source;
                }
                if let Some(source) = to {
                    transition.to = source;
                }
            }
        }
    } else if !variables.is_empty() {
        timeline.invalidate_frame_cache();
    }
    for (name, time_ms, updated) in variables {
        if let Some(track) = std::sync::Arc::make_mut(&mut timeline.variable_tracks).get_mut(&name)
        {
            track.keyframes.insert(time_ms, updated);
        }
    }
}

fn rebind_source(
    source: &FuncSource,
    rebinder: &mut ActorCaptureRebinder<impl Fn(&str) -> Option<ActorRef>>,
) -> Option<FuncSource> {
    match source {
        FuncSource::Compiled(args, body, captures) => rebinder
            .captures(captures)
            .map(|updated| FuncSource::Compiled(args.clone(), body.clone(), updated)),
        FuncSource::Blend {
            from,
            to,
            frozen_progress,
        } => {
            let new_from = rebind_source(from, rebinder);
            let new_to = rebind_source(to, rebinder);
            if new_from.is_none() && new_to.is_none() {
                return None;
            }
            Some(FuncSource::Blend {
                from: new_from.map(Box::new).unwrap_or_else(|| from.clone()),
                to: new_to.map(Box::new).unwrap_or_else(|| to.clone()),
                frozen_progress: *frozen_progress,
            })
        },
    }
}
