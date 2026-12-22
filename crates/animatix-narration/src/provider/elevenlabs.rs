//! Pure-Rust HTTP provider for ElevenLabs `/v1/text-to-speech/{voice_id}/with-timestamps`.
//!
//! Returns native word-level timestamps derived from ElevenLabs character alignment
//! arrays, and requests `pcm_24000` output so no FFmpeg decoding is required.

use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::config::resolve_secret;
use crate::error::{NarrationError, Result};
use crate::pcm::normalize_audio_bytes;
use crate::provider::{
    ProviderCapabilities, SynthesisRequest, SynthesizedTake, TtsProvider, VoiceInfo,
};
use crate::timeline::TimedWord;

use crate::config::DEFAULT_ELEVENLABS_BASE_URL;

/// ElevenLabs HTTP TTS provider with native character-to-word timestamp alignment.
#[derive(Debug, Clone)]
pub struct ElevenLabsProvider {
    api_key_spec: String,
    model_id: String,
    base_url: String,
    provider_id: String,
}

impl ElevenLabsProvider {
    pub fn new(api_key_spec: String, model_id: String, base_url: Option<String>) -> Self {
        let base_url = base_url
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_ELEVENLABS_BASE_URL.into())
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let provider_id = format!("elevenlabs:{model_id}");
        Self {
            api_key_spec,
            model_id,
            base_url,
            provider_id,
        }
    }
}

#[derive(Serialize)]
struct ElevenLabsRequest<'a> {
    text: &'a str,
    model_id: &'a str,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ElevenLabsResponse {
    pub audio_base64: String,
    #[serde(default)]
    pub alignment: Option<ElevenLabsAlignment>,
    #[serde(default)]
    pub normalized_alignment: Option<ElevenLabsAlignment>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ElevenLabsAlignment {
    pub characters: Vec<String>,
    pub character_start_times_seconds: Vec<f64>,
    pub character_end_times_seconds: Vec<f64>,
}

#[derive(Deserialize)]
struct ElevenLabsVoicesResponse {
    #[serde(default)]
    voices: Vec<ElevenLabsVoiceEntry>,
}

#[derive(Deserialize)]
struct ElevenLabsVoiceEntry {
    voice_id: String,
    name: String,
}

impl TtsProvider for ElevenLabsProvider {
    fn id(&self) -> &str {
        &self.provider_id
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            native_word_timestamps: true,
            supports_rate: false,
            requires_network: true,
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>> {
        let api_key = resolve_secret(&self.api_key_spec)?
            .ok_or_else(|| NarrationError::InvalidInput("ElevenLabs requires an API key".into()))?;
        let url = format!("{}/voices", self.base_url);
        let mut response = crate::http_agent()
            .get(&url)
            .header("xi-api-key", &api_key)
            .call()
            .map_err(|err| {
                NarrationError::Http(format!("failed listing ElevenLabs voices: {err}"))
            })?;
        let payload: ElevenLabsVoicesResponse = response.body_mut().read_json().map_err(|err| {
            NarrationError::Http(format!("invalid ElevenLabs voices JSON: {err}"))
        })?;
        Ok(payload
            .voices
            .into_iter()
            .map(|v| VoiceInfo {
                id: v.voice_id,
                name: v.name,
                locale: None,
                gender: None,
            })
            .collect())
    }

    fn synthesize(&self, req: &SynthesisRequest, cancel: &AtomicBool) -> Result<SynthesizedTake> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        let api_key = resolve_secret(&self.api_key_spec)?
            .ok_or_else(|| NarrationError::InvalidInput("ElevenLabs requires an API key".into()))?;
        if req.voice.is_empty()
            || req.voice.contains("..")
            || req.voice.bytes().any(|b| matches!(b, b'/' | b'\\' | b'?' | b'#' | b'%' | b' '))
        {
            return Err(NarrationError::InvalidInput(format!(
                "invalid ElevenLabs voice identifier '{}'",
                req.voice
            )));
        }
        let url = format!(
            "{}/text-to-speech/{}/with-timestamps?output_format=pcm_24000",
            self.base_url, req.voice
        );
        let body = ElevenLabsRequest {
            text: &req.text,
            model_id: &self.model_id,
        };
        let mut response = crate::http_agent()
            .post(&url)
            .header("xi-api-key", &api_key)
            .header("Content-Type", "application/json")
            .send_json(&body)
            .map_err(|err| {
                NarrationError::Http(format!("ElevenLabs synthesis request failed: {err}"))
            })?;

        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }

        let payload: ElevenLabsResponse = response.body_mut().read_json().map_err(|err| {
            NarrationError::Http(format!("invalid ElevenLabs response JSON: {err}"))
        })?;

        parse_elevenlabs_payload(payload, req.ffmpeg_bin.as_deref())
    }
}

/// Decode an ElevenLabs `with-timestamps` JSON payload into 24 kHz mono PCM + word timestamps.
pub(crate) fn parse_elevenlabs_payload(
    payload: ElevenLabsResponse,
    ffmpeg_bin: Option<&std::path::Path>,
) -> Result<SynthesizedTake> {
    let audio_bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.audio_base64.trim())
        .map_err(|err| {
            NarrationError::Provider(format!("invalid ElevenLabs base64 audio: {err}"))
        })?;
    let format_hint = if audio_bytes.starts_with(b"RIFF") {
        "wav"
    } else if audio_bytes.starts_with(b"ID3") || audio_bytes.starts_with(&[0xFF, 0xFB]) {
        "mp3"
    } else {
        "pcm_24000"
    };
    let pcm = normalize_audio_bytes(&audio_bytes, format_hint, ffmpeg_bin, None)?;
    let alignment = payload.alignment.or(payload.normalized_alignment);
    let words = alignment.map(|a| group_characters_into_words(&a)).transpose()?;
    Ok(SynthesizedTake { pcm, words })
}

/// Convert ElevenLabs character-level timestamp arrays into word-level `TimedWord` entries.
pub(crate) fn group_characters_into_words(
    alignment: &ElevenLabsAlignment,
) -> Result<Vec<TimedWord>> {
    let len = alignment.characters.len();
    if len != alignment.character_start_times_seconds.len()
        || len != alignment.character_end_times_seconds.len()
    {
        return Err(NarrationError::Provider(
            "ElevenLabs alignment arrays have mismatched lengths".into(),
        ));
    }

    let mut words = Vec::new();
    let mut current_word = String::new();
    let mut current_start: Option<f64> = None;
    let mut current_end: f64 = 0.0;

    for i in 0..len {
        let ch = &alignment.characters[i];
        let start = alignment.character_start_times_seconds[i];
        let end = alignment.character_end_times_seconds[i];
        if ch.chars().all(char::is_whitespace) {
            if let Some(word_start) = current_start.take() {
                words.push(TimedWord {
                    word: std::mem::take(&mut current_word),
                    start: word_start,
                    end: current_end.max(word_start),
                    confidence: None,
                });
            }
        } else {
            if current_start.is_none() {
                current_start = Some(start);
            }
            current_word.push_str(ch);
            current_end = end.max(current_end);
        }
    }

    if let Some(word_start) = current_start {
        words.push(TimedWord {
            word: current_word,
            start: word_start,
            end: current_end.max(word_start),
            confidence: None,
        });
    }

    Ok(words)
}
