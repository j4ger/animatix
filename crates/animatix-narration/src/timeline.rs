//! Sample-accurate chapter timeline assembly, paragraph retake splicing,
//! timestamp rebasing, marker resolution & delta reporting, lexicon normalization,
//! and conversion to `animatix_text::transcript::SpeechTranscript`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use animatix_text::transcript::{SpeechTranscript, TranscriptSegment, TranscriptWord};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::config::DEFAULT_EDGE_VOICE;
use crate::error::{NarrationError, Result};
use crate::pcm::{SAMPLE_RATE, format_signed_rate, slice_samples};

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

/// Read and validate a chapter JSON manifest (`{"voice", "rate", "pause_after", "sentences": [...]}`).
pub fn read_chapter_manifest(path: &Path, allow_empty: bool) -> Result<Vec<SentenceSpec>> {
    let raw_text = std::fs::read_to_string(path)?;
    parse_chapter_manifest(&raw_text, allow_empty)
}

/// Parse and validate a chapter JSON manifest from a string.
pub fn parse_chapter_manifest(json_str: &str, allow_empty: bool) -> Result<Vec<SentenceSpec>> {
    let source: serde_json::Value = serde_json::from_str(json_str)?;
    let obj = source
        .as_object()
        .ok_or_else(|| NarrationError::InvalidInput("chapter requires a JSON object".into()))?;
    let sentences_val = obj
        .get("sentences")
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            NarrationError::InvalidInput("chapter requires a 'sentences' array".into())
        })?;
    if !allow_empty && sentences_val.is_empty() {
        return Err(NarrationError::InvalidInput(
            "chapter requires a nonempty 'sentences' array".into(),
        ));
    }

    let default_voice = obj
        .get("voice")
        .and_then(|v| v.as_str())
        .unwrap_or(DEFAULT_EDGE_VOICE);
    let default_rate = obj.get("rate").and_then(|v| v.as_str()).unwrap_or("+0%");
    let default_pause = obj
        .get("pause_after")
        .map(|v| parse_nonneg_seconds(v, "default pause_after"))
        .transpose()?
        .unwrap_or(0.0);

    let mut sentences = Vec::with_capacity(sentences_val.len());
    let mut ids = HashSet::new();
    let mut marker_names = HashSet::new();

    for item in sentences_val {
        let map = item.as_object().ok_or_else(|| {
            NarrationError::InvalidInput("each chapter sentence must be an object".into())
        })?;
        let id = nonempty_str(map.get("id"), "sentence id")?;
        if !ids.insert(id.clone()) {
            return Err(NarrationError::InvalidInput(format!(
                "duplicate sentence id '{id}'"
            )));
        }
        let text = nonempty_str(map.get("text"), &format!("text of '{id}'"))?;
        let voice = match map.get("voice") {
            Some(v) => nonempty_str(Some(v), &format!("voice of '{id}'"))?,
            None => nonempty_str_slice(default_voice, &format!("voice of '{id}'"))?,
        };
        let rate_raw = match map.get("rate") {
            Some(v) => v.as_str().ok_or_else(|| {
                NarrationError::InvalidInput(
                    "rate must be a signed percentage such as +0% or -12%".into(),
                )
            })?,
            None => default_rate,
        };
        let rate = format_signed_rate(rate_raw)?;
        let pause_after = match map.get("pause_after") {
            Some(v) => parse_nonneg_seconds(v, &format!("pause after '{id}'"))?,
            None => default_pause,
        };

        let mut markers = BTreeMap::new();
        if let Some(m_val) = map.get("markers") {
            let m_obj = m_val.as_object().ok_or_else(|| {
                NarrationError::InvalidInput(format!("markers of sentence '{id}' must be an object"))
            })?;
            for (marker, target_val) in m_obj {
                if !is_valid_marker_name(marker) || !marker_names.insert(marker.clone()) {
                    return Err(NarrationError::InvalidInput(format!(
                        "invalid or duplicate marker name '{marker}'"
                    )));
                }
                let target = parse_marker_target(marker, target_val)?;
                markers.insert(marker.clone(), target);
            }
        }

        sentences.push(SentenceSpec {
            id,
            text,
            voice,
            rate,
            pause_after,
            markers,
        });
    }

    Ok(sentences)
}

fn nonempty_str(value: Option<&serde_json::Value>, label: &str) -> Result<String> {
    let s = value.and_then(|v| v.as_str()).ok_or_else(|| {
        NarrationError::InvalidInput(format!("{label} must be a nonempty string"))
    })?;
    nonempty_str_slice(s, label)
}

fn nonempty_str_slice(value: &str, label: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(NarrationError::InvalidInput(format!(
            "{label} must be a nonempty string"
        )));
    }
    Ok(trimmed.to_owned())
}

fn parse_nonneg_seconds(value: &serde_json::Value, label: &str) -> Result<f64> {
    let num = value.as_f64().ok_or_else(|| {
        NarrationError::InvalidInput(format!("{label} must be a finite, nonnegative number"))
    })?;
    if !num.is_finite() || num < 0.0 {
        return Err(NarrationError::InvalidInput(format!(
            "{label} must be a finite, nonnegative number"
        )));
    }
    Ok(num)
}

fn is_valid_marker_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn parse_marker_target(marker: &str, val: &serde_json::Value) -> Result<MarkerTarget> {
    if let Some(s) = val.as_str() {
        let word = nonempty_str_slice(s, &format!("word for marker '{marker}'"))?;
        return Ok(MarkerTarget::Word(word));
    }
    if let Some(obj) = val.as_object() {
        let word = nonempty_str(obj.get("word"), &format!("word for marker '{marker}'"))?;
        let occurrence = match obj.get("occurrence") {
            None => 1,
            Some(v) => {
                let n = v.as_u64().ok_or_else(|| {
                    NarrationError::InvalidInput(format!(
                        "marker '{marker}' requires a word and a positive occurrence"
                    ))
                })?;
                if n < 1 {
                    return Err(NarrationError::InvalidInput(format!(
                        "marker '{marker}' requires a word and a positive occurrence"
                    )));
                }
                n as usize
            },
        };
        return Ok(MarkerTarget::Occurrence { word, occurrence });
    }
    Err(NarrationError::InvalidInput(format!(
        "marker '{marker}' requires a word and a positive occurrence"
    )))
}

