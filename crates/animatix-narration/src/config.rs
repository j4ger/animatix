//! Serializable narration provider and aligner configuration.
//!
//! Configuration is stored under `[narration]` in `animatix.toml` (cascading from
//! the user's global Animatix config directory to the nearest project `animatix.toml`),
//! never inside `.amx` or `.amxn` project files. API keys should be stored as
//! `env:VAR_NAME` references so secrets are never written to project files.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{NarrationError, Result};

/// Default Edge TTS voice matching the legacy workflow.
pub const DEFAULT_EDGE_VOICE: &str = "en-US-AndrewMultilingualNeural";
/// Default OpenAI-compatible API base URL.
pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
/// Default ElevenLabs API base URL.
pub const DEFAULT_ELEVENLABS_BASE_URL: &str = "https://api.elevenlabs.io/v1";

/// Top-level narration configuration stored under `[narration]` in `animatix.toml`.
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

/// Return the global path for `animatix.toml` in the user's Animatix config directory.
pub fn default_config_path() -> Option<PathBuf> {
    Some(animatix_core::paths::global_config_path())
}

const TOP_LEVEL_NARRATION_KEYS: &[&str] = &["default_voice", "default_rate", "provider", "aligner"];

fn extract_narration_table(text: &str) -> Result<Option<toml::Table>> {
    let root: toml::Table = toml::from_str(text)?;
    if let Some(section) = root.get("narration") {
        let table = section.as_table().cloned().ok_or_else(|| {
            NarrationError::InvalidInput("[narration] section in config must be a table".into())
        })?;
        return Ok(Some(table));
    }
    if TOP_LEVEL_NARRATION_KEYS.iter().any(|key| root.contains_key(*key)) {
        return Ok(Some(root));
    }
    Ok(None)
}

fn resolve_relative_str_path(base_dir: &Path, table: &mut toml::Table, key: &str) {
    let Some(toml::Value::String(raw)) = table.get_mut(key) else {
        return;
    };
    if raw.is_empty() {
        return;
    }
    let path = Path::new(raw.as_str());
    if path.is_relative() {
        *raw = base_dir.join(path).to_string_lossy().into_owned();
    }
}

fn resolve_narration_table_paths(
    table: &mut toml::Table,
    config_path: &Path,
    inherited_aligner_kind: Option<&str>,
) {
    let Some(base_dir) = config_path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return;
    };
    if let Some(toml::Value::Table(provider)) = table.get_mut("provider") {
        for key in ["model_dir", "tokens", "working_dir"] {
            resolve_relative_str_path(base_dir, provider, key);
        }
    }
    if let Some(toml::Value::Table(aligner)) = table.get_mut("aligner") {
        let aligner_kind =
            aligner.get("kind").and_then(toml::Value::as_str).or(inherited_aligner_kind);
        if aligner_kind == Some("local-onnx") {
            for key in ["model", "tokens"] {
                resolve_relative_str_path(base_dir, aligner, key);
            }
        }
        resolve_relative_str_path(base_dir, aligner, "lexicon");
    }
}

