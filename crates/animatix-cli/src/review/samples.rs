//! Sample-time selection for `animatix audit`.
//!
//! `auto` reuses the storyboard's beat picker (start, keyframe beats near an
//! even grid, rest frame); `keyframes` takes the complete keyframe set (thinned
//! to `--max-frames` when necessary); `events` collects event boundaries
//! (keyframes, named cues, actions, transitions) plus interval midpoints;
//! a numeric value is an even grid.

use animatix::composition::BuildTarget;

use super::types::SampleSpec;

/// Hard upper bound on supplemental structural probe frames per audit run.
pub(crate) const MAX_PROBE_FRAMES: usize = 64;

/// Planned base sample grid with truncation metadata.
#[derive(Clone, Debug)]
pub(crate) struct SamplePlan {
    pub times: Vec<f64>,
    pub max_frames: usize,
    pub requested_count: usize,
    pub capped: bool,
}

/// Duration used by review: declared duration when set, otherwise the
/// keyframe-inferred length. Multi-scene files use the composition total.
pub(crate) fn target_duration_s(target: &BuildTarget) -> f64 {
    match target {
        BuildTarget::SingleScene(timeline) => timeline.playback_duration_seconds(),
        BuildTarget::MultiScene(composition) => composition.global_duration_s,
    }
}

/// All keyframe beat times in global seconds.
pub(crate) fn all_keyframe_times(target: &BuildTarget) -> Vec<f64> {
    let mut times = match target {
        BuildTarget::SingleScene(timeline) => timeline.keyframe_times_s(),
        BuildTarget::MultiScene(composition) => {
            let mut times = Vec::new();
            for (name, scene) in &composition.scenes {
                let start_s = composition.scene_start_times.get(name).copied().unwrap_or(0.0);
                times.push(start_s);
                for t in scene.timeline.keyframe_times_s() {
                    if t <= scene.duration_s + 1e-6 {
                        times.push(animatix::time::add_seconds(start_s, t));
                    }
                }
            }
            times
        },
    };
    sort_and_dedup(&mut times, 1e-6);
    times
}

/// Resolve a named beat/cue in a single-scene or multi-scene target, returning
/// `(scene_name, local_time_s, global_time_s)`.
#[allow(dead_code)]
pub(crate) fn resolve_scene_cue(
    target: &BuildTarget,
    scene_filter: Option<&str>,
    cue_name: &str,
) -> Option<(String, f64, f64)> {
    match target {
        BuildTarget::SingleScene(timeline) => {
            if scene_filter.is_some_and(|s| s != "main") {
                return None;
            }
            timeline
                .named_cues()
                .find(|(name, _)| *name == cue_name)
                .map(|(_, local_s)| ("main".to_string(), local_s, local_s))
        },
        BuildTarget::MultiScene(composition) => {
            let mut ordered: Vec<(&String, f64)> = composition
                .scene_start_times
                .iter()
                .map(|(name, &start)| (name, start))
                .collect();
            ordered.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(b.0)));
            for (name, start_s) in ordered {
                if scene_filter.is_some_and(|filter| filter != name) {
                    continue;
                }
                let Some(scene) = composition.scenes.get(name) else {
                    continue;
                };
                if let Some((_, local_s)) = scene
                    .timeline
                    .named_cues()
                    .find(|(cue, t)| *cue == cue_name && *t <= scene.duration_s + 1e-6)
                {
                    let global_s = animatix::time::add_seconds(start_s, local_s);
                    return Some((name.clone(), local_s, global_s));
                }
            }
            None
        },
    }
}

