//! Shared semantic beat extractor and dwell/CPS pacing analysis for storyboards,
//! CLI review plans, and the Studio GUI Storyboard panel.

use std::path::Path;

use crate::composition::BuildTarget;
use crate::timeline::Timeline;
use crate::timeline::property_track::TrackAccessor;

/// Threshold (in seconds) below which a non-terminal beat dwell is flagged as too short.
pub const SHORT_DWELL_THRESHOLD_S: f64 = 0.6;
/// Threshold (in characters per second) above which caption/speech speed is flagged as too fast.
pub const HIGH_CPS_THRESHOLD: f64 = 18.0;

/// One semantic beat on a single- or multi-scene [`BuildTarget`] timeline.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SemanticBeat {
    /// 1-based sequential beat index.
    pub beat_id: usize,
    /// Owning scene name (`"main"` for single-scene targets).
    pub scene: String,
    /// Human-readable beat label (cue name, transition label, marker, or keyframe timestamp).
    pub label: String,
    /// Beat category (`"scene_start"`, `"cue"`, `"transition"`, `"transcript_marker"`, `"transcript_segment"`, `"keyframe"`, `"mid"`, or `"rest"`).
    pub kind: String,
    /// Global composition timestamp in seconds.
    pub global_time_s: f64,
    /// Scene-local timestamp in seconds.
    pub local_time_s: f64,
    /// Dwell interval until the next beat (or end of target) in seconds, rounded to milliseconds.
    pub dwell_s: f64,
    /// True when this non-terminal beat dwells for less than [`SHORT_DWELL_THRESHOLD_S`].
    pub short_dwell: bool,
    /// Active transcript segment or subtitle cue text at this beat, if any.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub caption_or_speech: Option<String>,
    /// Estimated reading speed in characters per second, rounded to tenths.
    pub cps: f64,
    /// True when [`Self::cps`] exceeds [`HIGH_CPS_THRESHOLD`].
    pub high_cps: bool,
}

impl SemanticBeat {
    fn to_json_value(&self) -> serde_json::Value {
        let mut map = serde_json::Map::with_capacity(11);
        map.insert("beat_id".into(), serde_json::json!(self.beat_id));
        map.insert("scene".into(), serde_json::json!(self.scene));
        map.insert("label".into(), serde_json::json!(self.label));
        map.insert("kind".into(), serde_json::json!(self.kind));
        map.insert("global_time_s".into(), serde_json::json!(self.global_time_s));
        map.insert("local_time_s".into(), serde_json::json!(self.local_time_s));
        map.insert("dwell_s".into(), serde_json::json!(self.dwell_s));
        map.insert("short_dwell".into(), serde_json::json!(self.short_dwell));
        if let Some(text) = &self.caption_or_speech {
            map.insert("caption_or_speech".into(), serde_json::json!(text));
        }
        map.insert("cps".into(), serde_json::json!(self.cps));
        map.insert("high_cps".into(), serde_json::json!(self.high_cps));
        serde_json::Value::Object(map)
    }
}

#[derive(Clone, Debug)]
struct RawBeat {
    scene: String,
    label: String,
    kind: &'static str,
    global_time_s: f64,
    local_time_s: f64,
    priority: u8,
}

/// Return sorted, deduplicated global keyframe timestamps in seconds across `target`.
pub fn all_keyframe_times(target: &BuildTarget) -> Vec<f64> {
    let mut times = match target {
        BuildTarget::SingleScene(timeline) => timeline.keyframe_times_s(),
        BuildTarget::MultiScene(composition) => {
            let mut times = Vec::new();
            for (name, scene) in &composition.scenes {
                let start_s = composition.scene_start_times.get(name).copied().unwrap_or(0.0);
                times.push(start_s);
                for t in scene.timeline.keyframe_times_s() {
                    if t <= scene.duration_s + 1e-6 {
                        times.push(crate::time::add_seconds(start_s, t));
                    }
                }
            }
            times
        },
    };
    times.retain(|t| t.is_finite());
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup_by(|a, b| (*a - *b).abs() <= 1e-6);
    times
}