/// NFKC + lowercase + alphanumeric-only normalization for script/ASR comparison.
pub fn normalized_text(text: &str) -> String {
    text.nfkc()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Strip leading and trailing ASCII punctuation and whitespace, and ASCII-lowercase.
pub fn clean_word(word: &str) -> String {
    word.trim_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace())
        .to_ascii_lowercase()
}

/// Authored lexicon mapping canonical terms to their allowed normalized recognition aliases.
/// Entries are ordered by descending canonical term length for greedy prefix matching.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lexicon {
    entries: Vec<(String, HashSet<String>)>,
}

impl Lexicon {
    /// Load a lexicon JSON file (`{"照片": [], "它": ["他"]}`).
    pub fn load(path: &Path) -> Result<Self> {
        let content = std::fs::read_to_string(path)?;
        Self::parse(&content)
    }

    /// Parse a lexicon JSON string.
    pub fn parse(json_str: &str) -> Result<Self> {
        let source: serde_json::Value = serde_json::from_str(json_str)?;
        let obj = source.as_object().ok_or_else(|| {
            NarrationError::InvalidInput(
                "the lexicon must be an object mapping authored words to recognition aliases"
                    .into(),
            )
        })?;
        let mut entries = Vec::with_capacity(obj.len());
        for (word, aliases_val) in obj {
            let norm_word = normalized_text(word);
            let aliases = aliases_val.as_array().ok_or_else(|| {
                NarrationError::InvalidInput(format!("invalid recognition aliases for '{word}'"))
            })?;
            if norm_word.is_empty() {
                return Err(NarrationError::InvalidInput(format!(
                    "invalid recognition aliases for '{word}'"
                )));
            }
            let mut forms = HashSet::new();
            forms.insert(norm_word);
            for alias_val in aliases {
                let alias = alias_val.as_str().ok_or_else(|| {
                    NarrationError::InvalidInput(format!(
                        "invalid recognition aliases for '{word}'"
                    ))
                })?;
                let norm_alias = normalized_text(alias);
                if norm_alias.is_empty() {
                    return Err(NarrationError::InvalidInput(format!(
                        "invalid recognition aliases for '{word}'"
                    )));
                }
                forms.insert(norm_alias);
            }
            entries.push((word.clone(), forms));
        }
        // Sort longest canonical word first so greedy prefix matching prefers multi-char terms.
        entries.sort_by_key(|a| std::cmp::Reverse(a.0.chars().count()));
        Ok(Self { entries })
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn forms_for(&self, word: &str) -> Option<&HashSet<String>> {
        self.entries
            .iter()
            .find(|(term, _)| term == word)
            .map(|(_, forms)| forms)
    }

    fn match_prefix<'a>(&self, slice: &'a str) -> Option<&'a str> {
        for (term, _) in &self.entries {
            if slice.starts_with(term.as_str()) {
                return Some(&slice[..term.len()]);
            }
        }
        None
    }
}

/// Segment authored text into canonical words using lexicon grouping, Latin/digit runs,
/// and individual CJK/other characters.
pub fn authored_words(text: &str, lexicon: &Lexicon) -> Vec<String> {
    let mut words = Vec::new();
    let mut byte_idx = 0;
    while byte_idx < text.len() {
        let rest = &text[byte_idx..];
        let ch = rest.chars().next().unwrap();
        if normalized_text(&ch.to_string()).is_empty() {
            byte_idx += ch.len_utf8();
            continue;
        }
        if let Some(matched) = lexicon.match_prefix(rest) {
            words.push(matched.to_owned());
            byte_idx += matched.len();
            continue;
        }
        if is_latin_or_digit(ch) {
            let mut end = ch.len_utf8();
            for next_ch in rest[end..].chars() {
                if is_latin_or_digit(next_ch) {
                    end += next_ch.len_utf8();
                } else {
                    break;
                }
            }
            words.push(rest[..end].to_owned());
            byte_idx += end;
        } else {
            words.push(ch.to_string());
            byte_idx += ch.len_utf8();
        }
    }
    words
}

fn is_latin_or_digit(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || ('Ａ'..='Ｚ').contains(&ch)
        || ('ａ'..='ｚ').contains(&ch)
        || ('０'..='９').contains(&ch)
}

/// Align recognizer tokens and onset timestamps to authored words using the lexicon.
pub fn match_tokens_to_words(
    text: &str,
    tokens: &[String],
    timestamps: &[f64],
    duration: f64,
    lexicon: &Lexicon,
) -> Result<Vec<TimedWord>> {
    if tokens.len() != timestamps.len() {
        return Err(NarrationError::AlignmentMismatch(
            "recognition returned different counts of tokens and timestamps".into(),
        ));
    }
    let words = authored_words(text, lexicon);
    let mut recognized = String::new();
    let mut times: Vec<f64> = Vec::new();
    let mut previous = 0.0_f64;

    for (token, &start) in tokens.iter().zip(timestamps.iter()) {
        if !start.is_finite() || start < previous || start >= duration {
            return Err(NarrationError::AlignmentMismatch(format!(
                "recognition returned an invalid timestamp for '{token}'"
            )));
        }
        previous = start;
        if token.starts_with("<|") && token.ends_with("|>") && !token[2..token.len() - 2].contains('|')
        {
            continue;
        }
        let value = normalized_text(token);
        for ch in value.chars() {
            recognized.push(ch);
            times.push(start);
        }
    }

    if words.is_empty() || recognized.is_empty() {
        return Err(NarrationError::AlignmentMismatch(
            "the authored sentence and recognition output must both contain spoken text".into(),
        ));
    }

    let rec_chars: Vec<char> = recognized.chars().collect();
    let mut boundaries = Vec::with_capacity(words.len() + 1);
    let mut char_pos = 0usize;

    for word in &words {
        let plain = normalized_text(word);
        let fallback_set;
        let forms: &HashSet<String> = match lexicon.forms_for(word) {
            Some(set) => set,
            None => {
                fallback_set = HashSet::from([plain.clone()]);
                &fallback_set
            },
        };

        let mut matched_forms: Vec<&str> = Vec::new();
        for form in forms {
            let form_chars: Vec<char> = form.chars().collect();
            if char_pos + form_chars.len() <= rec_chars.len()
                && rec_chars[char_pos..char_pos + form_chars.len()] == form_chars[..]
            {
                matched_forms.push(form.as_str());
            }
        }
        if matched_forms.len() != 1 {
            return Err(NarrationError::AlignmentMismatch(format!(
                "could not align '{word}' at character {}; recognized {:?}",
                char_pos + 1,
                recognized
            )));
        }
        let form = matched_forms[0];
        if form != plain {
            tracing::debug!(alias = form, word = word.as_str(), "Accepted recognition alias");
        }
        boundaries.push(times[char_pos]);
        char_pos += form.chars().count();
    }

    if char_pos != rec_chars.len() {
        let extra: String = rec_chars[char_pos..].iter().collect();
        return Err(NarrationError::AlignmentMismatch(format!(
            "recognition includes additional spoken text: {extra:?}"
        )));
    }
    boundaries.push(duration);

    let mut aligned = Vec::with_capacity(words.len());
    for (idx, word) in words.into_iter().enumerate() {
        let start = boundaries[idx];
        let end = boundaries[idx + 1];
        if end <= start {
            return Err(NarrationError::AlignmentMismatch(format!(
                "recognition did not distinguish the boundary after '{word}'"
            )));
        }
        aligned.push(TimedWord {
            word,
            start,
            end,
            confidence: None,
        });
    }
    Ok(aligned)
}

