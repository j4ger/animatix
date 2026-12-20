//! OpenAI-compatible `/v1/audio/transcriptions` (`timestamp_granularities[]=word`) HTTP aligner.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::aligner::SpeechAligner;
use crate::config::resolve_secret;
use crate::error::{NarrationError, Result};
use crate::pcm::{ASR_SAMPLE_RATE, encode_wav_bytes, f32_to_i16};
use crate::timeline::{Lexicon, TimedWord, parse_sidecar_words};

/// HTTP aligner targeting OpenAI-compatible `/v1/audio/transcriptions` endpoints.
#[derive(Debug, Clone)]
pub struct WhisperApiAligner {
    base_url: String,
    api_key_spec: String,
    model: String,
    language: Option<String>,
    aligner_id: String,
}

impl WhisperApiAligner {
    pub fn new(
        base_url: String,
        api_key_spec: String,
        model: String,
        language: Option<String>,
    ) -> Self {
        let base_url = base_url.trim().trim_end_matches('/').to_owned();
        let aligner_id = format!("whisper-api:{base_url}:{model}");
        Self {
            base_url,
            api_key_spec,
            model,
            language,
            aligner_id,
        }
    }

    pub fn transcriptions_url(&self) -> String {
        format!("{}/audio/transcriptions", self.base_url)
    }
}

impl SpeechAligner for WhisperApiAligner {
    fn id(&self) -> &str {
        &self.aligner_id
    }

    fn align(
        &self,
        pcm_16k: &[f32],
        script_text: &str,
        lexicon: &Lexicon,
        cancel: &AtomicBool,
    ) -> Result<Vec<TimedWord>> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        let api_key = resolve_secret(&self.api_key_spec)?;
        let wav_bytes = encode_wav_bytes(&f32_to_i16(pcm_16k), ASR_SAMPLE_RATE)?;
        let boundary = format!("----AnimatixBoundary{}", uuid::Uuid::new_v4().simple());
        let body = build_multipart_body(
            &boundary,
            &wav_bytes,
            &self.model,
            script_text,
            self.language.as_deref(),
        );
        let url = self.transcriptions_url();

        let mut request = crate::http_agent()
            .post(&url)
            .header("Content-Type", &format!("multipart/form-data; boundary={boundary}"));
        if let Some(key) = api_key {
            request = request.header("Authorization", &format!("Bearer {key}"));
        }

        let mut response = request.send(&body).map_err(|err| {
            NarrationError::Http(format!("Whisper API alignment request to {url} failed: {err}"))
        })?;

        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }

        let raw: serde_json::Value = response.body_mut().read_json().map_err(|err| {
            NarrationError::Http(format!("invalid Whisper API response JSON: {err}"))
        })?;

        let words = parse_whisper_transcription_response(&raw)?;
        let duration = pcm_16k.len() as f64 / f64::from(ASR_SAMPLE_RATE);
        Ok(reconcile_words_with_lexicon(words, script_text, duration, lexicon))
    }
}

pub(crate) fn reconcile_words_with_lexicon(
    words: Vec<TimedWord>,
    script_text: &str,
    pcm_duration: f64,
    lexicon: &Lexicon,
) -> Vec<TimedWord> {
    if lexicon.is_empty() || script_text.trim().is_empty() || words.is_empty() {
        return words;
    }
    let mut tokens = Vec::with_capacity(words.len());
    let mut timestamps = Vec::with_capacity(words.len());
    for w in &words {
        let chars: Vec<char> = w.word.chars().collect();
        if chars.len() <= 1 {
            tokens.push(w.word.clone());
            timestamps.push(w.start);
        } else {
            let span = (w.end - w.start).max(0.0);
            let count = chars.len() as f64;
            for (idx, ch) in chars.into_iter().enumerate() {
                tokens.push(ch.to_string());
                timestamps.push(w.start + span * (idx as f64 / count));
            }
        }
    }
    let max_end = words.iter().map(|w| w.end).fold(0.0_f64, f64::max);
    let duration = max_end.max(pcm_duration);
    crate::timeline::match_tokens_to_words(script_text, &tokens, &timestamps, duration, lexicon)
        .unwrap_or(words)
}

pub(crate) fn parse_whisper_transcription_response(
    raw: &serde_json::Value,
) -> Result<Vec<TimedWord>> {
    parse_sidecar_words(raw).map_err(|err| {
        NarrationError::Aligner(format!(
            "Whisper API response did not contain word timestamps: {err}"
        ))
    })
}

fn build_multipart_body(
    boundary: &str,
    wav_bytes: &[u8],
    model: &str,
    prompt: &str,
    language: Option<&str>,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav_bytes.len() + 1024);

    let mut push_field = |name: &str, value: &str| {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(value.as_bytes());
        body.extend_from_slice(b"\r\n");
    };

    push_field("model", model);
    push_field("response_format", "verbose_json");
    push_field("timestamp_granularities[]", "word");
    if !prompt.trim().is_empty() {
        push_field("prompt", prompt);
    }
    if let Some(lang) = language.filter(|l| !l.trim().is_empty()) {
        push_field("language", lang);
    }

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n",
    );
    body.extend_from_slice(b"Content-Type: audio/wav\r\n\r\n");
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(b"\r\n");
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}