/// Collect event boundaries (keyframes, scene-local cues, action start/mid/end,
/// transition boundaries/midpoints) plus interval midpoints for `SampleSpec::Events`.
fn collect_event_and_midpoint_times(target: &BuildTarget, duration_s: f64) -> Vec<f64> {
    let mut boundaries = vec![0.0, duration_s];
    boundaries.extend(all_keyframe_times(target));

    match target {
        BuildTarget::SingleScene(timeline) => {
            for (_, cue_s) in timeline.named_cues() {
                boundaries.push(cue_s.clamp(0.0, duration_s));
            }
            push_action_boundaries(timeline, 0.0, duration_s, &mut boundaries);
        },
        BuildTarget::MultiScene(composition) => {
            for (name, scene) in &composition.scenes {
                let start_s = composition.scene_start_times.get(name).copied().unwrap_or(0.0);
                let end_s = animatix::time::add_seconds(start_s, scene.duration_s).min(duration_s);
                boundaries.push(start_s.clamp(0.0, duration_s));
                boundaries.push(end_s.clamp(0.0, duration_s));
                for (_, cue_local_s) in scene.timeline.named_cues() {
                    if cue_local_s <= scene.duration_s + 1e-6 {
                        boundaries.push(
                            animatix::time::add_seconds(start_s, cue_local_s)
                                .clamp(0.0, duration_s),
                        );
                    }
                }
                push_action_boundaries(&scene.timeline, start_s, duration_s, &mut boundaries);
            }
            for edge in composition.edges.values() {
                if edge.transition.duration_ms == 0 {
                    continue;
                }
                if let Some(&start_s) = composition.scene_start_times.get(&edge.to_scene) {
                    let dur_s = edge.transition.duration_ms as f64 / 1000.0;
                    boundaries.push(start_s.clamp(0.0, duration_s));
                    boundaries.push(
                        animatix::time::add_seconds(start_s, dur_s * 0.5).clamp(0.0, duration_s),
                    );
                    boundaries
                        .push(animatix::time::add_seconds(start_s, dur_s).clamp(0.0, duration_s));
                }
            }
        },
    }

    sort_and_dedup(&mut boundaries, 1e-4);

    let mut with_midpoints = boundaries.clone();
    for pair in boundaries.windows(2) {
        if pair[1] - pair[0] > 0.05 {
            with_midpoints.push((pair[0] + pair[1]) * 0.5);
        }
    }
    sort_and_dedup(&mut with_midpoints, 1e-4);
    with_midpoints
}

fn push_action_boundaries(
    timeline: &animatix::timeline::Timeline,
    scene_start_s: f64,
    duration_s: f64,
    out: &mut Vec<f64>,
) {
    for event in &timeline.action_events {
        let start = animatix::time::add_seconds(scene_start_s, event.start_time_ms as f64 / 1000.0);
        let dur = event.duration_ms as f64 / 1000.0;
        out.push(start.clamp(0.0, duration_s));
        if dur > 0.01 {
            out.push((start + dur * 0.5).clamp(0.0, duration_s));
            out.push((start + dur).clamp(0.0, duration_s));
        }
    }
}

/// Compute the base sample plan (times + cap metadata) for `--samples`.
pub(crate) fn compute_sample_plan(
    target: &BuildTarget,
    spec: &SampleSpec,
    max_frames: usize,
) -> SamplePlan {
    let duration_s = target_duration_s(target);
    let cap = max_frames.max(2);
    if duration_s <= 0.001 {
        return SamplePlan {
            times: vec![0.0],
            max_frames: cap,
            requested_count: 1,
            capped: false,
        };
    }

    let (mut times, requested_count) = match spec {
        SampleSpec::Auto => {
            let auto = crate::commands::storyboard::compute_auto_storyboard_times(target, cap);
            let count = auto.len();
            (auto, count)
        },
        SampleSpec::Keyframes => {
            let mut keyframes = all_keyframe_times(target);
            keyframes.insert(0, 0.0);
            keyframes.push(duration_s);
            sort_and_dedup(&mut keyframes, 1e-6);
            let requested = keyframes.len();
            (thin_to_cap(keyframes, cap), requested)
        },
        SampleSpec::Events => {
            let events = collect_event_and_midpoint_times(target, duration_s);
            let requested = events.len();
            (thin_to_cap(events, cap), requested)
        },
        SampleSpec::Count(count) => {
            let n = (*count).clamp(2, cap);
            let grid = (0..n).map(|i| duration_s * i as f64 / (n - 1) as f64).collect();
            (grid, *count)
        },
    };

    sort_and_dedup(&mut times, 1e-6);
    let capped = requested_count > times.len();
    SamplePlan {
        times,
        max_frames: cap,
        requested_count,
        capped,
    }
}

/// Compute the base sample grid for `--samples`.
#[cfg(test)]
pub(crate) fn compute_sample_times(
    target: &BuildTarget,
    spec: &SampleSpec,
    max_frames: usize,
) -> Vec<f64> {
    compute_sample_plan(target, spec, max_frames).times
}