/// Validate and sample-quantize word boundaries against `audio_frames` at 24 kHz.
pub fn validate_words(raw_words: &[TimedWord], audio_frames: usize) -> Result<Vec<TimedWord>> {
    if raw_words.is_empty() {
        return Err(NarrationError::InvalidInput(
            "synthesis requires a nonempty list of word boundaries".into(),
        ));
    }
    let mut words = Vec::with_capacity(raw_words.len());
    let mut previous_start = 0usize;
    for raw in raw_words {
        let value = raw.word.trim();
        if value.is_empty() {
            return Err(NarrationError::InvalidInput(
                "word boundary text must be a nonempty string".into(),
            ));
        }
        if !raw.start.is_finite() || raw.start < 0.0 || !raw.end.is_finite() || raw.end < 0.0 {
            return Err(NarrationError::InvalidInput(format!(
                "timestamps of '{value}' must be finite, nonnegative numbers"
            )));
        }
        let start = (raw.start * f64::from(SAMPLE_RATE)).round() as usize;
        let end = (raw.end * f64::from(SAMPLE_RATE)).round() as usize;
        if raw.start > raw.end || start < previous_start || start > end || end > audio_frames {
            return Err(NarrationError::InvalidInput(format!(
                "invalid or out-of-range word boundary for '{value}'"
            )));
        }
        let confidence = match raw.confidence {
            Some(c) if !c.is_finite() || !(0.0..=1.0).contains(&c) => {
                return Err(NarrationError::InvalidInput(format!(
                    "confidence of '{value}' must be between 0 and 1"
                )));
            },
            other => other,
        };
        words.push(TimedWord {
            word: value.to_owned(),
            start: start as f64 / f64::from(SAMPLE_RATE),
            end: end as f64 / f64::from(SAMPLE_RATE),
            confidence,
        });
        previous_start = start;
    }
    Ok(words)
}

/// Parse word boundaries from a sidecar JSON (array of words, `{words: [...]}`, or `{segments: [...]}`).
pub fn parse_sidecar_words(raw: &serde_json::Value) -> Result<Vec<TimedWord>> {
    let raw_list: Vec<&serde_json::Value> = if let Some(arr) = raw.as_array() {
        arr.iter().collect()
    } else if let Some(obj) = raw.as_object() {
        if let Some(words) = obj.get("words").and_then(|v| v.as_array())
            && !words.is_empty()
        {
            words.iter().collect()
        } else if let Some(segments) = obj.get("segments").and_then(|v| v.as_array()) {
            let mut out = Vec::new();
            for seg in segments {
                let words = seg
                    .as_object()
                    .and_then(|s| s.get("words"))
                    .and_then(|w| w.as_array())
                    .ok_or_else(|| {
                        NarrationError::InvalidInput(
                            "transcript segment must contain a word array".into(),
                        )
                    })?;
                out.extend(words.iter());
            }
            out
        } else {
            return Err(NarrationError::InvalidInput(
                "timing sidecar requires a word array or word-timed segments".into(),
            ));
        }
    } else {
        return Err(NarrationError::InvalidInput(
            "timing sidecar requires a word array or word-timed segments".into(),
        ));
    };

    raw_list.into_iter().map(parse_word_value).collect()
}

fn parse_word_value(val: &serde_json::Value) -> Result<TimedWord> {
    let obj = val
        .as_object()
        .ok_or_else(|| NarrationError::InvalidInput("word boundary must be an object".into()))?;
    let word = obj
        .get("word")
        .or_else(|| obj.get("text"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            NarrationError::InvalidInput("word boundary text must be a nonempty string".into())
        })?;
    let start = obj
        .get("start")
        .or_else(|| obj.get("start_s"))
        .and_then(|v| v.as_f64())
        .ok_or_else(|| {
            NarrationError::InvalidInput(format!("start of '{word}' must be a number"))
        })?;
    let end = obj
        .get("end")
        .or_else(|| obj.get("end_s"))
        .and_then(|v| v.as_f64())
        .ok_or_else(|| {
            NarrationError::InvalidInput(format!("end of '{word}' must be a number"))
        })?;
    let confidence = obj
        .get("confidence")
        .or_else(|| obj.get("probability"))
        .and_then(|v| v.as_f64());
    Ok(TimedWord {
        word: word.to_owned(),
        start,
        end,
        confidence,
    })
}

