//! Pluggable native Rust TTS providers.

pub mod command;
pub mod edge;
pub mod elevenlabs;
pub mod openai_compat;
pub mod sherpa_tts;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::config::ProviderConfig;
use crate::error::Result;
use crate::timeline::TimedWord;

/// Capabilities advertised by a TTS provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderCapabilities {
    /// Whether `synthesize` returns native word-level timestamps (`Some(words)`).
    pub native_word_timestamps: bool,
    /// Whether the provider applies the signed `rate` parameter directly.
    pub supports_rate: bool,
    /// Whether synthesis requires network connectivity.
    pub requires_network: bool,
}

/// A voice descriptor returned by `TtsProvider::list_voices`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
}

/// Parameters for synthesizing a single sentence/paragraph take.
#[derive(Debug, Clone)]
pub struct SynthesisRequest {
    pub text: String,
    pub voice: String,
    pub rate: String,
    /// Optional explicit path to an FFmpeg executable (for compressed audio decoding or tempo).
    pub ffmpeg_bin: Option<PathBuf>,
    /// Optional working directory (used by external command providers).
    pub working_dir: Option<PathBuf>,
}

/// Raw synthesis output from a provider.
///
/// Audio is always normalized to 24 kHz mono 16-bit PCM.
/// When `words` is `None`, the pipeline runs the configured `SpeechAligner`.
#[derive(Debug, Clone)]
pub struct SynthesizedTake {
    pub pcm: Vec<i16>,
    pub words: Option<Vec<TimedWord>>,
}

/// Trait implemented by all TTS providers.
pub trait TtsProvider: Send + Sync {
    /// Stable provider identifier included in take cache keys.
    fn id(&self) -> &str;

    /// Optional provider revision string included in take cache keys.
    fn revision(&self) -> &str {
        ""
    }

    /// Advertise provider capabilities.
    fn capabilities(&self) -> ProviderCapabilities;

    /// List available voices from this provider.
    fn list_voices(&self) -> Result<Vec<VoiceInfo>>;

    /// Synthesize a single text take, honoring cooperative cancellation.
    fn synthesize(&self, req: &SynthesisRequest, cancel: &AtomicBool) -> Result<SynthesizedTake>;
}

/// Construct a boxed `TtsProvider` from a `ProviderConfig`.
pub fn build_provider(config: &ProviderConfig) -> Result<Box<dyn TtsProvider>> {
    match config {
        ProviderConfig::Edge { .. } => Ok(Box::new(edge::EdgeTtsProvider::new())),
        ProviderConfig::OpenAiCompat {
            base_url,
            api_key,
            model,
            response_format,
            ..
        } => Ok(Box::new(openai_compat::OpenAiCompatProvider::new(
            base_url.clone(),
            api_key.clone(),
            model.clone(),
            response_format.clone(),
        ))),
        ProviderConfig::ElevenLabs {
            api_key,
            model_id,
            base_url,
            ..
        } => Ok(Box::new(elevenlabs::ElevenLabsProvider::new(
            api_key.clone(),
            model_id.clone(),
            base_url.clone(),
        ))),
        ProviderConfig::LocalOnnx {
            model_dir,
            tokens,
            speaker_id,
            threads,
        } => Ok(Box::new(sherpa_tts::SherpaTtsProvider::new(
            model_dir.clone(),
            tokens.clone(),
            *speaker_id,
            *threads,
        ))),
        ProviderConfig::Command {
            executable,
            args,
            revision,
            working_dir,
        } => Ok(Box::new(command::CommandTtsProvider::new(
            executable.clone(),
            args.clone(),
            revision.clone(),
            working_dir.clone(),
        )?)),
    }
}
