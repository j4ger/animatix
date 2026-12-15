//! Optional local SenseVoice / Paraformer ONNX aligner gated behind `--features local-onnx`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::aligner::SpeechAligner;
use crate::error::{NarrationError, Result};
use crate::timeline::{Lexicon, TimedWord};

/// Local offline ONNX speech aligner (`sherpa-onnx` when `local-onnx` feature is enabled).
#[derive(Debug, Clone)]
pub struct SherpaAsrAligner {
    model: PathBuf,
    tokens: PathBuf,
    language: String,
    threads: usize,
    aligner_id: String,
}

impl SherpaAsrAligner {
    pub fn new(model: PathBuf, tokens: PathBuf, language: String, threads: usize) -> Self {
        let aligner_id = format!("sherpa-asr:{}", model.display());
        Self {
            model,
            tokens,
            language: if language.trim().is_empty() {
                "auto".into()
            } else {
                language
            },
            threads: threads.max(1),
            aligner_id,
        }
    }

    pub fn model(&self) -> &PathBuf {
        &self.model
    }

    pub fn tokens(&self) -> &PathBuf {
        &self.tokens
    }

    pub fn language(&self) -> &str {
        &self.language
    }

    pub fn threads(&self) -> usize {
        self.threads
    }
}

impl SpeechAligner for SherpaAsrAligner {
    fn id(&self) -> &str {
        &self.aligner_id
    }

    #[cfg(not(feature = "local-onnx"))]
    fn align(
        &self,
        _pcm_16k: &[f32],
        _script_text: &str,
        _lexicon: &Lexicon,
        cancel: &AtomicBool,
    ) -> Result<Vec<TimedWord>> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        Err(NarrationError::Aligner(
            "local ONNX speech alignment is not enabled in this build; rebuild with `--features local-onnx` or configure Whisper API / Custom Command alignment".into(),
        ))
    }

    #[cfg(feature = "local-onnx")]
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
        if !self.model.is_file() || !self.tokens.is_file() {
            return Err(NarrationError::Aligner(
                "local ONNX aligner requires existing model and tokens files".into(),
            ));
        }
        let mut config = sherpa_onnx::OfflineRecognizerConfig::default();
        config.model_config.sense_voice.model = Some(self.model.to_string_lossy().into_owned());
        config.model_config.sense_voice.language = Some(self.language.clone());
        config.model_config.sense_voice.use_inverse_text_normalization = false;
        config.model_config.tokens = Some(self.tokens.to_string_lossy().into_owned());
        config.model_config.num_threads = self.threads as i32;

        let recognizer = sherpa_onnx::OfflineRecognizer::create(&config).ok_or_else(|| {
            NarrationError::Aligner("failed to initialize sherpa-onnx OfflineRecognizer".into())
        })?;
        let stream = recognizer.create_stream();
        stream.accept_waveform(crate::pcm::ASR_SAMPLE_RATE as i32, pcm_16k);
        recognizer.decode(&stream);
        let result = stream.get_result().ok_or_else(|| {
            NarrationError::Aligner("sherpa-onnx recognizer returned no result".into())
        })?;
        let duration = pcm_16k.len() as f64 / f64::from(crate::pcm::ASR_SAMPLE_RATE);
        let timestamps: Vec<f64> = result.timestamps.into_iter().map(f64::from).collect();
        crate::timeline::match_tokens_to_words(
            script_text,
            &result.tokens,
            &timestamps,
            duration,
            lexicon,
        )
    }
}
