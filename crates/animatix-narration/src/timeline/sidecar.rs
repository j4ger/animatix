//! Word-timing validation and external sidecar `.speech.json` parsing.

use crate::error::{NarrationError, Result};
use crate::pcm::SAMPLE_RATE;

use super::TimedWord;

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

pub(super) fn parse_word_value(val: &serde_json::Value) -> Result<TimedWord> {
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
        .ok_or_else(|| NarrationError::InvalidInput(format!("end of '{word}' must be a number")))?;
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
