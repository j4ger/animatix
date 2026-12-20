//! Serializable narration provider and aligner configuration.
//!
//! Configuration is persisted in the user's Animatix config directory (`narration.toml`),
//! never inside `.amx` or `.amxn` project files. API keys should be stored as `env:VAR_NAME`
//! references so secrets are never written to project files.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{NarrationError, Result};

/// Default Edge TTS voice matching the legacy workflow.
pub const DEFAULT_EDGE_VOICE: &str = "en-US-AndrewMultilingualNeural";
/// Default OpenAI-compatible API base URL.
pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
/// Default ElevenLabs API base URL.
pub const DEFAULT_ELEVENLABS_BASE_URL: &str = "https://api.elevenlabs.io/v1";

/// Top-level user narration configuration stored in `narration.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NarrationConfig {
    /// Active TTS provider configuration.
    #[serde(default)]
    pub provider: ProviderConfig,
    /// Active speech aligner configuration (used for recordings and providers without native timestamps).
    #[serde(default)]
    pub aligner: AlignerConfig,
    /// Optional default voice override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_voice: Option<String>,
    /// Default signed speaking rate (e.g. `"+0%"`, `"-12%"`).
    #[serde(default = "default_rate")]
    pub default_rate: String,
}

fn default_rate() -> String {
    "+0%".into()
}

fn default_threads() -> usize {
    4
}

fn default_openai_base_url() -> String {
    DEFAULT_OPENAI_BASE_URL.into()
}

fn default_openai_api_key() -> String {
    "env:OPENAI_API_KEY".into()
}

/// Default OpenAI text-to-speech model identifier.
pub const DEFAULT_OPENAI_TTS_MODEL: &str = "gpt-4o-mini-tts";

/// Default OpenAI Whisper alignment model identifier.
pub const DEFAULT_WHISPER_MODEL: &str = "whisper-1";

/// Default ElevenLabs text-to-speech model identifier.
pub const DEFAULT_ELEVENLABS_MODEL: &str = "eleven_multilingual_v2";

fn default_openai_tts_model() -> String {
    DEFAULT_OPENAI_TTS_MODEL.into()
}

fn default_whisper_model() -> String {
    DEFAULT_WHISPER_MODEL.into()
}

fn default_elevenlabs_api_key() -> String {
    "env:ELEVENLABS_API_KEY".into()
}

fn default_elevenlabs_model() -> String {
    DEFAULT_ELEVENLABS_MODEL.into()
}

fn default_asr_language() -> String {
    "auto".into()
}

impl Default for NarrationConfig {
    fn default() -> Self {
        Self {
            provider: ProviderConfig::default(),
            aligner: AlignerConfig::default(),
            default_voice: None,
            default_rate: default_rate(),
        }
    }
}

/// TTS provider configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ProviderConfig {
    /// Built-in Microsoft Edge Read Aloud WebSocket TTS (native word timestamps).
    Edge {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voice: Option<String>,
    },
    /// OpenAI-compatible `/v1/audio/speech` HTTP endpoint
    /// (OpenAI, DashScope, local `kokoro-fastapi`, local `Qwen3-TTS` / `CosyVoice` HTTP servers).
    OpenAiCompat {
        #[serde(default = "default_openai_base_url")]
        base_url: String,
        #[serde(default = "default_openai_api_key")]
        api_key: String,
        #[serde(default = "default_openai_tts_model")]
        model: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voice: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        response_format: Option<String>,
    },
    /// ElevenLabs `/v1/text-to-speech/{voice_id}/with-timestamps` HTTP endpoint (native word timestamps).
    ElevenLabs {
        #[serde(default = "default_elevenlabs_api_key")]
        api_key: String,
        #[serde(default = "default_elevenlabs_model")]
        model_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voice_id: Option<String>,
    },
    /// Local offline ONNX TTS (requires the `local-onnx` Cargo feature).
    LocalOnnx {
        model_dir: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tokens: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speaker_id: Option<i32>,
        #[serde(default = "default_threads")]
        threads: usize,
    },
    /// External executable following the stdin JSON `{text, voice, rate, audio, words}` protocol.
    Command {
        executable: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        revision: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        working_dir: Option<PathBuf>,
    },
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self::Edge { voice: None }
    }
}

impl ProviderConfig {
    /// Returns whether this provider natively produces word-level timestamps.
    pub fn has_native_timestamps(&self) -> bool {
        matches!(self, Self::Edge { .. } | Self::ElevenLabs { .. } | Self::Command { .. })
    }