/// Extract ordered semantic beats across a single- or multi-scene [`BuildTarget`].
pub fn extract_semantic_beats(target: &BuildTarget, max_beats: Option<usize>) -> Vec<SemanticBeat> {
    let duration_s = target.duration_s().max(0.0);
    let mut raw = Vec::new();

    match target {
        BuildTarget::SingleScene(timeline) => {
            collect_timeline_beats("main", 0.0, duration_s, timeline, &mut raw);
        },
        BuildTarget::MultiScene(comp) => {
            let order = comp.playback_order();
            for (idx, scene_name) in order.iter().enumerate() {
                if let Some(scene) = comp.scenes.get(scene_name) {
                    let start_s = comp.scene_start_times.get(scene_name).copied().unwrap_or(0.0);
                    collect_timeline_beats(
                        scene_name,
                        start_s,
                        scene.duration_s,
                        &scene.timeline,
                        &mut raw,
                    );
                    let scene_end =
                        crate::time::add_seconds(start_s, scene.duration_s).min(duration_s);
                    let next_start = order
                        .get(idx + 1)
                        .and_then(|next| comp.scene_start_times.get(next).copied());
                    let pre_cut_margin = (scene.duration_s * 0.1).clamp(0.01, 0.05);
                    let default_rest_global = next_start
                        .map(|next_s| {
                            crate::time::add_seconds(next_s, -pre_cut_margin).max(start_s)
                        })
                        .unwrap_or(scene_end)
                        .min(scene_end);
                    let default_rest_local = (default_rest_global - start_s).max(0.0);
                    let rest_local = pick_chapter_rest_local(&scene.timeline, default_rest_local);
                    let rest_global =
                        crate::time::add_seconds(start_s, rest_local).min(default_rest_global);
                    if rest_global > start_s + 0.02 {
                        if let Some(mid_local) = pick_chapter_mid_local(&scene.timeline, rest_local)
                        {
                            let mid_global =
                                crate::time::add_seconds(start_s, mid_local).min(rest_global);
                            if mid_global > start_s + 0.02 && mid_global + 0.05 < rest_global {
                                raw.push(RawBeat {
                                    scene: scene_name.clone(),
                                    label: "mid".to_string(),
                                    kind: "mid",
                                    global_time_s: mid_global,
                                    local_time_s: mid_local,
                                    priority: 3,
                                });
                            }
                        }
                        raw.push(RawBeat {
                            scene: scene_name.clone(),
                            label: "rest".to_string(),
                            kind: "rest",
                            global_time_s: rest_global,
                            local_time_s: rest_local,
                            priority: 4,
                        });
                    }
                }
            }
            for (from_scene, edge) in &comp.edges {
                if edge.transition.duration_ms == 0 {
                    continue;
                }
                if let Some(&to_start_s) = comp.scene_start_times.get(&edge.to_scene) {
                    let mid_s = crate::time::add_seconds(
                        to_start_s,
                        edge.transition.duration_ms as f64 / 2000.0,
                    )
                    .clamp(0.0, duration_s);
                    raw.push(RawBeat {
                        scene: edge.to_scene.clone(),
                        label: format!("cut:{from_scene}->{}", edge.to_scene),
                        kind: "transition",
                        global_time_s: mid_s,
                        local_time_s: (mid_s - to_start_s).max(0.0),
                        priority: 2,
                    });
                }
            }
        },
    }

    // Always include a resting frame at the end if duration is meaningful.
    if duration_s > 0.01 {
        let (end_scene, end_local) = match target {
            BuildTarget::SingleScene(_) => ("main".to_string(), duration_s),
            BuildTarget::MultiScene(comp) => {
                let (name, local, _) = comp.evaluate(duration_s);
                (name, local)
            },
        };
        raw.push(RawBeat {
            scene: end_scene,
            label: "rest".to_string(),
            kind: "rest",
            global_time_s: duration_s,
            local_time_s: end_local,
            priority: 1,
        });
    }

    // Fallback to keyframe intervals if no cues/scenes/transcripts produced enough beats.
    if raw.len() <= 2 && duration_s > 0.01 {
        let key_times = all_keyframe_times(target);
        if key_times.is_empty() {
            let count = max_beats.unwrap_or(8).clamp(2, 8);
            for i in 0..count {
                let t = duration_s * i as f64 / (count - 1) as f64;
                raw.push(RawBeat {
                    scene: "main".to_string(),
                    label: format!("t={t:.2}s"),
                    kind: "keyframe",
                    global_time_s: t,
                    local_time_s: t,
                    priority: 0,
                });
            }
        } else {
            for kt in key_times {
                let clamped = kt.clamp(0.0, duration_s);
                let (kf_scene, kf_local) = match target {
                    BuildTarget::SingleScene(_) => ("main".to_string(), clamped),
                    BuildTarget::MultiScene(comp) => {
                        let (name, local, _) = comp.evaluate(clamped);
                        (name, local)
                    },
                };
                raw.push(RawBeat {
                    scene: kf_scene,
                    label: format!("kf@{kt:.2}s"),
                    kind: "keyframe",
                    global_time_s: clamped,
                    local_time_s: kf_local,
                    priority: 0,
                });
            }
        }
    }

    raw.sort_by(|a, b| {
        a.global_time_s
            .partial_cmp(&b.global_time_s)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.priority.cmp(&a.priority))
    });
    raw.dedup_by(|a, b| (a.global_time_s - b.global_time_s).abs() < 0.02);

    if let Some(cap) = max_beats
        && cap >= 2
        && raw.len() > cap
    {
        let prioritize_rest = matches!(target, BuildTarget::MultiScene(_));
        raw = cap_beats(raw, cap, prioritize_rest);
    }

    let mut beats: Vec<SemanticBeat> = raw
        .into_iter()
        .enumerate()
        .map(|(idx, item)| SemanticBeat {
            beat_id: idx + 1,
            scene: item.scene,
            label: item.label,
            kind: item.kind.to_string(),
            global_time_s: item.global_time_s,
            local_time_s: item.local_time_s,
            dwell_s: 0.0,
            short_dwell: false,
            caption_or_speech: None,
            cps: 0.0,
            high_cps: false,
        })
        .collect();
    populate_dwell_and_speech(target, &mut beats, duration_s);
    beats
}