/// Deduplicate and bound supplemental structural probe timestamps to `max_probes`.
pub(crate) fn cap_probe_times(
    mut probe_times: Vec<f64>,
    max_probes: usize,
) -> (Vec<f64>, usize, bool) {
    sort_and_dedup(&mut probe_times, 1e-4);
    let requested = probe_times.len();
    if requested <= max_probes {
        return (probe_times, requested, false);
    }
    let thinned = if max_probes < 2 {
        probe_times.into_iter().take(max_probes).collect()
    } else {
        thin_to_cap(probe_times, max_probes)
    };
    (thinned, requested, true)
}

fn sort_and_dedup(times: &mut Vec<f64>, eps: f64) {
    times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    times.dedup_by(|a, b| (*a - *b).abs() <= eps);
}

/// Keep the first/last sample and thin the interior evenly.
fn thin_to_cap(times: Vec<f64>, cap: usize) -> Vec<f64> {
    if times.len() <= cap || cap < 2 {
        return times;
    }
    let last_index = times.len() - 1;
    (0..cap)
        .map(|i| {
            let index = (i * last_index).div_ceil(cap - 1).min(last_index);
            times[index]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single_target(source: &str) -> BuildTarget {
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "parse errors: {errors:?}");
        let report = animatix::timeline::Timeline::build_with_diagnostics(
            &ast.expect("ast"),
            &std::collections::HashMap::new(),
        );
        BuildTarget::SingleScene(report.output)
    }

    #[test]
    fn numeric_sampling_is_even_and_includes_endpoints() {
        let target = single_target(
            "#0s\nbox: Rect, at: (0, 0), size: (10, 10)\n#2s\nfade_in(target: box, duration: 1s)\n",
        );
        let times = compute_sample_times(&target, &SampleSpec::Count(5), 16);
        assert_eq!(times.len(), 5);
        assert!(times[0].abs() < f64::EPSILON);
        assert!((times.last().copied().unwrap() - target_duration_s(&target)).abs() < 0.001);
    }

    #[test]
    fn keyframe_sampling_includes_start_and_rest_and_respects_cap() {
        let target = single_target(
            "#0s\nbox: Rect, at: (0, 0), size: (10, 10)\n#1s\nfade_in(target: box, duration: 500ms)\n#3s\nfade_out(target: box, duration: 500ms)\n",
        );
        let times = compute_sample_times(&target, &SampleSpec::Keyframes, 4);
        assert!(times.len() <= 4);
        assert_eq!(times[0], 0.0);
        assert!((times.last().copied().unwrap() - target_duration_s(&target)).abs() < 0.001);
    }

    #[test]
    fn events_sampling_includes_boundaries_and_midpoints_and_reports_caps() {
        let target = single_target(
            "#0s\nbox: Rect, at: (0, 0), size: (10, 10)\n#2s\nfade_in(target: box, duration: 1s)\n",
        );
        let plan = compute_sample_plan(&target, &SampleSpec::Events, 32);
        assert!(!plan.capped);
        // Should include 0.0, midpoint 1.0, action start 2.0, action mid 2.5, end 3.0
        assert!(plan.times.iter().any(|&t| (t - 1.0).abs() < 0.01));
        assert!(plan.times.iter().any(|&t| (t - 2.5).abs() < 0.01));

        let capped_plan = compute_sample_plan(&target, &SampleSpec::Events, 3);
        assert!(capped_plan.capped);
        assert_eq!(capped_plan.times.len(), 3);
        assert!(capped_plan.requested_count > 3);
    }

    #[test]
    fn probe_times_respect_max_probe_frames_cap() {
        let raw: Vec<f64> = (0..100).map(|i| i as f64 * 0.1).collect();
        let (capped, requested, was_capped) = cap_probe_times(raw, MAX_PROBE_FRAMES);
        assert!(was_capped);
        assert_eq!(requested, 100);
        assert_eq!(capped.len(), MAX_PROBE_FRAMES);
    }

    #[test]
    fn zero_duration_is_a_single_start_sample() {
        let target = single_target("#0s\nbox: Rect, at: (0, 0), size: (10, 10)\n");
        for spec in [
            SampleSpec::Auto,
            SampleSpec::Keyframes,
            SampleSpec::Events,
            SampleSpec::Count(8),
        ] {
            assert_eq!(compute_sample_times(&target, &spec, 8), vec![0.0]);
        }
    }
}