    /// Suggested default voice identifier for this provider kind.
    pub fn default_voice_hint(&self) -> &str {
        match self {
            Self::Edge { voice } => voice.as_deref().unwrap_or(DEFAULT_EDGE_VOICE),
            Self::OpenAiCompat { voice, .. } => voice.as_deref().unwrap_or("alloy"),
            Self::ElevenLabs { voice_id, .. } => {
                voice_id.as_deref().unwrap_or("21m00Tcm4TlvDq8ikWAM")
            },
            Self::LocalOnnx { .. } => "0",
            Self::Command { .. } => "",
        }
    }
}

/// Speech aligner configuration for recordings and providers without native word timestamps.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum AlignerConfig {
    /// No aligner configured (imported audio requires a `.speech.json` sidecar).
    #[default]
    None,
    /// OpenAI-compatible `/v1/audio/transcriptions` (`timestamp_granularities[]=word`).
    WhisperApi {
        #[serde(default = "default_openai_base_url")]
        base_url: String,
        #[serde(default = "default_openai_api_key")]
        api_key: String,
        #[serde(default = "default_whisper_model")]
        model: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
    },
    /// Local SenseVoice / Paraformer ONNX aligner (requires the `local-onnx` Cargo feature).
    LocalOnnx {
        model: PathBuf,
        tokens: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lexicon: Option<PathBuf>,
        #[serde(default = "default_asr_language")]
        language: String,
        #[serde(default = "default_threads")]
        threads: usize,
    },
    /// External command aligner receiving stdin JSON `{audio, text, words, lexicon}`.
    Command {
        executable: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lexicon: Option<PathBuf>,
    },
}

impl AlignerConfig {
    /// Returns whether an aligner is configured.
    pub fn is_configured(&self) -> bool {
        !matches!(self, Self::None)
    }

    /// Optional lexicon path configured on the aligner.
    pub fn lexicon_path(&self) -> Option<&PathBuf> {
        match self {
            Self::LocalOnnx { lexicon, .. } | Self::Command { lexicon, .. } => lexicon.as_ref(),
            Self::None | Self::WhisperApi { .. } => None,
        }
    }
}

/// Resolve an API key specification.
///
/// Values starting with `env:` read the named environment variable.
/// Empty strings return `Ok(None)` (useful for local servers that do not require auth).
/// Literal non-empty values are returned as runtime secrets.
pub fn resolve_secret(spec: &str) -> Result<Option<String>> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if let Some(var_name) = trimmed.strip_prefix("env:") {
        let var_name = var_name.trim();
        if var_name.is_empty() {
            return Err(NarrationError::InvalidInput(
                "API key reference 'env:' must specify an environment variable name".into(),
            ));
        }
        let value = std::env::var(var_name).map_err(|_| {
            NarrationError::InvalidInput(format!("environment variable '{var_name}' is not set"))
        })?;
        let value = value.trim().to_owned();
        if value.is_empty() {
            return Err(NarrationError::InvalidInput(format!(
                "environment variable '{var_name}' is empty"
            )));
        }
        return Ok(Some(value));
    }
    Ok(Some(trimmed.to_owned()))
}

/// Return the default path for `narration.toml` in the user's Animatix config directory.
pub fn default_config_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("dev", "animatix", "animatix")
        .map(|dirs| dirs.config_dir().join("narration.toml"))
}

impl NarrationConfig {
    /// Return the configured default voice, preferring the active provider's
    /// explicit voice setting and falling back to top-level `default_voice`.
    pub fn effective_default_voice(&self) -> Option<&str> {
        let provider_voice = match &self.provider {
            ProviderConfig::Edge { voice } | ProviderConfig::OpenAiCompat { voice, .. } => {
                voice.as_deref()
            },
            ProviderConfig::ElevenLabs { voice_id, .. } => voice_id.as_deref(),
            ProviderConfig::LocalOnnx { .. } | ProviderConfig::Command { .. } => None,
        };
        provider_voice
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .or_else(|| self.default_voice.as_deref().map(str::trim).filter(|v| !v.is_empty()))
    }

    /// Load configuration from `default_config_path()`, returning `Default` if absent.
    pub fn load_default() -> Result<Self> {
        let Some(path) = default_config_path() else {
            return Ok(Self::default());
        };
        if !path.is_file() {
            return Ok(Self::default());
        }
        Self::load_from(&path)
    }

    /// Load configuration from an explicit TOML file path.
    pub fn load_from(path: &std::path::Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)?;
        let config: Self = toml::from_str(&text)?;
        Ok(config)
    }

    /// Save configuration to `default_config_path()`.
    pub fn save_default(&self) -> Result<PathBuf> {
        let path = default_config_path().ok_or_else(|| {
            NarrationError::InvalidInput("could not determine user config directory".into())
        })?;
        self.save_to(&path)?;
        Ok(path)
    }

    /// Save configuration to an explicit TOML file path.
    pub fn save_to(&self, path: &std::path::Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let encoded = toml::to_string_pretty(self)?;
        std::fs::write(path, encoded)?;
        Ok(())
    }
}