fn populate_dwell_and_speech(target: &BuildTarget, beats: &mut [SemanticBeat], duration_s: f64) {
    let n = beats.len();
    for i in 0..n {
        let next_t = if i + 1 < n {
            beats[i + 1].global_time_s
        } else {
            duration_s
        };
        let dwell_s = (next_t - beats[i].global_time_s).max(0.0);
        let text = active_text_at(target, beats[i].global_time_s);
        let cps = text
            .as_deref()
            .map(|s| s.chars().count() as f64 / dwell_s.max(0.1))
            .unwrap_or(0.0);
        beats[i].dwell_s = (dwell_s * 1000.0).round() / 1000.0;
        beats[i].short_dwell = i + 1 < n && dwell_s < SHORT_DWELL_THRESHOLD_S;
        beats[i].caption_or_speech = text;
        beats[i].cps = (cps * 10.0).round() / 10.0;
        beats[i].high_cps = cps > HIGH_CPS_THRESHOLD;
    }
}

fn collect_timeline_beats(
    scene: &str,
    start_s: f64,
    scene_duration_s: f64,
    timeline: &Timeline,
    out: &mut Vec<RawBeat>,
) {
    out.push(RawBeat {
        scene: scene.to_string(),
        label: "start".to_string(),
        kind: "scene_start",
        global_time_s: start_s,
        local_time_s: 0.0,
        priority: 3,
    });

    for (cue_name, local_s) in timeline.named_cues() {
        if local_s >= 0.0 && local_s <= scene_duration_s + 1e-4 {
            out.push(RawBeat {
                scene: scene.to_string(),
                label: cue_name.to_string(),
                kind: "cue",
                global_time_s: crate::time::add_seconds(start_s, local_s),
                local_time_s: local_s,
                priority: 3,
            });
        }
    }

    for (_, transcript) in timeline.transcripts_iter() {
        for (marker_name, &local_s) in &transcript.markers {
            if local_s >= 0.0 && local_s <= scene_duration_s + 1e-4 {
                out.push(RawBeat {
                    scene: scene.to_string(),
                    label: marker_name.clone(),
                    kind: "transcript_marker",
                    global_time_s: crate::time::add_seconds(start_s, local_s),
                    local_time_s: local_s,
                    priority: 2,
                });
            }
        }
        for seg in &transcript.segments {
            if seg.start_s >= 0.0 && seg.start_s <= scene_duration_s + 1e-4 {
                out.push(RawBeat {
                    scene: scene.to_string(),
                    label: format!("seg#{}", seg.id),
                    kind: "transcript_segment",
                    global_time_s: crate::time::add_seconds(start_s, seg.start_s),
                    local_time_s: seg.start_s,
                    priority: 1,
                });
            }
        }
    }
}

