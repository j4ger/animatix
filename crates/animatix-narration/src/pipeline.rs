//! Unified native narration pipeline shared by `animatix-cli` and `animatix-gui`.
//!
//! Coordinates synthesis, optional speech alignment, content-addressed take caching,
//! audition bundles, single-sentence retakes, and GUI paragraph take preparation/adoption
//! with cooperative `Arc<AtomicBool>` cancellation and progress callbacks.

mod audition;
mod chapter;
mod types;
mod workbench;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::aligner::{SpeechAligner, build_aligner};
use crate::cache::{TakeCacheKey, VerifiedTake};
use crate::config::NarrationConfig;
use crate::error::{NarrationError, Result};
use crate::pcm::{format_signed_rate, resample_24k_to_16k_f32};
use crate::provider::{SynthesisRequest, TtsProvider, VoiceInfo, build_provider};
use crate::timeline::{Lexicon, SentenceSpec, TimedWord, validate_words};

pub use chapter::assemble_sentences;
pub use types::{
    AdoptedChapter, AuditionEntry, AuditionManifest, AuditionResult, BuildChapterResult,
    CandidateReceipt, ChapterBaseline, ParagraphTakeSource, PreparedCandidate, ProgressCallback,
    ProgressEvent, RetakeResult, RevisionStateFile,
};

/// Unified native Rust narration pipeline.
pub struct NarrationPipeline {
    provider: Box<dyn TtsProvider>,
    aligner: Option<Box<dyn SpeechAligner>>,
    lexicon: Lexicon,
    ffmpeg_bin: Option<PathBuf>,
    working_dir: Option<PathBuf>,
}

impl NarrationPipeline {
    /// Construct a pipeline directly from trait objects.
    pub fn new(
        provider: Box<dyn TtsProvider>,
        aligner: Option<Box<dyn SpeechAligner>>,
        lexicon: Lexicon,
        ffmpeg_bin: Option<PathBuf>,
    ) -> Self {
        Self {
            provider,
            aligner,
            lexicon,
            ffmpeg_bin,
            working_dir: None,
        }
    }

    /// Construct a pipeline from a `NarrationConfig`.
    pub fn from_config(config: &NarrationConfig, ffmpeg_bin: Option<PathBuf>) -> Result<Self> {
        let provider = build_provider(&config.provider)?;
        let aligner = build_aligner(&config.aligner)?;
        let lexicon = match config.aligner.lexicon_path() {
            Some(path) if path.is_file() => Lexicon::load(path)?,
            Some(path) => {
                return Err(NarrationError::InvalidInput(format!(
                    "lexicon file not found: {}",
                    path.display()
                )));
            },
            None => Lexicon::default(),
        };
        Ok(Self {
            provider,
            aligner,
            lexicon,
            ffmpeg_bin,
            working_dir: None,
        })
    }

    /// Set the working directory passed to command-based providers.
    pub fn with_working_dir(mut self, dir: PathBuf) -> Self {
        self.working_dir = Some(dir);
        self
    }

    /// Access the configured TTS provider.
    pub fn provider(&self) -> &dyn TtsProvider {
        self.provider.as_ref()
    }

    /// Access the optional configured speech aligner.
    pub fn aligner(&self) -> Option<&dyn SpeechAligner> {
        self.aligner.as_deref()
    }

    /// List voices supported by the active provider.
    pub fn list_voices(&self) -> Result<Vec<VoiceInfo>> {
        self.provider.list_voices()
    }

    /// Verify that the pipeline can produce word timestamps for newly synthesized audio.
    pub fn ensure_alignment_ready(&self) -> Result<()> {
        if !self.provider.capabilities().native_word_timestamps && self.aligner.is_none() {
            return Err(NarrationError::AlignmentRequired);
        }
        Ok(())
    }

    /// Align 24 kHz mono PCM audio to `script_text` using the configured `SpeechAligner`.
    pub fn align_audio(
        &self,
        pcm_24k: &[i16],
        script_text: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<TimedWord>> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        let aligner = self.aligner.as_deref().ok_or(NarrationError::AlignmentRequired)?;
        let pcm_16k = resample_24k_to_16k_f32(pcm_24k)?;
        let raw_words = aligner.align(&pcm_16k, script_text, &self.lexicon, cancel)?;
        validate_words(&raw_words, pcm_24k.len())
    }

    /// Compute the cache key `input_id` for a sentence under the current provider.
    pub fn sentence_input_id(&self, sentence: &SentenceSpec) -> Result<String> {
        let normalized_rate = format_signed_rate(&sentence.rate)?;
        TakeCacheKey {
            text: &sentence.text,
            provider_id: self.provider.id(),
            voice: &sentence.voice,
            rate: &normalized_rate,
            revision: self.provider.revision(),
        }
        .input_id()
    }

    /// Synthesize (and align if needed) a single sentence into a `VerifiedTake`.
    pub fn synthesize_sentence(
        &self,
        sentence: &SentenceSpec,
        cancel: &AtomicBool,
        progress: Option<&ProgressCallback>,
    ) -> Result<VerifiedTake> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        self.ensure_alignment_ready()?;
        let rate = format_signed_rate(&sentence.rate)?;
        let req = SynthesisRequest {
            text: sentence.text.clone(),
            voice: sentence.voice.clone(),
            rate,
            ffmpeg_bin: self.ffmpeg_bin.clone(),
            working_dir: self.working_dir.clone(),
        };
        let synthesized = self.provider.synthesize(&req, cancel)?;
        let raw_words = match synthesized.words {
            Some(words) => words,
            None => {
                if let Some(cb) = progress {
                    cb(ProgressEvent::Aligning {
                        sentence_id: sentence.id.clone(),
                    });
                }
                self.align_audio(&synthesized.pcm, &sentence.text, cancel)?
            },
        };
        let words = validate_words(&raw_words, synthesized.pcm.len())?;
        let input_id = self.sentence_input_id(sentence)?;
        Ok(VerifiedTake {
            input_id,
            pcm: synthesized.pcm,
            words,
        })
    }
}