/// Resolve a named marker target (`word` + 1-based `occurrence`) against a word list.
pub fn resolve_marker(name: &str, target: &MarkerTarget, words: &[TimedWord]) -> Result<f64> {
    let query = clean_word(target.word());
    let mut remaining = target.occurrence().max(1);
    for word in words {
        if !query.is_empty() && query == clean_word(&word.word) {
            remaining -= 1;
            if remaining == 0 {
                return Ok(word.start);
            }
        }
    }
    Err(NarrationError::InvalidInput(format!(
        "marker '{name}' did not match a spoken word"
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

fn shifted_time(time: f64, offset_frames: i64) -> f64 {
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
            narration_takes: self.narration_takes.as_ref().map(|map| {
                map.iter()
                    .map(|(k, v)| (k.clone(), v.start..v.end))
                    .collect()
            }),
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
    let end = shifted
        .iter()
        .map(|w| w.end)
        .fold(start, f64::max);
    TimelineSegment {
        id: index,
        start,
        end,
        text: text.to_owned(),
        words: shifted,
    }
}

fn shift_segments(segments: &[TimelineSegment], offset_frames: i64) -> Vec<TimelineSegment> {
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

/// A contiguous audio region with local-time segments and markers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Region {
    pub pcm: Vec<i16>,
    pub segments: Vec<TimelineSegment>,
    pub markers: BTreeMap<String, f64>,
}

/// Serializable metadata for a `Region` (audio frames are stored in the chapter WAV).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RegionState {
    pub frames: usize,
    #[serde(default)]
    pub segments: Vec<TimelineSegment>,
    #[serde(default)]
    pub markers: BTreeMap<String, f64>,
}

impl Region {
    pub fn state(&self) -> RegionState {
        RegionState {
            frames: self.pcm.len(),
            segments: self.segments.clone(),
            markers: self.markers.clone(),
        }
    }
}

/// A single paragraph take within a `ChapterTimeline`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParagraphTake {
    pub text: String,
    pub speech: Region,
    pub after: Region,
    pub voice: Option<String>,
    pub rate: Option<String>,
    pub candidate: Option<String>,
    pub pause: usize,
    pub authored_markers: Vec<String>,
    pub unmapped: bool,
}

/// Serializable state for a `ParagraphTake`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParagraphTakeState {
    pub text: String,
    pub speech: RegionState,
    #[serde(default)]
    pub after: RegionState,
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default)]
    pub rate: Option<String>,
    #[serde(default)]
    pub candidate: Option<String>,
    #[serde(default)]
    pub pause: usize,
    #[serde(default)]
    pub authored_markers: Vec<String>,
    #[serde(default)]
    pub unmapped: bool,
}

impl ParagraphTake {
    pub fn state(&self) -> ParagraphTakeState {
        ParagraphTakeState {
            text: self.text.clone(),
            speech: self.speech.state(),
            after: self.after.state(),
            voice: self.voice.clone(),
            rate: self.rate.clone(),
            candidate: self.candidate.clone(),
            pause: self.pause,
            authored_markers: self.authored_markers.clone(),
            unmapped: self.unmapped,
        }
    }
}

/// Serializable chapter state stored in `state.json` (and GUI `.amxn` mix layout).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChapterState {
    pub order: Vec<String>,
    #[serde(default)]
    pub leading: RegionState,
    #[serde(default)]
    pub takes: BTreeMap<String, ParagraphTakeState>,
}

/// Sample-accurate chapter layout supporting paragraph retakes, splicing, and marker rebasing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChapterTimeline {
    pub order: Vec<String>,
    pub takes: HashMap<String, ParagraphTake>,
    pub leading: Region,
}

fn is_managed_paragraph_id(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("p_") else {
        return false;
    };
    if rest.len() < 18 {
        return false;
    }
    let (hex_part, tail) = rest.split_at(16);
    if !hex_part.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return false;
    }
    let Some(num_part) = tail.strip_prefix('_') else {
        return false;
    };
    !num_part.is_empty()
        && !num_part.starts_with('0')
        && num_part.bytes().all(|b| b.is_ascii_digit())
}

impl ChapterTimeline {
    /// Create an empty timeline with the given paragraph order.
    pub fn empty(sentences: &[SentenceSpec]) -> Self {
        Self {
            order: sentences.iter().map(|s| s.id.clone()).collect(),
            takes: HashMap::new(),
            leading: Region::default(),
        }
    }

    /// Assemble the full chapter into `(pcm_clips, ChapterTranscript)`.
    pub fn assemble(&self) -> (Vec<(Vec<i16>, usize)>, ChapterTranscript) {
        let mut chunks: Vec<(Vec<i16>, usize)> = Vec::new();
        let mut segments: Vec<TimelineSegment> = Vec::new();
        let mut markers: BTreeMap<String, f64> = BTreeMap::new();
        let mut narration_takes: BTreeMap<String, SegmentRange> = BTreeMap::new();
        let mut managed = false;
        let mut offset: i64 = 0;

        fn push_region(
            region: &Region,
            pause: usize,
            offset: &mut i64,
            chunks: &mut Vec<(Vec<i16>, usize)>,
            segments: &mut Vec<TimelineSegment>,
            markers: &mut BTreeMap<String, f64>,
        ) {
            chunks.push((region.pcm.clone(), pause));
            segments.extend(shift_segments(&region.segments, *offset));
            for (name, &time) in &region.markers {
                markers.insert(name.clone(), shifted_time(time, *offset));
            }
            *offset += region.pcm.len() as i64 + pause as i64;
        }

        push_region(&self.leading, 0, &mut offset, &mut chunks, &mut segments, &mut markers);
        for name in &self.order {
            let is_managed = is_managed_paragraph_id(name);
            managed |= is_managed;
            if let Some(take) = self.takes.get(name) {
                let start = segments.len();
                push_region(&take.speech, take.pause, &mut offset, &mut chunks, &mut segments, &mut markers);
                if is_managed && !take.unmapped && segments.len() > start {
                    narration_takes.insert(
                        name.clone(),
                        SegmentRange {
                            start,
                            end: segments.len(),
                        },
                    );
                }
                push_region(&take.after, 0, &mut offset, &mut chunks, &mut segments, &mut markers);
            }
        }
        for (index, segment) in segments.iter_mut().enumerate() {
            segment.id = index;
        }
        let transcript = ChapterTranscript {
            duration: shifted_time(0.0, offset),
            markers,
            segments,
            narration_takes: managed.then_some(narration_takes),
        };
        (chunks, transcript)
    }

