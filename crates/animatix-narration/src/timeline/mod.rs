//! Sample-accurate chapter timeline assembly, paragraph retake splicing,
//! timestamp rebasing, marker resolution & delta reporting, lexicon normalization,
//! and conversion to `animatix_text::transcript::SpeechTranscript`.

mod external;
mod lexicon;
mod manifest;
mod retake;
mod sidecar;

use std::collections::BTreeMap;

use animatix_text::transcript::{SpeechTranscript, TranscriptSegment, TranscriptWord};
use serde::{Deserialize, Serialize};

use crate::error::{NarrationError, Result};
use crate::pcm::SAMPLE_RATE;

pub use self::external::rebase_markers;
pub use self::lexicon::{
    Lexicon, authored_words, clean_word, match_tokens_to_words, normalized_text,
};
pub use self::manifest::{
    parse_chapter_manifest, parse_chapter_manifest_with_default_voice,
    parse_chapter_manifest_with_defaults, read_chapter_manifest,
    read_chapter_manifest_with_default_voice, read_chapter_manifest_with_defaults,
};
pub use self::retake::{
    ChapterState, ChapterTimeline, ParagraphTake, ParagraphTakeState, Region, RegionState,
};
pub use self::sidecar::{parse_sidecar_words, validate_words};

/// A single timed word boundary in seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimedWord {
    pub word: String,
    pub start: f64,
    pub end: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

/// Marker target specification inside a chapter manifest sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MarkerTarget {
    Word(String),
    Occurrence {
        word: String,
        #[serde(default = "default_occurrence")]
        occurrence: usize,
    },
}

fn default_occurrence() -> usize {
    1
}

impl MarkerTarget {
    pub fn word(&self) -> &str {
        match self {
            Self::Word(w) | Self::Occurrence { word: w, .. } => w,
        }
    }

    pub fn occurrence(&self) -> usize {
        match self {
            Self::Word(_) => 1,
            Self::Occurrence { occurrence, .. } => *occurrence,
        }
    }
}

/// A single sentence/paragraph entry in a chapter manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SentenceSpec {
    pub id: String,
    pub text: String,
    pub voice: String,
    pub rate: String,
    pub pause_after: f64,
    pub markers: BTreeMap<String, MarkerTarget>,
}

/// Resolve a named marker target (`word` + 1-based `occurrence`) against a word list.
///
/// First attempts exact normalized word matches. If none match, falls back to
/// substring matching inside compound tokens (common for CJK TTS word boundaries)
/// and interpolates the start time proportionally within the enclosing token.
pub fn resolve_marker(name: &str, target: &MarkerTarget, words: &[TimedWord]) -> Result<f64> {
    let query = clean_word(target.word());
    let occurrence = target.occurrence().max(1);
    if !query.is_empty() {
        let mut remaining = occurrence;
        for word in words {
            if query == clean_word(&word.word) {
                remaining -= 1;
                if remaining == 0 {
                    return Ok(word.start);
                }
            }
        }

        // Sub-token fallback for compound CJK / agglutinative word boundaries.
        let mut remaining = occurrence;
        for word in words {
            let cleaned = clean_word(&word.word);
            let total_chars = cleaned.chars().count();
            if total_chars == 0 {
                continue;
            }
            for (byte_idx, _) in cleaned.match_indices(&query) {
                remaining -= 1;
                if remaining == 0 {
                    let prefix_chars = cleaned[..byte_idx].chars().count();
                    let frac = prefix_chars as f64 / total_chars as f64;
                    let interpolated = word.start + (word.end - word.start).max(0.0) * frac;
                    return Ok(round6(interpolated));
                }
            }
        }
    }
    let preview: Vec<&str> = words.iter().take(12).map(|w| w.word.as_str()).collect();
    let ellipsis = if words.len() > 12 { ", ..." } else { "" };
    Err(NarrationError::InvalidInput(format!(
        "marker '{name}' (word '{}', occurrence {occurrence}) did not match a spoken word; spoken words: [{}{ellipsis}]",
        target.word(),
        preview.join(", "),
    )))
}

/// Reported change for a single marker across a chapter retake or edit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarkerDelta {
    pub marker: String,
    pub before: Option<f64>,
    pub after: Option<f64>,
    pub delta: Option<f64>,
}