fn overlay_narration_table(base: &mut toml::Table, overlay: toml::Table) {
    for (key, value) in overlay {
        if matches!(key.as_str(), "provider" | "aligner")
            && let (Some(toml::Value::Table(existing)), toml::Value::Table(incoming)) =
                (base.get_mut(&key), &value)
        {
            let existing_kind = existing.get("kind").and_then(toml::Value::as_str);
            let incoming_kind = incoming.get("kind").and_then(toml::Value::as_str);
            let compatible = incoming_kind.is_none() || existing_kind == incoming_kind;
            if compatible {
                for (sub_key, sub_val) in incoming {
                    existing.insert(sub_key.clone(), sub_val.clone());
                }
                continue;
            }
        }
        base.insert(key, value);
    }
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

    /// Load configuration from an explicit TOML file path (`[narration]` table or standalone keys).
    pub fn load_from(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)?;
        let Some(mut table) = extract_narration_table(&text)? else {
            return Ok(Self::default());
        };
        resolve_narration_table_paths(&mut table, path, None);
        let config: Self = toml::Value::Table(table).try_into()?;
        Ok(config)
    }

    /// Load narration configuration cascading from global `animatix.toml` to the nearest
    /// project `animatix.toml` (or from `explicit` alone when provided).
    pub fn load_cascading(anchor: Option<&Path>, explicit: Option<&Path>) -> Result<Self> {
        let chain = animatix_core::paths::discover_config_chain(anchor, explicit);
        Self::load_from_chain(&chain)
    }

    fn load_from_chain(chain: &[PathBuf]) -> Result<Self> {
        if chain.is_empty() {
            return Ok(Self::default());
        }
        let mut merged = toml::Table::new();
        for path in chain {
            let text = std::fs::read_to_string(path)?;
            if let Some(mut table) = extract_narration_table(&text)? {
                let inherited_aligner_kind = merged
                    .get("aligner")
                    .and_then(toml::Value::as_table)
                    .and_then(|aligner| aligner.get("kind"))
                    .and_then(toml::Value::as_str);
                resolve_narration_table_paths(&mut table, path, inherited_aligner_kind);
                overlay_narration_table(&mut merged, table);
            }
        }
        if merged.is_empty() {
            return Ok(Self::default());
        }
        let config: Self = toml::Value::Table(merged).try_into()?;
        Ok(config)
    }

    /// Save configuration to `default_config_path()`, preserving other sections in `animatix.toml`.
    pub fn save_default(&self) -> Result<PathBuf> {
        let path = default_config_path().ok_or_else(|| {
            NarrationError::InvalidInput("could not determine user config directory".into())
        })?;
        self.save_to(&path)?;
        Ok(path)
    }

    /// Save configuration under `[narration]` in `path`, preserving existing top-level sections.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let mut root = if path.is_file() {
            let existing = std::fs::read_to_string(path)?;
            toml::from_str::<toml::Table>(&existing)?
        } else {
            toml::Table::new()
        };
        let value = toml::Value::try_from(self)?;
        root.insert("narration".into(), value);
        let encoded = toml::to_string_pretty(&root)?;
        std::fs::write(path, encoded)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cascading_local_onnx_aligner_resolves_relative_paths_when_kind_is_inherited() {
        let dir = tempfile::tempdir().unwrap();
        let global_dir = dir.path().join("global");
        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&global_dir).unwrap();
        std::fs::create_dir_all(&project_dir).unwrap();

        let global_cfg = global_dir.join("animatix.toml");
        std::fs::write(
            &global_cfg,
            r#"
[narration.aligner]
kind = "local-onnx"
model = "base/model.onnx"
tokens = "base/tokens.txt"
"#,
        )
        .unwrap();

        let project_cfg = project_dir.join("animatix.toml");
        std::fs::write(
            &project_cfg,
            r#"
[narration.aligner]
model = "custom/model.onnx"
"#,
        )
        .unwrap();

        let loaded = NarrationConfig::load_from_chain(&[global_cfg, project_cfg]).unwrap();
        match loaded.aligner {
            AlignerConfig::LocalOnnx { model, tokens, .. } => {
                assert_eq!(model, project_dir.join("custom/model.onnx"));
                assert_eq!(tokens, global_dir.join("base/tokens.txt"));
            },
            other => panic!("expected LocalOnnx aligner, got {other:?}"),
        }
    }

    #[test]
    fn cascading_whisper_api_aligner_keeps_model_id_literal_when_kind_is_inherited() {
        let dir = tempfile::tempdir().unwrap();
        let global_dir = dir.path().join("global");
        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&global_dir).unwrap();
        std::fs::create_dir_all(&project_dir).unwrap();

        let global_cfg = global_dir.join("animatix.toml");
        std::fs::write(
            &global_cfg,
            r#"
[narration.aligner]
kind = "whisper-api"
model = "whisper-1"
"#,
        )
        .unwrap();

        let project_cfg = project_dir.join("animatix.toml");
        std::fs::write(
            &project_cfg,
            r#"
[narration.aligner]
model = "whisper-large-v3"
"#,
        )
        .unwrap();

        let loaded = NarrationConfig::load_from_chain(&[global_cfg, project_cfg]).unwrap();
        match loaded.aligner {
            AlignerConfig::WhisperApi { model, .. } => {
                assert_eq!(model, "whisper-large-v3");
            },
            other => panic!("expected WhisperApi aligner, got {other:?}"),
        }
    }
}