fn active_text_at(target: &BuildTarget, global_time_s: f64) -> Option<String> {
    match target {
        BuildTarget::SingleScene(timeline) => {
            active_timeline_text(timeline, target.duration_s(), global_time_s)
        },
        BuildTarget::MultiScene(comp) => {
            let (scene_name, local_s, _) = comp.evaluate(global_time_s);
            comp.scenes
                .get(&scene_name)
                .and_then(|s| active_timeline_text(&s.timeline, s.duration_s, local_s))
        },
    }
}

fn active_timeline_text(timeline: &Timeline, limit_s: f64, local_s: f64) -> Option<String> {
    for (_, transcript) in timeline.transcripts_iter() {
        if let Some(seg) = transcript
            .segments
            .iter()
            .find(|seg| local_s >= seg.start_s - 0.05 && local_s <= seg.end_s + 0.05)
        {
            let trimmed = seg.text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    for cue in timeline.subtitle_cues(limit_s, None) {
        if local_s >= cue.start_s - 0.05 && local_s <= cue.end_s + 0.05 {
            let trimmed = cue.text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Format a compact ASCII contact-sheet tile header label (e.g. `#02 Intro @hook 3.4s`).
pub fn tile_header_label(beat: &SemanticBeat) -> String {
    format!("#{:02} {} @{} {:.1}s", beat.beat_id, beat.scene, beat.label, beat.global_time_s)
}

/// Format a human-readable CLI table for `animatix storyboard --mode plan`.
pub fn format_plan_table(beats: &[SemanticBeat]) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{:<4} {:<14} {:<20} {:>7} {:>7} {:>6}  {}\n",
        "ID", "SCENE", "LABEL", "GLOBAL", "DWELL", "CPS", "FLAGS / SPEECH"
    ));
    out.push_str(&"-".repeat(92));
    out.push('\n');
    for b in beats {
        let mut flags = Vec::new();
        if b.short_dwell {
            flags.push("SHORT_DWELL");
        }
        if b.high_cps {
            flags.push("HIGH_CPS");
        }
        let speech = b.caption_or_speech.as_deref().unwrap_or("");
        let preview = if speech.chars().count() > 36 {
            let cut: String = speech.chars().take(33).collect();
            format!("{cut}...")
        } else {
            speech.to_string()
        };
        let tail = if flags.is_empty() {
            preview
        } else if preview.is_empty() {
            format!("[{}]", flags.join(","))
        } else {
            format!("[{}] {preview}", flags.join(","))
        };
        out.push_str(&format!(
            "{:<4} {:<14} {:<20} {:>6.2}s {:>6.2}s {:>6.1}  {}\n",
            format!("#{:02}", b.beat_id),
            truncate_chars(&b.scene, 14),
            truncate_chars(&b.label, 20),
            b.global_time_s,
            b.dwell_s,
            b.cps,
            tail
        ));
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{cut}~")
    }
}

/// Write structured `beats.json` paired 1:1 with storyboard tile indices.
pub fn write_beats_json(beats: &[SemanticBeat], path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let beats_json: Vec<serde_json::Value> =
        beats.iter().map(SemanticBeat::to_json_value).collect();
    let payload = serde_json::json!({
        "schema_version": 1,
        "beat_count": beats.len(),
        "short_dwell_threshold_s": SHORT_DWELL_THRESHOLD_S,
        "high_cps_threshold": HIGH_CPS_THRESHOLD,
        "beats": beats_json,
    });
    let json = serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("failed to serialize beats.json: {e}"))?;
    std::fs::write(path, format!("{json}\n"))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(())
}

fn cap_beats(raw: Vec<RawBeat>, cap: usize, prioritize_rest: bool) -> Vec<RawBeat> {
    if raw.len() <= cap {
        return raw;
    }
    if !prioritize_rest {
        let last = raw.len() - 1;
        return (0..cap).map(|i| raw[(i * last).div_ceil(cap - 1).min(last)].clone()).collect();
    }

    let rest_indices: Vec<usize> = raw
        .iter()
        .enumerate()
        .filter_map(|(i, b)| (b.kind == "rest").then_some(i))
        .collect();
    if rest_indices.is_empty() {
        let last = raw.len() - 1;
        return (0..cap).map(|i| raw[(i * last).div_ceil(cap - 1).min(last)].clone()).collect();
    }

    let mut chosen = Vec::with_capacity(cap);
    if rest_indices.len() >= cap {
        let last = rest_indices.len() - 1;
        for i in 0..cap {
            chosen.push(rest_indices[(i * last).div_ceil(cap - 1).min(last)]);
        }
    } else {
        chosen.extend_from_slice(&rest_indices);
        let mut remaining = cap - chosen.len();
        let mid_indices: Vec<usize> = raw
            .iter()
            .enumerate()
            .filter_map(|(i, b)| (b.kind == "mid").then_some(i))
            .collect();
        if remaining > 0 && !mid_indices.is_empty() {
            if remaining >= mid_indices.len() {
                chosen.extend_from_slice(&mid_indices);
                remaining -= mid_indices.len();
            } else if remaining == 1 {
                chosen.push(mid_indices[0]);
                remaining = 0;
            } else {
                let last = mid_indices.len() - 1;
                for i in 0..remaining {
                    chosen.push(mid_indices[(i * last).div_ceil(remaining - 1).min(last)]);
                }
                remaining = 0;
            }
        }
        if remaining > 0 {
            let other_indices: Vec<usize> = (0..raw.len())
                .filter(|i| raw[*i].kind != "rest" && raw[*i].kind != "mid")
                .collect();
            if remaining >= other_indices.len() {
                chosen.extend_from_slice(&other_indices);
            } else if remaining == 1 {
                chosen.push(other_indices[0]);
            } else {
                let last = other_indices.len() - 1;
                for i in 0..remaining {
                    chosen.push(other_indices[(i * last).div_ceil(remaining - 1).min(last)]);
                }
            }
        }
        chosen.sort_unstable();
    }

    chosen.into_iter().map(|i| raw[i].clone()).collect()
}

fn visible_actor_count(timeline: &Timeline, local_s: f64) -> usize {
    let time_ms = crate::time::sample_tick_millis(local_s);
    let world = timeline.world();
    timeline
        .actor_labels()
        .filter(|label| {
            let Some(id) = world.get_id(label) else {
                return false;
            };
            if !world.meta(id).visible {
                return false;
            }
            let mut effective = world.style(id).opacity.get(time_ms, 1.0);
            let mut cursor = world.hierarchy(id).parent;
            while let Some(parent_id) = cursor {
                if !world.meta(parent_id).visible {
                    return false;
                }
                effective *= world.style(parent_id).opacity.get(time_ms, 1.0);
                cursor = world.hierarchy(parent_id).parent;
            }
            effective > 0.15
        })
        .count()
}

/// Prefer `default_rest_local` unless the chapter intentionally faded most of
/// its actors out before the cut, in which case step back to the latest
/// high-visibility keyframe before the exit fade begins.
fn pick_chapter_rest_local(timeline: &Timeline, default_rest_local: f64) -> f64 {
    if default_rest_local <= 0.02 {
        return default_rest_local;
    }
    let default_vis = visible_actor_count(timeline, default_rest_local);
    let mut candidates: Vec<f64> = timeline
        .keyframe_times_s()
        .into_iter()
        .filter(|&t| t.is_finite() && t > 0.02 && t <= default_rest_local + 1e-6)
        .collect();
    candidates.push(default_rest_local);
    candidates.sort_by(|a, b| a.total_cmp(b));
    candidates.dedup_by(|a, b| (*a - *b).abs() < 0.01);

    let mut max_vis = default_vis;
    for &t in &candidates {
        max_vis = max_vis.max(visible_actor_count(timeline, t));
    }
    if max_vis == 0 || default_vis * 2 >= max_vis {
        return default_rest_local;
    }

    let threshold = (max_vis * 3).div_ceil(4);
    candidates
        .into_iter()
        .rev()
        .find(|&t| visible_actor_count(timeline, t) >= threshold)
        .unwrap_or(default_rest_local)
}

/// Pick a representative mid-chapter motion timestamp (distinct from `0s` and
/// `rest_local`) so higher-density multi-scene storyboards pair each chapter's
/// in-progress motion with its final resting hero frame.
fn pick_chapter_mid_local(timeline: &Timeline, rest_local: f64) -> Option<f64> {
    if rest_local < 0.8 {
        return None;
    }
    let lo = (rest_local * 0.35).max(0.25);
    let hi = (rest_local * 0.70).min(rest_local - 0.30);
    if hi <= lo {
        return None;
    }
    let target = rest_local * 0.5;
    let mut candidates: Vec<f64> = timeline
        .keyframe_times_s()
        .into_iter()
        .filter(|&t| t.is_finite() && t >= lo && t <= hi)
        .collect();
    candidates.push(target.clamp(lo, hi));
    candidates.sort_by(|a, b| (a - target).abs().total_cmp(&(b - target).abs()));
    candidates.dedup_by(|a, b| (*a - *b).abs() < 0.02);

    candidates
        .into_iter()
        .find(|&t| visible_actor_count(timeline, t) > 0)
        .or(Some(target.clamp(lo, hi)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::BuildOptions;

    #[test]
    fn extracts_named_cues_short_dwell_and_caption_cps() {
        let src = r#"
config { duration: 3 }
#0s
#cue:intro
  sub: Captions {
    c1: Cue, text: "This rapid spoken line packs plenty of characters into half a second.", start: 0.25s, end: 0.85s
  }
  title: Text("Intro"), at: center
#0.3s
#cue:rush
  title.opacity = 0.9 [0.2s]
#0.8s
#cue:settle
  title.opacity = 0.5 [0.5s]
"#;
        let (ast, errs) = animatix_syntax::parser::parse_source(src);
        assert!(errs.is_empty(), "{errs:?}");
        let report = BuildTarget::build_with_options(
            &ast.unwrap(),
            &Default::default(),
            None,
            BuildOptions::default(),
        );
        let beats = extract_semantic_beats(&report.output, None);
        assert!(beats.iter().any(|b| b.label == "start" && b.short_dwell));
        assert!(beats.iter().any(|b| b.label == "rush" && b.short_dwell));
        assert!(beats.iter().any(|b| b.label == "rush" && b.high_cps));
        assert_eq!(beats.last().map(|b| b.kind.as_str()), Some("rest"));
    }

    #[test]
    fn multi_scene_capped_beats_prioritize_per_chapter_rest_frames() {
        let source = r#"
# CameraRays
config { duration: 6.0 }
#0s
a: Rect
play BVHTree [fade, 600ms]

# BVHTree
config { duration: 6.0 }
#0s
b: Rect
play PathBounces [fade, 600ms]

# PathBounces
config { duration: 6.0 }
#0s
c: Rect
play ComplexityPlot [fade, 600ms]

# ComplexityPlot
config { duration: 6.0 }
#0s
d: Rect
"#;
        let ast = animatix_syntax::parser::parse_source(source).0.unwrap();
        let target = BuildTarget::build_with_options(
            &ast,
            &Default::default(),
            None,
            BuildOptions::default(),
        )
        .output;

        let four = extract_semantic_beats(&target, Some(4));
        assert_eq!(four.len(), 4);
        assert_eq!(
            four.iter().map(|b| (b.scene.as_str(), b.label.as_str())).collect::<Vec<_>>(),
            vec![
                ("CameraRays", "rest"),
                ("BVHTree", "rest"),
                ("PathBounces", "rest"),
                ("ComplexityPlot", "rest"),
            ]
        );
        assert!(four[0].global_time_s < 5.4);
        assert!(four[1].global_time_s < 10.8);
        assert!(four[2].global_time_s < 16.2);

        let six = extract_semantic_beats(&target, Some(6));
        assert_eq!(six.len(), 6);
        let rest_scenes: Vec<&str> =
            six.iter().filter(|b| b.kind == "rest").map(|b| b.scene.as_str()).collect();
        assert_eq!(rest_scenes, vec!["CameraRays", "BVHTree", "PathBounces", "ComplexityPlot"]);
        let mid_count = six.iter().filter(|b| b.kind == "mid").count();
        assert_eq!(mid_count, 2, "6-frame cap should pair 4 rest frames with 2 mid frames");

        let eight = extract_semantic_beats(&target, Some(8));
        assert_eq!(
            eight.iter().map(|b| (b.scene.as_str(), b.label.as_str())).collect::<Vec<_>>(),
            vec![
                ("CameraRays", "mid"),
                ("CameraRays", "rest"),
                ("BVHTree", "mid"),
                ("BVHTree", "rest"),
                ("PathBounces", "mid"),
                ("PathBounces", "rest"),
                ("ComplexityPlot", "mid"),
                ("ComplexityPlot", "rest"),
            ]
        );
    }

    #[test]
    fn multi_scene_rest_steps_back_before_trailing_fade_out() {
        let source = r#"
# ChapterOne
config { duration: 6.0 }
#0s
bg: Rect, size: (100, 100), opacity: 0.2
title: Text("One"), opacity: 1
card: Rect, size: (40, 40), opacity: 1
badge: Circle(10), opacity: 1
#5.0s
fade_out({title, card, badge}) [400ms]
play ChapterTwo [fade, 500ms]

# ChapterTwo
config { duration: 4.0 }
#0s
title2: Text("Two"), opacity: 1
"#;
        let (ast, errs) = animatix_syntax::parser::parse_source(source);
        assert!(errs.is_empty(), "{errs:?}");
        let target = BuildTarget::build_with_options(
            &ast.unwrap(),
            &Default::default(),
            None,
            BuildOptions::default(),
        )
        .output;
        let two = extract_semantic_beats(&target, Some(2));
        assert_eq!(two.len(), 2);
        assert_eq!(two[0].scene, "ChapterOne");
        assert_eq!(two[0].label, "rest");
        assert!(
            (two[0].local_time_s - 5.0).abs() < 0.05,
            "ChapterOne rest should step back to 5.0s before the exit fade completes, got {}s",
            two[0].local_time_s
        );
        assert_eq!(two[1].scene, "ChapterTwo");
        assert_eq!(two[1].label, "rest");
    }
}
