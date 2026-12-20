//! Pluggable speech aligners for recordings and TTS providers without native timestamps.

pub mod command;
pub mod sherpa_asr;
pub mod whisper_api;

use std::sync::atomic::AtomicBool;

use crate::config::AlignerConfig;
use crate::error::Result;
use crate::timeline::{Lexicon, TimedWord};

/// Trait implemented by speech aligners that map 16 kHz mono float PCM + script text
/// into word-level timestamps.
pub trait SpeechAligner: Send + Sync {
    /// Stable aligner identifier.
    fn id(&self) -> &str;

    /// Align 16 kHz mono `f32` PCM audio against `script_text` and `lexicon`.
    fn align(
        &self,
        pcm_16k: &[f32],
        script_text: &str,
        lexicon: &Lexicon,
        cancel: &AtomicBool,
    ) -> Result<Vec<TimedWord>>;
}

/// Construct an optional boxed `SpeechAligner` from an `AlignerConfig`.
pub fn build_aligner(config: &AlignerConfig) -> Result<Option<Box<dyn SpeechAligner>>> {
    match config {
        AlignerConfig::None => Ok(None),
        AlignerConfig::WhisperApi {
            base_url,
            api_key,
            model,
            language,
        } => Ok(Some(Box::new(whisper_api::WhisperApiAligner::new(
            base_url.clone(),
            api_key.clone(),
            model.clone(),
            language.clone(),
        )))),
        AlignerConfig::LocalOnnx {
            model,
            tokens,
            language,
            threads,
            ..
        } => Ok(Some(Box::new(sherpa_asr::SherpaAsrAligner::new(
            model.clone(),
            tokens.clone(),
            language.clone(),
            *threads,
        )))),
        AlignerConfig::Command {
            executable,
            args,
            lexicon,
        } => Ok(Some(Box::new(
            command::CommandAligner::new(executable.clone(), args.clone())?
                .with_lexicon_path(lexicon.clone()),
        ))),
    }
}