    /// Snapshot the chapter structure without audio bytes (stored alongside the WAV).
    pub fn state(&self) -> ChapterState {
        ChapterState {
            order: self.order.clone(),
            leading: self.leading.state(),
            takes: self
                .takes
                .iter()
                .map(|(k, v)| (k.clone(), v.state()))
                .collect(),
        }
    }

    /// Reconstruct a `ChapterTimeline` from its saved `ChapterState` and chapter PCM buffer.
    pub fn from_state(state: &ChapterState, pcm: &[i16]) -> Result<Self> {
        let mut offset = 0usize;
        let total = pcm.len();

        let take_region = |record: &RegionState, offset: &mut usize| -> Result<Region> {
            let end = offset
                .checked_add(record.frames)
                .filter(|&end| end <= total)
                .ok_or_else(|| {
                    NarrationError::InvalidInput(
                        "revision contains an invalid sample range".into(),
                    )
                })?;
            let clip = slice_samples(pcm, *offset, end).to_vec();
            *offset = end;
            Ok(Region {
                pcm: clip,
                segments: record.segments.clone(),
                markers: record.markers.clone(),
            })
        };

        let leading = take_region(&state.leading, &mut offset)?;
        let order_set: HashSet<&String> = state.order.iter().collect();
        if order_set.len() != state.order.len()
            || !state.takes.keys().all(|k| order_set.contains(k))
        {
            return Err(NarrationError::InvalidInput(
                "revision contains an invalid paragraph order".into(),
            ));
        }

        let mut takes = HashMap::new();
        for name in &state.order {
            if let Some(record) = state.takes.get(name) {
                let speech = take_region(&record.speech, &mut offset)?;
                offset = offset
                    .checked_add(record.pause)
                    .filter(|&end| end <= total)
                    .ok_or_else(|| {
                        NarrationError::InvalidInput(
                            "revision contains an invalid sample range".into(),
                        )
                    })?;
                let after = take_region(&record.after, &mut offset)?;
                takes.insert(
                    name.clone(),
                    ParagraphTake {
                        text: record.text.clone(),
                        speech,
                        after,
                        voice: record.voice.clone(),
                        rate: record.rate.clone(),
                        candidate: record.candidate.clone(),
                        pause: record.pause,
                        authored_markers: record.authored_markers.clone(),
                        unmapped: record.unmapped,
                    },
                );
            }
        }

        if offset != total {
            return Err(NarrationError::InvalidInput(
                "revision sample ranges do not cover the chapter".into(),
            ));
        }

        Ok(Self {
            order: state.order.clone(),
            takes,
            leading,
        })
    }

    /// Reconcile paragraph order against updated script sentences, optionally transferring
    /// an unambiguous single-paragraph edit's take identity.
    pub fn reconcile(&mut self, sentences: &[SentenceSpec], transfer_edited: bool) {
        let current: Vec<String> = sentences.iter().map(|s| s.id.clone()).collect();
        let current_set: HashSet<&str> = current.iter().map(String::as_str).collect();
        let text_map: HashMap<&str, String> = sentences
            .iter()
            .map(|s| (s.id.as_str(), normalized_text(&s.text)))
            .collect();

        let opcodes = diff_opcodes(&self.order, &current);
        let mut layout = Vec::new();
        for op in opcodes {
            match op {
                DiffOp::Equal(old_range, new_range) => {
                    let _ = old_range;
                    layout.extend(current[new_range].iter().cloned());
                },
                DiffOp::Insert(new_range) => {
                    layout.extend(current[new_range].iter().cloned());
                },
                DiffOp::Delete(old_range) => {
                    for name in &self.order[old_range] {
                        if !current_set.contains(name.as_str()) && self.takes.contains_key(name) {
                            layout.push(name.clone());
                        }
                    }
                },
                DiffOp::Replace(old_range, new_range) => {
                    let old_slice = &self.order[old_range.clone()];
                    let new_slice = &current[new_range.clone()];
                    let mut consumed_old = false;
                    if transfer_edited
                        && old_slice.len() == 1
                        && new_slice.len() == 1
                        && self.takes.contains_key(&old_slice[0])
                    {
                        let old_id = &old_slice[0];
                        let new_id = &new_slice[0];
                        let can_transfer = !current_set.contains(old_id.as_str())
                            && !self.takes.contains_key(new_id)
                            && {
                                let prev = &self.takes[old_id];
                                !prev.unmapped
                                    || normalized_text(&prev.text) == text_map[new_id.as_str()]
                            };
                        if can_transfer {
                            let mut prev = self.takes.remove(old_id).unwrap();
                            prev.unmapped = false;
                            if normalized_text(&prev.text) == text_map[new_id.as_str()] {
                                prev.text = sentences[new_range.start].text.clone();
                            }
                            self.takes.insert(new_id.clone(), prev);
                            consumed_old = true;
                        }
                    }
                    if !consumed_old {
                        for name in old_slice {
                            if !current_set.contains(name.as_str()) && self.takes.contains_key(name)
                            {
                                layout.push(name.clone());
                            }
                        }
                    }
                    layout.extend(new_slice.iter().cloned());
                },
            }
        }
        self.order = layout;
    }

    /// Reconcile GUI workbench take bindings (take UUID -> current paragraph selector).
    pub fn reconcile_workbench(
        &mut self,
        sentences: &[SentenceSpec],
        bindings: &HashMap<String, String>,
        selected: &str,
    ) -> Result<()> {
        let current: HashSet<&str> = sentences.iter().map(|s| s.id.as_str()).collect();
        let mut takes: HashMap<String, ParagraphTake> = HashMap::new();
        let mut new_order = Vec::with_capacity(self.order.len());

        for (index, name) in self.order.iter().enumerate() {
            let Some(mut take) = self.takes.remove(name) else {
                new_order.push(name.clone());
                continue;
            };
            let mapped = match &take.candidate {
                None => Some(name.as_str()),
                Some(cand) => bindings.get(cand).map(String::as_str),
            };
            let target = match mapped {
                Some(id) if current.contains(id) => id.to_owned(),
                _ => format!("unmapped-workbench-{index}"),
            };
            if takes.contains_key(&target) {
                return Err(NarrationError::InvalidInput(
                    "Could not uniquely match the current narration paragraphs.".into(),
                ));
            }
            take.unmapped = !current.contains(target.as_str());
            new_order.push(target.clone());
            takes.insert(target, take);
        }

        // Deduplicate order preserving first occurrence.
        let mut seen = HashSet::new();
        new_order.retain(|id| seen.insert(id.clone()));
        self.order = new_order;
        self.takes = takes;

        if !self.takes.contains_key(selected) && self.takes.values().any(|t| t.unmapped) {
            return Err(NarrationError::InvalidInput(
                "Could not safely place this take in the current narration.".into(),
            ));
        }
        self.reconcile(sentences, false);
        Ok(())
    }

