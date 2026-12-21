//! Unified semantic beat extractor for `--plan`, `--beats-json`, and `--animatic`.

use std::path::Path;

use animatix::composition::BuildTarget;
use animatix::timeline::Timeline;
use serde::{Deserialize, Serialize};

/// Threshold below which a beat dwell is flagged as too short for comfortable reading.
pub const SHORT_DWELL_THRESHOLD_S: f64 = 0.6;
/// Threshold above which caption/speech reading speed is flagged as too fast.
pub const HIGH_CPS_THRESHOLD: f64 = 18.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SemanticBeat {
    pub beat_id: usize,
    pub scene: String,
    pub label: String,
    pub kind: String,
    pub global_time_s: f64,
    pub local_time_s: f64,
    pub dwell_s: f64,
    pub short_dwell: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption_or_speech: Option<String>,
    pub cps: f64,
    pub high_cps: bool,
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

/// Extract ordered semantic beats across a single- or multi-scene `BuildTarget`.
pub fn extract_semantic_beats(target: &BuildTarget, max_beats: Option<usize>) -> Vec<SemanticBeat> {
    let duration_s = target.duration_s().max(0.0);
    let mut raw = Vec::new();

    match target {
        BuildTarget::SingleScene(timeline) => {
            collect_timeline_beats("main", 0.0, duration_s, timeline, &mut raw);
        },
        BuildTarget::MultiScene(comp) => {
            for scene_name in comp.playback_order() {
                if let Some(scene) = comp.scenes.get(scene_name) {
                    let start_s = comp.scene_start_times.get(scene_name).copied().unwrap_or(0.0);
                    collect_timeline_beats(
                        scene_name,
                        start_s,
                        scene.duration_s,
                        &scene.timeline,
                        &mut raw,
                    );
                }
            }
            for (from_scene, edge) in &comp.edges {
                if edge.transition.duration_ms == 0 {
                    continue;
                }
                if let Some(&to_start_s) = comp.scene_start_times.get(&edge.to_scene) {
                    let mid_s = animatix::time::add_seconds(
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
        let key_times = crate::review::samples::all_keyframe_times(target);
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
                raw.push(RawBeat {
                    scene: "main".to_string(),
                    label: format!("kf@{kt:.2}s"),
                    kind: "keyframe",
                    global_time_s: kt.clamp(0.0, duration_s),
                    local_time_s: kt.clamp(0.0, duration_s),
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
        let last = raw.len() - 1;
        raw = (0..cap).map(|i| raw[(i * last).div_ceil(cap - 1).min(last)].clone()).collect();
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
                global_time_s: animatix::time::add_seconds(start_s, local_s),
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
                    global_time_s: animatix::time::add_seconds(start_s, local_s),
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
                    global_time_s: animatix::time::add_seconds(start_s, seg.start_s),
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
    let payload = serde_json::json!({
        "schema_version": 1,
        "beat_count": beats.len(),
        "short_dwell_threshold_s": SHORT_DWELL_THRESHOLD_S,
        "high_cps_threshold": HIGH_CPS_THRESHOLD,
        "beats": beats,
    });
    let json = serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("failed to serialize beats.json: {e}"))?;
    std::fs::write(path, format!("{json}\n"))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(())
}
