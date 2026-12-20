//! Pure-Rust HTTP provider for OpenAI-compatible `/v1/audio/speech` endpoints.
//!
//! Works with OpenAI TTS, Alibaba DashScope, local `kokoro-fastapi`, local
//! `Qwen3-TTS` / `CosyVoice` OpenAI-compatible HTTP servers, and any other
//! endpoint implementing `POST /v1/audio/speech`.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use crate::config::resolve_secret;
use crate::error::{NarrationError, Result};
use crate::pcm::{normalize_audio_bytes, rate_to_speed_multiplier};
use crate::provider::{
    ProviderCapabilities, SynthesisRequest, SynthesizedTake, TtsProvider, VoiceInfo,
};

/// OpenAI-compatible HTTP TTS provider.
#[derive(Debug, Clone)]
pub struct OpenAiCompatProvider {
    base_url: String,
    api_key_spec: String,
    model: String,
    response_format: String,
    provider_id: String,
}

impl OpenAiCompatProvider {
    pub fn new(
        base_url: String,
        api_key_spec: String,
        model: String,
        response_format: Option<String>,
    ) -> Self {
        let base_url = base_url.trim().trim_end_matches('/').to_owned();
        let response_format =
            response_format.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "wav".into());
        let provider_id = format!("openai-compat:{base_url}:{model}");
        Self {
            base_url,
            api_key_spec,
            model,
            response_format,
            provider_id,
        }
    }

    pub fn speech_url(&self) -> String {
        format!("{}/audio/speech", self.base_url)
    }

    pub fn voices_url(&self) -> String {
        format!("{}/audio/voices", self.base_url)
    }

    fn fetch_remote_voices(&self) -> Option<Vec<VoiceInfo>> {
        let mut request =
            crate::http_agent().get(&self.voices_url()).header("Accept", "application/json");
        if let Ok(Some(key)) = resolve_secret(&self.api_key_spec) {
            request = request.header("Authorization", &format!("Bearer {key}"));
        }
        let mut response = request.call().ok()?;
        let body: serde_json::Value = response.body_mut().read_json().ok()?;
        parse_openai_compat_voices(&body)
    }
}

pub(crate) fn parse_openai_compat_voices(body: &serde_json::Value) -> Option<Vec<VoiceInfo>> {
    let list = body.get("voices").and_then(|v| v.as_array()).or_else(|| body.as_array())?;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        if let Some(id) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            out.push(VoiceInfo {
                id: id.to_owned(),
                name: id.to_owned(),
                locale: None,
                gender: None,
            });
        } else if let Some(obj) = item.as_object() {
            let id = obj
                .get("id")
                .or_else(|| obj.get("voice_id"))
                .or_else(|| obj.get("name"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(id) = id {
                let name = obj
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(id);
                let locale = obj
                    .get("locale")
                    .or_else(|| obj.get("language"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let gender = obj
                    .get("gender")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                out.push(VoiceInfo {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    locale,
                    gender,
                });
            }
        }
    }
    Some(out)
}

#[derive(Serialize)]
struct OpenAiSpeechBody<'a> {
    model: &'a str,
    input: &'a str,
    voice: &'a str,
    response_format: &'a str,
    speed: f64,
}

impl TtsProvider for OpenAiCompatProvider {
    fn id(&self) -> &str {
        &self.provider_id
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            native_word_timestamps: false,
            supports_rate: true,
            requires_network: !self.base_url.contains("127.0.0.1")
                && !self.base_url.contains("localhost"),
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>> {
        // For custom/local OpenAI-compatible servers (e.g. kokoro-fastapi), probe GET /audio/voices first.
        if !self.base_url.contains("api.openai.com")
            && let Some(voices) = self.fetch_remote_voices()
            && !voices.is_empty()
        {
            return Ok(voices);
        }

        // Standard OpenAI voice presets; custom/local servers may accept additional voice names.
        let presets = [
            "alloy", "ash", "ballad", "coral", "echo", "fable", "nova", "onyx", "sage", "shimmer",
            "verse",
        ];
        Ok(presets
            .into_iter()
            .map(|id| VoiceInfo {
                id: id.into(),
                name: id.into(),
                locale: None,
                gender: None,
            })
            .collect())
    }

    fn synthesize(&self, req: &SynthesisRequest, cancel: &AtomicBool) -> Result<SynthesizedTake> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        let speed = rate_to_speed_multiplier(&req.rate)?.clamp(0.25, 4.0);
        let api_key = resolve_secret(&self.api_key_spec)?;
        let url = self.speech_url();

        let body = OpenAiSpeechBody {
            model: &self.model,
            input: &req.text,
            voice: &req.voice,
            response_format: &self.response_format,
            speed,
        };

        let mut request = crate::http_agent().post(&url).header("Content-Type", "application/json");
        if let Some(key) = api_key {
            request = request.header("Authorization", &format!("Bearer {key}"));
        }

        let mut response = request.send_json(&body).map_err(|err| {
            NarrationError::Http(format!("OpenAI-compatible TTS request to {url} failed: {err}"))
        })?;

        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }

        let audio_bytes = response.body_mut().read_to_vec().map_err(|err| {
            NarrationError::Http(format!("failed reading audio response from {url}: {err}"))
        })?;
        if audio_bytes.is_empty() {
            return Err(NarrationError::Provider(
                "OpenAI-compatible TTS returned an empty audio body".into(),
            ));
        }

        let pcm = normalize_audio_bytes(
            &audio_bytes,
            &self.response_format,
            req.ffmpeg_bin.as_deref(),
            None,
        )?;
        Ok(SynthesizedTake { pcm, words: None })
    }
}