    /// Adopt a new candidate region for `sentence`, rebasing inherited markers and preserving `after`.
    pub fn adopt_take(
        &mut self,
        sentence: &SentenceSpec,
        mut region: Region,
        voice: Option<String>,
        rate: Option<String>,
        candidate_id: Option<String>,
    ) {
        let (rebased, after) = {
            let old = self.takes.get(&sentence.id);
            let rebased = rebase_markers(old, &region);
            let after = old.map(|o| o.after.clone()).unwrap_or_default();
            (rebased, after)
        };
        let mut merged_markers = rebased;
        merged_markers.extend(region.markers);
        region.markers = merged_markers;

        // Explicit definitions take precedence over marks inherited from a prior transcript.
        for name in sentence.markers.keys() {
            self.leading.markers.remove(name);
            for take in self.takes.values_mut() {
                take.speech.markers.remove(name);
                take.after.markers.remove(name);
            }
        }
        let pause_frames = (sentence.pause_after * f64::from(SAMPLE_RATE)).round() as usize;
        self.takes.insert(
            sentence.id.clone(),
            ParagraphTake {
                text: sentence.text.clone(),
                speech: region,
                after,
                voice,
                rate,
                candidate: candidate_id,
                pause: pause_frames,
                authored_markers: sentence.markers.keys().cloned().collect(),
                unmapped: false,
            },
        );
    }

    /// Import an external audio + `.speech.json` pair into a `ChapterTimeline`.
    pub fn from_external(
        sentences: &[SentenceSpec],
        pcm: &[i16],
        raw: &serde_json::Value,
        legacy_ranges: Option<&[(usize, usize)]>,
    ) -> Result<Self> {
        let segments = read_external_segments(raw, pcm.len())?;
        let partitions = match raw.get("narration_takes") {
            Some(tags) if !tags.is_null() => {
                match_tagged_paragraphs(sentences, segments.len(), tags)?
            },
            _ => match_paragraphs(sentences, &segments)?,
        };

        let mut boundaries: Vec<(Option<usize>, usize, usize, Vec<TimelineSegment>)> = Vec::new();
        for (index, first, limit) in partitions {
            let group = segments[first..limit].to_vec();
            let mut start = (group[0].start * f64::from(SAMPLE_RATE)).round() as usize;
            let max_end = group.iter().map(|s| s.end).fold(0.0_f64, f64::max);
            let mut end = (max_end * f64::from(SAMPLE_RATE)).round() as usize;
            if let Some(ranges) = legacy_ranges
                && limit == first + 1
                && first < ranges.len()
            {
                (start, end) = ranges[first];
            }
            if end <= start || boundaries.last().is_some_and(|last| start < last.2) {
                return Err(NarrationError::InvalidInput(
                    "existing transcript paragraph boundaries overlap or contain no audio".into(),
                ));
            }
            boundaries.push((index, start, end, group));
        }

        if boundaries.is_empty() {
            return Err(NarrationError::InvalidInput(
                "existing speech has no matching chapter paragraphs".into(),
            ));
        }

        let mut order: Vec<String> = sentences.iter().map(|s| s.id.clone()).collect();
        let leading_end = boundaries[0].1;
        let leading = Region {
            pcm: slice_samples(pcm, 0, leading_end).to_vec(),
            segments: Vec::new(),
            markers: BTreeMap::new(),
        };

        // Track region offsets for marker placement: (frame_offset, target_slot)
        enum MarkerTargetSlot {
            Leading,
            Speech(String),
            After(String),
        }
        let mut region_slots: Vec<(usize, MarkerTargetSlot)> =
            vec![(0, MarkerTargetSlot::Leading)];
        let mut takes: HashMap<String, ParagraphTake> = HashMap::new();

        for (ordinal, (index, start, end, group)) in boundaries.iter().enumerate() {
            let gap_end = boundaries
                .get(ordinal + 1)
                .map(|next| next.1)
                .unwrap_or(pcm.len());
            let speech = Region {
                pcm: slice_samples(pcm, *start, *end).to_vec(),
                segments: shift_segments(group, -(*start as i64)),
                markers: BTreeMap::new(),
            };
            let after = Region {
                pcm: slice_samples(pcm, *end, gap_end).to_vec(),
                segments: Vec::new(),
                markers: BTreeMap::new(),
            };
            let mut prior_text = group
                .iter()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let name = match index {
                None => {
                    let next_id = boundaries[ordinal + 1..]
                        .iter()
                        .find_map(|(idx, _, _, _)| idx.map(|i| sentences[i].id.as_str()));
                    let mut candidate = format!("unmapped-{ordinal}");
                    while order.contains(&candidate) {
                        candidate = format!("_{candidate}");
                    }
                    let insert_pos = next_id
                        .and_then(|nid| order.iter().position(|id| id == nid))
                        .unwrap_or(order.len());
                    order.insert(insert_pos, candidate.clone());
                    candidate
                },
                Some(i) => {
                    let sentence = &sentences[*i];
                    if normalized_text(&prior_text) == normalized_text(&sentence.text) {
                        prior_text = sentence.text.clone();
                    }
                    sentence.id.clone()
                },
            };
            region_slots.push((*start, MarkerTargetSlot::Speech(name.clone())));
            region_slots.push((*end, MarkerTargetSlot::After(name.clone())));
            takes.insert(
                name,
                ParagraphTake {
                    text: prior_text,
                    speech,
                    after,
                    voice: None,
                    rate: None,
                    candidate: None,
                    pause: 0,
                    authored_markers: Vec::new(),
                    unmapped: index.is_none(),
                },
            );
        }

        let mut chapter = Self {
            order,
            takes,
            leading,
        };

        if let Some(markers_val) = raw.get("markers") {
            let markers_obj = markers_val.as_object().ok_or_else(|| {
                NarrationError::InvalidInput(
                    "existing transcript markers must be an object with numeric times".into(),
                )
            })?;
            for (name, val) in markers_obj {
                let time = parse_nonneg_seconds(val, &format!("marker '{name}'"))?;
                let frame = (time * f64::from(SAMPLE_RATE)).round() as usize;
                if frame > pcm.len() {
                    return Err(NarrationError::InvalidInput(format!(
                        "marker '{name}' is outside the existing audio"
                    )));
                }
                let (offset, slot) = region_slots
                    .iter()
                    .rev()
                    .find(|(off, _)| *off <= frame)
                    .expect("leading slot at offset 0 always matches");
                let local_time = shifted_time(time, -(*offset as i64));
                match slot {
                    MarkerTargetSlot::Leading => {
                        chapter.leading.markers.insert(name.clone(), local_time);
                    },
                    MarkerTargetSlot::Speech(id) => {
                        chapter
                            .takes
                            .get_mut(id)
                            .unwrap()
                            .speech
                            .markers
                            .insert(name.clone(), local_time);
                    },
                    MarkerTargetSlot::After(id) => {
                        chapter
                            .takes
                            .get_mut(id)
                            .unwrap()
                            .after
                            .markers
                            .insert(name.clone(), local_time);
                    },
                }
            }
        }

        Ok(chapter)
    }
}

