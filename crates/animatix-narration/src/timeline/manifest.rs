//! Chapter JSON manifest parsing and validation.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use crate::config::DEFAULT_EDGE_VOICE;
use crate::error::{NarrationError, Result};
use crate::pcm::format_signed_rate;

use super::{MarkerTarget, SentenceSpec};

/// Read and validate a chapter JSON manifest (`{"voice", "rate", "pause_after", "sentences": [...]}`).
pub fn read_chapter_manifest(path: &Path, allow_empty: bool) -> Result<Vec<SentenceSpec>> {
    read_chapter_manifest_with_default_voice(path, allow_empty, None)
}

/// Read and validate a chapter JSON manifest with an optional fallback voice
/// (used when neither the chapter nor a sentence specifies `"voice"`).
pub fn read_chapter_manifest_with_default_voice(
    path: &Path,
    allow_empty: bool,
    fallback_voice: Option<&str>,
) -> Result<Vec<SentenceSpec>> {
    read_chapter_manifest_with_defaults(path, allow_empty, fallback_voice, None)
}

/// Read and validate a chapter JSON manifest with optional fallback voice and rate
/// (used when neither the chapter nor a sentence specifies `"voice"` or `"rate"`).
pub fn read_chapter_manifest_with_defaults(
    path: &Path,
    allow_empty: bool,
    fallback_voice: Option<&str>,
    fallback_rate: Option<&str>,
) -> Result<Vec<SentenceSpec>> {
    let raw_text = std::fs::read_to_string(path)?;
    parse_chapter_manifest_with_defaults(&raw_text, allow_empty, fallback_voice, fallback_rate)
}

/// Parse and validate a chapter JSON manifest from a string.
pub fn parse_chapter_manifest(json_str: &str, allow_empty: bool) -> Result<Vec<SentenceSpec>> {
    parse_chapter_manifest_with_defaults(json_str, allow_empty, None, None)
}

/// Parse and validate a chapter JSON manifest from a string with an optional fallback voice.
pub fn parse_chapter_manifest_with_default_voice(
    json_str: &str,
    allow_empty: bool,
    fallback_voice: Option<&str>,
) -> Result<Vec<SentenceSpec>> {
    parse_chapter_manifest_with_defaults(json_str, allow_empty, fallback_voice, None)
}

/// Parse and validate a chapter JSON manifest from a string with optional fallback voice and rate.
pub fn parse_chapter_manifest_with_defaults(
    json_str: &str,
    allow_empty: bool,
    fallback_voice: Option<&str>,
    fallback_rate: Option<&str>,
) -> Result<Vec<SentenceSpec>> {
    let source: serde_json::Value = serde_json::from_str(json_str)?;
    let obj = source
        .as_object()
        .ok_or_else(|| NarrationError::InvalidInput("chapter requires a JSON object".into()))?;
    let sentences_val = obj.get("sentences").and_then(|v| v.as_array()).ok_or_else(|| {
        NarrationError::InvalidInput("chapter requires a 'sentences' array".into())
    })?;
    if !allow_empty && sentences_val.is_empty() {
        return Err(NarrationError::InvalidInput(
            "chapter requires a nonempty 'sentences' array".into(),
        ));
    }

    let fallback = fallback_voice
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(DEFAULT_EDGE_VOICE);
    let default_voice = obj.get("voice").and_then(|v| v.as_str()).unwrap_or(fallback);
    let fallback_rate_str = fallback_rate.map(str::trim).filter(|r| !r.is_empty()).unwrap_or("+0%");
    let default_rate = obj.get("rate").and_then(|v| v.as_str()).unwrap_or(fallback_rate_str);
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
            return Err(NarrationError::InvalidInput(format!("duplicate sentence id '{id}'")));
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
                NarrationError::InvalidInput(format!(
                    "markers of sentence '{id}' must be an object"
                ))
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
        return Err(NarrationError::InvalidInput(format!("{label} must be a nonempty string")));
    }
    Ok(trimmed.to_owned())
}

pub(super) fn parse_nonneg_seconds(value: &serde_json::Value, label: &str) -> Result<f64> {
    let num = value.as_f64().ok_or_else(|| {
        NarrationError::InvalidInput(format!("{label} must be a finite, nonnegative number"))
    })?;
    if !num.is_finite() || !(0.0..=3600.0).contains(&num) {
        return Err(NarrationError::InvalidInput(format!(
            "{label} must be a finite number between 0 and 3600 seconds"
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