/// Compare previous and current marker maps and return sorted deltas for every changed marker.
pub fn marker_report(
    previous: &BTreeMap<String, f64>,
    current: &BTreeMap<String, f64>,
) -> Vec<MarkerDelta> {
    let mut keys: Vec<&String> = previous.keys().chain(current.keys()).collect();
    keys.sort();
    keys.dedup();
    let mut changes = Vec::new();
    for name in keys {
        let before = previous.get(name).copied();
        let after = current.get(name).copied();
        if before != after {
            let delta = match (before, after) {
                (Some(b), Some(a)) => Some(round6(a - b)),
                _ => None,
            };
            changes.push(MarkerDelta {
                marker: name.clone(),
                before,
                after,
                delta,
            });
        }
    }
    changes
}

/// Round seconds to 6 decimal places (microsecond precision, matching legacy Python `round(..., 6)`).
pub fn round6(val: f64) -> f64 {
    (val * 1_000_000.0).round() / 1_000_000.0
}

pub(super) fn shifted_time(time: f64, offset_frames: i64) -> f64 {
    round6(time + offset_frames as f64 / f64::from(SAMPLE_RATE))
}

/// A segment in a chapter `.speech.json` transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineSegment {
    #[serde(default)]
    pub id: usize,
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<TimedWord>,
}

/// Segment range `[start, end)` for a managed paragraph take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentRange {
    pub start: usize,
    pub end: usize,
}

/// Universal `.speech.json` chapter transcript compatible with `animatix_text::transcript::SpeechTranscript`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChapterTranscript {
    pub duration: f64,
    pub markers: BTreeMap<String, f64>,
    pub segments: Vec<TimelineSegment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub narration_takes: Option<BTreeMap<String, SegmentRange>>,
}

impl ChapterTranscript {
    /// Convert directly into `animatix_text::transcript::SpeechTranscript`.
    pub fn to_speech_transcript(&self) -> SpeechTranscript {
        SpeechTranscript {
            duration: self.duration,
            markers: self.markers.iter().map(|(k, &v)| (k.clone(), v)).collect(),
            segments: self
                .segments
                .iter()
                .map(|seg| TranscriptSegment {
                    id: seg.id as u32,
                    start_s: seg.start,
                    end_s: seg.end,
                    text: seg.text.clone(),
                    words: seg
                        .words
                        .iter()
                        .map(|w| TranscriptWord {
                            word: w.word.clone(),
                            start_s: w.start,
                            end_s: w.end,
                            confidence: w.confidence.unwrap_or(1.0) as f32,
                        })
                        .collect(),
                    speaker: None,
                })
                .collect(),
            narration_takes: self
                .narration_takes
                .as_ref()
                .map(|map| map.iter().map(|(k, v)| (k.clone(), v.start..v.end)).collect()),
        }
    }
}

/// Build a single `TimelineSegment` from a sentence and its validated words at `offset_frames`.
pub fn build_speech_segment(
    text: &str,
    words: &[TimedWord],
    offset_frames: i64,
    index: usize,
) -> TimelineSegment {
    let shifted: Vec<TimedWord> = words
        .iter()
        .map(|w| TimedWord {
            word: w.word.clone(),
            start: shifted_time(w.start, offset_frames),
            end: shifted_time(w.end, offset_frames),
            confidence: w.confidence,
        })
        .collect();
    let start = shifted.first().map(|w| w.start).unwrap_or(0.0);
    let end = shifted.iter().map(|w| w.end).fold(start, f64::max);
    TimelineSegment {
        id: index,
        start,
        end,
        text: text.to_owned(),
        words: shifted,
    }
}

pub(super) fn shift_segments(
    segments: &[TimelineSegment],
    offset_frames: i64,
) -> Vec<TimelineSegment> {
    segments
        .iter()
        .map(|seg| TimelineSegment {
            id: seg.id,
            start: shifted_time(seg.start, offset_frames),
            end: shifted_time(seg.end, offset_frames),
            text: seg.text.clone(),
            words: seg
                .words
                .iter()
                .map(|w| TimedWord {
                    word: w.word.clone(),
                    start: shifted_time(w.start, offset_frames),
                    end: shifted_time(w.end, offset_frames),
                    confidence: w.confidence,
                })
                .collect(),
        })
        .collect()
}