fn read_external_segments(
    raw: &serde_json::Value,
    audio_frames: usize,
) -> Result<Vec<TimelineSegment>> {
    let segs = raw
        .as_object()
        .and_then(|o| o.get("segments"))
        .and_then(|v| v.as_array())
        .filter(|arr| !arr.is_empty())
        .ok_or_else(|| {
            NarrationError::InvalidInput(
                "existing chapter transcript requires timed segments".into(),
            )
        })?;

    let mut result = Vec::with_capacity(segs.len());
    let mut previous = 0.0_f64;
    for (idx, entry) in segs.iter().enumerate() {
        let obj = entry.as_object().ok_or_else(|| {
            NarrationError::InvalidInput("existing transcript segment must be an object".into())
        })?;
        let words = match obj.get("words") {
            Some(w_val) => {
                let arr = w_val.as_array().ok_or_else(|| {
                    NarrationError::InvalidInput(
                        "transcript segment must contain a word array".into(),
                    )
                })?;
                if arr.is_empty() {
                    Vec::new()
                } else {
                    let parsed: Vec<TimedWord> =
                        arr.iter().map(parse_word_value).collect::<Result<_>>()?;
                    validate_words(&parsed, audio_frames)?
                }
            },
            None => Vec::new(),
        };

        let start = obj
            .get("start")
            .or_else(|| obj.get("start_s"))
            .map(|v| parse_nonneg_seconds(v, "segment start"))
            .transpose()?
            .or_else(|| words.first().map(|w| w.start))
            .ok_or_else(|| {
                NarrationError::InvalidInput("segment start must be a finite, nonnegative number".into())
            })?;
        let word_end = words.iter().map(|w| w.end).fold(start, f64::max);
        let end = obj
            .get("end")
            .or_else(|| obj.get("end_s"))
            .map(|v| parse_nonneg_seconds(v, "segment end"))
            .transpose()?
            .unwrap_or(word_end);

        if start < previous
            || end < start
            || (end * f64::from(SAMPLE_RATE)).round() as usize > audio_frames
        {
            return Err(NarrationError::InvalidInput(
                "existing transcript segments must be ordered and within the audio".into(),
            ));
        }
        previous = start;

        let text = match obj.get("text") {
            Some(v) if !v.is_null() => v
                .as_str()
                .ok_or_else(|| {
                    NarrationError::InvalidInput(
                        "existing transcript segment text must be a string".into(),
                    )
                })?
                .trim()
                .to_owned(),
            _ => words
                .iter()
                .map(|w| w.word.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        };
        let min_start = words.first().map(|w| w.start.min(start)).unwrap_or(start);
        result.push(TimelineSegment {
            id: idx,
            start: min_start,
            end: end.max(word_end),
            text,
            words,
        });
    }
    Ok(result)
}

fn match_paragraphs(
    sentences: &[SentenceSpec],
    segments: &[TimelineSegment],
) -> Result<Vec<(Option<usize>, usize, usize)>> {
    let seg_text: Vec<String> = segments.iter().map(|s| normalized_text(&s.text)).collect();
    let mut exact: Vec<(usize, usize, usize)> = Vec::new();
    let mut floor = 0usize;

    for (index, sentence) in sentences.iter().enumerate() {
        let target = normalized_text(&sentence.text);
        let mut matched_end = None;
        for start in floor..segments.len() {
            let mut prefix = String::new();
            for (end, text) in seg_text.iter().enumerate().skip(start) {
                prefix.push_str(text);
                if !target.is_empty() && prefix == target {
                    exact.push((index, start, end + 1));
                    matched_end = Some(end + 1);
                    break;
                }
                if !target.starts_with(&prefix) {
                    break;
                }
            }
            if matched_end.is_some() {
                break;
            }
        }
        if let Some(next_floor) = matched_end {
            floor = next_floor;
        }
    }

    let mut partitions = Vec::new();
    let mut next_paragraph = 0usize;
    let mut next_segment = 0usize;
    let sentinel = (sentences.len(), segments.len(), segments.len());
    for (index, start, end) in exact.iter().copied().chain(std::iter::once(sentinel)) {
        if start > next_segment {
            let gap = index.saturating_sub(next_paragraph);
            if gap == 1 && (!exact.is_empty() || segments.len() == 1) {
                partitions.push((Some(next_paragraph), next_segment, start));
            } else if gap == 0 && !exact.is_empty() {
                partitions.push((None, next_segment, start));
            } else {
                return Err(NarrationError::InvalidInput(
                    "cannot match existing speech to the chapter paragraphs; keep the original paragraph order and timed transcript".into(),
                ));
            }
        }
        if index < sentences.len() {
            partitions.push((Some(index), start, end));
        }
        next_paragraph = index + 1;
        next_segment = end;
    }
    Ok(partitions)
}

fn match_tagged_paragraphs(
    sentences: &[SentenceSpec],
    segment_count: usize,
    tags: &serde_json::Value,
) -> Result<Vec<(Option<usize>, usize, usize)>> {
    let obj = tags.as_object().ok_or_else(|| {
        NarrationError::InvalidInput("narration_takes must map paragraph IDs to segment ranges".into())
    })?;
    let sentence_indexes: HashMap<&str, usize> = sentences
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.as_str(), i))
        .collect();
    let mut ranges: Vec<(usize, usize, Option<usize>)> = Vec::with_capacity(obj.len());
    for (name, span) in obj {
        let span_obj = span.as_object().ok_or_else(|| {
            NarrationError::InvalidInput(
                "managed narration transcript contains an invalid segment range".into(),
            )
        })?;
        let start = span_obj
            .get("start")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| {
                NarrationError::InvalidInput(
                    "managed narration transcript contains an invalid segment range".into(),
                )
            })? as usize;
        let end = span_obj
            .get("end")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| {
                NarrationError::InvalidInput(
                    "managed narration transcript contains an invalid segment range".into(),
                )
            })? as usize;
        if start >= end || end > segment_count {
            return Err(NarrationError::InvalidInput(
                "managed narration transcript contains an invalid segment range".into(),
            ));
        }
        ranges.push((start, end, sentence_indexes.get(name.as_str()).copied()));
    }
    ranges.sort_by_key(|&(start, _, _)| start);
    let mut partitions = Vec::new();
    let mut previous_end = 0usize;
    let mut previous_index: Option<usize> = None;
    for (start, end, index) in ranges {
        if start < previous_end
            || (index.is_some() && previous_index.is_some_and(|prev| index.unwrap() <= prev))
        {
            return Err(NarrationError::InvalidInput(
                "managed narration transcript overlaps or differs from the current paragraph order"
                    .into(),
            ));
        }
        if start > previous_end {
            partitions.push((None, previous_end, start));
        }
        partitions.push((index, start, end));
        previous_end = end;
        if index.is_some() {
            previous_index = index;
        }
    }
    if previous_end < segment_count {
        partitions.push((None, previous_end, segment_count));
    }
    Ok(partitions)
}

