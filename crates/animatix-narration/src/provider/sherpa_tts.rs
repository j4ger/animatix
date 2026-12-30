//! Optional local offline ONNX TTS provider gated behind `--features local-onnx`.
//!
//! Default workspace builds compile cleanly without downloading ONNX archives.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::{NarrationError, Result};
use crate::provider::{
    ProviderCapabilities, SynthesisRequest, SynthesizedTake, TtsProvider, VoiceInfo,
};

/// Local offline ONNX TTS provider (`sherpa-onnx` when `local-onnx` feature is enabled).
#[derive(Debug, Clone)]
pub struct SherpaTtsProvider {
    model_dir: PathBuf,
    tokens: Option<PathBuf>,
    speaker_id: Option<i32>,
    threads: usize,
    provider_id: String,
}

impl SherpaTtsProvider {
    pub fn new(
        model_dir: PathBuf,
        tokens: Option<PathBuf>,
        speaker_id: Option<i32>,
        threads: usize,
    ) -> Self {
        let provider_id = format!("local-onnx:{}", model_dir.display());
        Self {
            model_dir,
            tokens,
            speaker_id,
            threads: threads.max(1),
            provider_id,
        }
    }

    pub fn model_dir(&self) -> &PathBuf {
        &self.model_dir
    }

    pub fn tokens(&self) -> Option<&PathBuf> {
        self.tokens.as_ref()
    }

    pub fn speaker_id(&self) -> Option<i32> {
        self.speaker_id
    }

    pub fn threads(&self) -> usize {
        self.threads
    }
}

impl TtsProvider for SherpaTtsProvider {
    fn id(&self) -> &str {
        &self.provider_id
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            native_word_timestamps: false,
            supports_rate: true,
            requires_network: false,
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>> {
        Ok(vec![VoiceInfo {
            id: self.speaker_id.unwrap_or(0).to_string(),
            name: format!("Speaker {}", self.speaker_id.unwrap_or(0)),
            locale: None,
            gender: None,
        }])
    }

    #[cfg(not(feature = "local-onnx"))]
    fn synthesize(&self, _req: &SynthesisRequest, cancel: &AtomicBool) -> Result<SynthesizedTake> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        Err(NarrationError::Provider(
            "local ONNX TTS is not enabled in this build; rebuild with `--features local-onnx` or use Edge TTS, OpenAI-compatible HTTP, ElevenLabs, or Custom Command".into(),
        ))
    }

    #[cfg(feature = "local-onnx")]
    fn synthesize(&self, req: &SynthesisRequest, cancel: &AtomicBool) -> Result<SynthesizedTake> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        let model_onnx = self.model_dir.join("model.onnx");
        let tokens_path = self.tokens.clone().unwrap_or_else(|| self.model_dir.join("tokens.txt"));
        if !model_onnx.is_file() || !tokens_path.is_file() {
            return Err(NarrationError::Provider(format!(
                "local ONNX TTS expects '{}' and '{}'",
                model_onnx.display(),
                tokens_path.display()
            )));
        }
        let speed = crate::pcm::rate_to_speed_multiplier(&req.rate)? as f32;
        let speaker_id = req.voice.trim().parse::<i32>().ok().or(self.speaker_id).unwrap_or(0);

        let mut config = sherpa_onnx::OfflineTtsConfig::default();
        config.model.vits.model = Some(model_onnx.to_string_lossy().into_owned());
        config.model.vits.tokens = Some(tokens_path.to_string_lossy().into_owned());
        config.model.num_threads = self.threads as i32;
        let tts = sherpa_onnx::OfflineTts::create(&config).ok_or_else(|| {
            NarrationError::Provider("failed to initialize sherpa-onnx OfflineTts".into())
        })?;
        let audio = tts.generate(&req.text, speaker_id, speed).ok_or_else(|| {
            NarrationError::Provider("sherpa-onnx OfflineTts returned no audio".into())
        })?;
        let sample_rate =
            u32::try_from(audio.sample_rate()).ok().filter(|&r| r > 0).ok_or_else(|| {
                NarrationError::Provider(format!(
                    "sherpa-onnx OfflineTts returned invalid sample rate {}",
                    audio.sample_rate()
                ))
            })?;
        let resampled =
            crate::pcm::resample_f32(audio.samples(), sample_rate, crate::pcm::SAMPLE_RATE)?;
        if resampled.is_empty() {
            return Err(NarrationError::Provider(
                "sherpa-onnx OfflineTts produced empty audio".into(),
            ));
        }
        let pcm = crate::pcm::f32_to_i16(&resampled);
        Ok(SynthesizedTake { pcm, words: None })
    }
}