/// Rebase inherited (non-authored) markers from `previous` onto `current` using character-level alignment.
pub fn rebase_markers(
    previous: Option<&ParagraphTake>,
    current: &Region,
) -> BTreeMap<String, f64> {
    let Some(prev) = previous else {
        return BTreeMap::new();
    };
    let (old_chars, old_times) = character_times(&prev.speech);
    let (new_chars, new_times) = character_times(current);
    let matching = lcs_char_mapping(&old_chars, &new_chars);

    let max_duration = current.pcm.len() as f64 / f64::from(SAMPLE_RATE);
    let mut marks = BTreeMap::new();
    for (name, &orig_time) in &prev.speech.markers {
        if prev.authored_markers.iter().any(|m| m == name) {
            continue;
        }
        let mut time = orig_time;
        for (idx, &(start, end)) in old_times.iter().enumerate() {
            if (start <= time && time < end) || (start == end && end == time) {
                if let Some(&mapped_idx) = matching.get(&idx) {
                    let (new_start, new_end) = new_times[mapped_idx];
                    let fraction = if end > start {
                        (time - start) / (end - start)
                    } else {
                        0.0
                    };
                    time = new_start + fraction * (new_end - new_start);
                }
                break;
            }
        }
        marks.insert(name.clone(), round6(time.clamp(0.0, max_duration)));
    }
    marks
}

fn character_times(region: &Region) -> (Vec<char>, Vec<(f64, f64)>) {
    let mut chars = Vec::new();
    let mut times = Vec::new();
    for segment in &region.segments {
        for word in &segment.words {
            let value = normalized_text(&word.word);
            let char_count = value.chars().count();
            if char_count > 0 {
                let start = word.start;
                let step = (word.end - start) / char_count as f64;
                for (i, ch) in value.chars().enumerate() {
                    chars.push(ch);
                    times.push((start + i as f64 * step, start + (i + 1) as f64 * step));
                }
            }
        }
    }
    (chars, times)
}

#[derive(Debug)]
enum DiffOp {
    Equal(std::ops::Range<usize>, std::ops::Range<usize>),
    Replace(std::ops::Range<usize>, std::ops::Range<usize>),
    Delete(std::ops::Range<usize>),
    Insert(std::ops::Range<usize>),
}

/// Compute LCS-based diff opcodes between two slices of strings (equivalent to Python's `SequenceMatcher::get_opcodes`).
fn diff_opcodes(a: &[String], b: &[String]) -> Vec<DiffOp> {
    let n = a.len();
    let m = b.len();
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut matches: Vec<(usize, usize)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            matches.push((i, j));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }

    let mut ops = Vec::new();
    let (mut ai, mut bi) = (0, 0);
    for (mi, mj) in matches.into_iter().chain(std::iter::once((n, m))) {
        if ai < mi && bi < mj {
            ops.push(DiffOp::Replace(ai..mi, bi..mj));
        } else if ai < mi {
            ops.push(DiffOp::Delete(ai..mi));
        } else if bi < mj {
            ops.push(DiffOp::Insert(bi..mj));
        }
        if mi < n && mj < m {
            // Merge contiguous Equal ops.
            if let Some(DiffOp::Equal(prev_a, prev_b)) = ops.last_mut()
                && prev_a.end == mi
                && prev_b.end == mj
            {
                prev_a.end = mi + 1;
                prev_b.end = mj + 1;
            } else {
                ops.push(DiffOp::Equal(mi..mi + 1, mj..mj + 1));
            }
        }
        ai = mi + 1;
        bi = mj + 1;
    }
    ops
}

fn lcs_char_mapping(a: &[char], b: &[char]) -> HashMap<usize, usize> {
    let n = a.len();
    let m = b.len();
    if n == 0 || m == 0 {
        return HashMap::new();
    }
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut map = HashMap::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            map.insert(i, j);
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    map
}
