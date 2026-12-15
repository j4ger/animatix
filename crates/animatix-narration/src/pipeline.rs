//! Unified native narration pipeline shared by `animatix-cli` and `animatix-gui`.
//!
//! Coordinates synthesis, optional speech alignment, content-addressed take caching,
//! audition bundles, single-sentence retakes, and GUI paragraph take preparation/adoption
//! with cooperative `Arc<AtomicBool>` cancellation and progress callbacks.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::aligner::{SpeechAligner, build_aligner};
use crate::cache::{
    CACHE_VERSION, ChapterReceipt, TakeCache, TakeCacheKey, TakeRecord, VerifiedTake,
    canonical_json_bytes, publish_batch,
};
use crate::config::NarrationConfig;
use crate::error::{NarrationError, Result};
use crate::pcm::{
    SAMPLE_RATE, format_signed_rate, normalize_audio_file, pcm_digest, read_wav_pcm,
    resample_24k_to_16k_f32, sha256_hex, write_wav_clips, write_wav_pcm,
};
use crate::provider::{SynthesisRequest, TtsProvider, VoiceInfo, build_provider};
use crate::timeline::{
    ChapterState, ChapterTimeline, ChapterTranscript, Lexicon, MarkerDelta, Region, SentenceSpec,
    TimedWord, build_speech_segment, marker_report, normalized_text, parse_sidecar_words,
    resolve_marker, round6, validate_words,
};

/// Progress event emitted during multi-sentence builds or auditions.
#[derive(Debug, Clone)]
pub enum ProgressEvent {
    Synthesizing {
        index: usize,
        total: usize,
        sentence_id: String,
    },
    ReusingCached {
        index: usize,
        total: usize,
        sentence_id: String,
    },
    Aligning {
        sentence_id: String,
    },
    Assembling,
}

/// Callback type for observing pipeline progress.
pub type ProgressCallback = dyn Fn(ProgressEvent) + Send + Sync;

/// Result of `NarrationPipeline::build_chapter`.
#[derive(Debug, Clone)]
pub struct BuildChapterResult {
    pub wav: PathBuf,
    pub transcript_path: PathBuf,
    pub transcript: ChapterTranscript,
    pub synthesized: usize,
    pub reused: usize,
}

/// Result of `NarrationPipeline::retake`.
#[derive(Debug, Clone)]
pub struct RetakeResult {
    pub wav: PathBuf,
    pub transcript_path: PathBuf,
    pub sentence_id: String,
    pub synthesized: usize,
    pub reused: usize,
    pub audition_applied: bool,
    pub affected_markers: Vec<MarkerDelta>,
}

/// A single candidate entry in an audition bundle (`audition.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditionEntry {
    pub audio: String,
    pub voice: String,
    pub rate: String,
    pub comparison_start: f64,
    pub take: TakeRecord,
}

/// Serialized `audition.json` manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditionManifest {
    pub sentence: String,
    pub text: String,
    pub candidates: Vec<AuditionEntry>,
}

/// Result of `NarrationPipeline::audition`.
#[derive(Debug, Clone)]
pub struct AuditionResult {
    pub output_dir: PathBuf,
    pub comparison_wav: PathBuf,
    pub entries: Vec<AuditionEntry>,
}

/// Source for preparing a single paragraph take in the workbench.
#[derive(Debug, Clone)]
pub enum ParagraphTakeSource<'a> {
    /// Synthesize speech with the pipeline's active provider.
    Synthesize { voice: &'a str, rate: &'a str },
    /// Import recorded or external audio with an optional sidecar timing JSON file.
    /// If `sidecar` is `None`, the pipeline's configured `SpeechAligner` is used.
    Import {
        audio: &'a Path,
        sidecar: Option<&'a Path>,
    },
}

/// Serialized candidate receipt (`take.json`) stored in `.amxn` alignments and candidate dirs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateReceipt {
    pub version: u32,
    pub paragraph: String,
    pub text: String,
    pub voice: Option<String>,
    pub rate: Option<String>,
    pub kind: String,
    pub duration: f64,
    pub timing: String,
    pub take: TakeRecord,
}

/// Output of `NarrationPipeline::prepare_paragraph_take`.
#[derive(Debug, Clone)]
pub struct PreparedCandidate {
    pub candidate_json: PathBuf,
    pub audio_wav: PathBuf,
    pub transcript_json: PathBuf,
    pub receipt: CandidateReceipt,
}

/// Baseline chapter input for `adopt_paragraph_take`.
#[derive(Debug, Clone)]
pub enum ChapterBaseline<'a> {
    /// Start from an empty chapter.
    Empty,
    /// Existing managed chapter with saved `state.json` layout bytes.
    Managed {
        audio: &'a Path,
        transcript: &'a Path,
        layout_json: &'a [u8],
    },
    /// External audio + `.speech.json` pair (no saved `state.json`).
    External {
        audio: &'a Path,
        transcript: &'a Path,
    },
}

/// Serialized `state.json` wrapper stored alongside chapter revisions and in `.amxn` mix layouts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RevisionStateFile {
    pub version: u32,
    pub pcm: String,
    pub timing: String,
    pub chapter: ChapterState,
}

/// Output of `NarrationPipeline::adopt_paragraph_take`.
#[derive(Debug, Clone)]
pub struct AdoptedChapter {
    pub audio: PathBuf,
    pub transcript: PathBuf,
    pub layout_json: Vec<u8>,
    pub parts: HashMap<String, String>,
    pub affected_markers: Vec<MarkerDelta>,
}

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
        let pcm_16k = resample_24k_to_16k_f32(pcm_24k);
        let raw_words = aligner.align(&pcm_16k, script_text, &self.lexicon, cancel)?;
        validate_words(&raw_words, pcm_24k.len())
    }

    /// Compute the cache key `input_id` for a sentence under the current provider.
    pub fn sentence_input_id(&self, sentence: &SentenceSpec) -> Result<String> {
        TakeCacheKey {
            text: &sentence.text,
            provider_id: self.provider.id(),
            voice: &sentence.voice,
            rate: &sentence.rate,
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

    /// Build a full chapter from `sentences`, reusing verified cached takes whenever possible.
    pub fn build_chapter(
        &self,
        sentences: &[SentenceSpec],
        prefix: &Path,
        cancel: &AtomicBool,
        progress: Option<&ProgressCallback>,
    ) -> Result<BuildChapterResult> {
        let outcome = self.build_or_retake(sentences, prefix, None, None, cancel, progress)?;
        Ok(BuildChapterResult {
            wav: outcome.wav,
            transcript_path: outcome.transcript_path,
            transcript: outcome.transcript,
            synthesized: outcome.synthesized,
            reused: outcome.reused,
        })
    }

    /// Retake a single sentence in an existing chapter and report all affected marker deltas.
    pub fn retake(
        &self,
        sentences: &[SentenceSpec],
        sentence_id: &str,
        prefix: &Path,
        from_audition: Option<(&Path, usize)>,
        cancel: &AtomicBool,
        progress: Option<&ProgressCallback>,
    ) -> Result<RetakeResult> {
        let outcome = self.build_or_retake(
            sentences,
            prefix,
            Some(sentence_id),
            from_audition,
            cancel,
            progress,
        )?;
        Ok(RetakeResult {
            wav: outcome.wav,
            transcript_path: outcome.transcript_path,
            sentence_id: sentence_id.to_owned(),
            synthesized: outcome.synthesized,
            reused: outcome.reused,
            audition_applied: from_audition.is_some(),
            affected_markers: outcome.affected_markers,
        })
    }

    fn build_or_retake(
        &self,
        sentences: &[SentenceSpec],
        prefix: &Path,
        selected: Option<&str>,
        from_audition: Option<(&Path, usize)>,
        cancel: &AtomicBool,
        progress: Option<&ProgressCallback>,
    ) -> Result<InternalBuildOutcome> {
        let order: Vec<String> = sentences.iter().map(|s| s.id.clone()).collect();
        if let Some(sel) = selected
            && !order.iter().any(|id| id == sel)
        {
            return Err(NarrationError::InvalidInput(format!(
                "unknown sentence '{sel}'"
            )));
        }

        let name = prefix
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .ok_or_else(|| {
                NarrationError::InvalidInput(
                    "chapter output prefix must include a filename".into(),
                )
            })?;
        let wav_path = prefix.with_file_name(format!("{name}.wav"));
        let transcript_path = prefix.with_file_name(format!("{name}.speech.json"));
        let cache = TakeCache::for_prefix(prefix)?;
        let _lock = cache.lock()?;
        let scratch = tempfile::tempdir_in(cache.root())?;

        let previous = cache.read_receipt();
        if selected.is_some() && previous.order != order {
            return Err(NarrationError::InvalidInput(
                "retake requires a previously built chapter with the same sentence IDs and order"
                    .into(),
            ));
        }

        let mut takes: HashMap<String, VerifiedTake> = HashMap::new();
        let mut reused = 0usize;
        let total = sentences.len();

        for (index, sentence) in sentences.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(NarrationError::Cancelled);
            }
            if selected == Some(sentence.id.as_str()) {
                continue;
            }
            let input_id = self.sentence_input_id(sentence)?;
            let mut loaded = previous
                .takes
                .get(&sentence.id)
                .and_then(|rec| cache.load_take(rec, &input_id));
            if loaded.is_none() && selected.is_none() {
                loaded = cache.load_checkpoint(&sentence.id, &input_id);
            }
            match loaded {
                Some(take) => {
                    if let Some(cb) = progress {
                        cb(ProgressEvent::ReusingCached {
                            index,
                            total,
                            sentence_id: sentence.id.clone(),
                        });
                    }
                    takes.insert(sentence.id.clone(), take);
                    reused += 1;
                },
                None if selected.is_some() => {
                    return Err(NarrationError::InvalidInput(format!(
                        "cannot reuse sentence '{}'; build the chapter before retaking",
                        sentence.id
                    )));
                },
                None => {},
            }
        }

        let mut synthesized = 0usize;
        for (index, sentence) in sentences.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(NarrationError::Cancelled);
            }
            if takes.contains_key(&sentence.id) {
                continue;
            }
            let take = if selected == Some(sentence.id.as_str())
                && let Some((audition_dir, cand_index)) = from_audition
            {
                self.read_audition_take(audition_dir, cand_index, sentence)?
            } else {
                if let Some(cb) = progress {
                    cb(ProgressEvent::Synthesizing {
                        index,
                        total,
                        sentence_id: sentence.id.clone(),
                    });
                }
                synthesized += 1;
                self.synthesize_sentence(sentence, cancel, progress)?
            };
            cache.store_take(scratch.path(), &sentence.id, &take, selected.is_none())?;
            takes.insert(sentence.id.clone(), take);
        }

        if let Some(cb) = progress {
            cb(ProgressEvent::Assembling);
        }

        let staged_wav = scratch.path().join("chapter.wav");
        let assembled = assemble_sentences(sentences, &takes, &staged_wav)?;
        let affected_markers = marker_report(&previous.markers, &assembled.markers);

        let mut records = BTreeMap::new();
        for (id, take) in &takes {
            records.insert(id.clone(), take.record()?);
        }
        let receipt = ChapterReceipt {
            version: CACHE_VERSION,
            order,
            markers: assembled.markers.clone(),
            takes: records,
        };

        let staged_transcript = scratch.path().join("chapter.speech.json");
        fs::write(&staged_transcript, canonical_json_bytes(&assembled)?)?;
        let staged_receipt = scratch.path().join("receipt.json");
        fs::write(&staged_receipt, canonical_json_bytes(&receipt)?)?;

        let receipt_path = cache.receipt_path();
        publish_batch(
            scratch.path(),
            &[
                (staged_wav.as_path(), wav_path.as_path()),
                (staged_transcript.as_path(), transcript_path.as_path()),
                (staged_receipt.as_path(), receipt_path.as_path()),
            ],
        )?;

        Ok(InternalBuildOutcome {
            wav: wav_path,
            transcript_path,
            transcript: assembled,
            synthesized,
            reused,
            affected_markers,
        })
    }

    fn read_audition_take(
        &self,
        directory: &Path,
        candidate_index: usize,
        sentence: &SentenceSpec,
    ) -> Result<VerifiedTake> {
        if candidate_index < 1 {
            return Err(NarrationError::InvalidInput(
                "audition candidate number must be >= 1".into(),
            ));
        }
        let manifest_path = directory.join("audition.json");
        let manifest_bytes = fs::read(&manifest_path).map_err(|_| {
            NarrationError::InvalidInput(
                "audition take is unavailable or does not match the sentence text, voice, rate, and provider".into(),
            )
        })?;
        let manifest: AuditionManifest = serde_json::from_slice(&manifest_bytes)?;
        if manifest.sentence != sentence.id {
            return Err(NarrationError::InvalidInput(
                "audition take is unavailable or does not match the sentence text, voice, rate, and provider".into(),
            ));
        }
        let entry = manifest
            .candidates
            .get(candidate_index - 1)
            .ok_or_else(|| {
                NarrationError::InvalidInput(
                    "audition take is unavailable or does not match the sentence text, voice, rate, and provider".into(),
                )
            })?;
        let wav_path = directory.join(format!("candidate-{candidate_index:02}.wav"));
        let expected_id = self.sentence_input_id(sentence)?;
        TakeCache::verify_take_from_path(&entry.take, &wav_path, &expected_id).ok_or_else(|| {
            NarrationError::InvalidInput(
                "audition take is unavailable or does not match the sentence text, voice, rate, and provider".into(),
            )
        })
    }

    /// Synthesize multiple `VOICE` or `VOICE@RATE` candidates for one sentence into a new audition bundle.
    pub fn audition(
        &self,
        sentences: &[SentenceSpec],
        sentence_id: &str,
        candidates: &[String],
        output_dir: &Path,
        cancel: &AtomicBool,
        progress: Option<&ProgressCallback>,
    ) -> Result<AuditionResult> {
        let sentence = sentences
            .iter()
            .find(|s| s.id == sentence_id)
            .ok_or_else(|| {
                NarrationError::InvalidInput(format!("unknown sentence '{sentence_id}'"))
            })?;
        if candidates.is_empty() {
            return Err(NarrationError::InvalidInput(
                "audition requires at least one candidate".into(),
            ));
        }
        if output_dir.exists() {
            return Err(NarrationError::InvalidInput(format!(
                "audition output already exists: {}",
                output_dir.display()
            )));
        }

        let mut reads = Vec::with_capacity(candidates.len());
        for cand in candidates {
            let (voice_raw, rate_raw) = match cand.rsplit_once('@') {
                Some((v, r)) => (v, r),
                None => (cand.as_str(), sentence.rate.as_str()),
            };
            let voice = voice_raw.trim();
            if voice.is_empty() {
                return Err(NarrationError::InvalidInput(
                    "candidate voice must be a nonempty string".into(),
                ));
            }
            let rate = format_signed_rate(rate_raw)?;
            let mut copy = sentence.clone();
            copy.voice = voice.to_owned();
            copy.rate = rate;
            reads.push(copy);
        }

        let parent = output_dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let scratch = tempfile::tempdir_in(parent)?;
        let bundle = scratch.path().join("audition");
        fs::create_dir_all(&bundle)?;

        let mut entries = Vec::with_capacity(reads.len());
        let mut clips: Vec<(Vec<i16>, usize)> = Vec::with_capacity(reads.len());
        let mut offset_frames = 0usize;
        let total = reads.len();

        for (idx, read) in reads.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(NarrationError::Cancelled);
            }
            if let Some(cb) = progress {
                cb(ProgressEvent::Synthesizing {
                    index: idx,
                    total,
                    sentence_id: read.id.clone(),
                });
            }
            let take = self.synthesize_sentence(read, cancel, progress)?;
            let number = idx + 1;
            let filename = format!("candidate-{number:02}.wav");
            write_wav_pcm(&bundle.join(&filename), &take.pcm)?;
            let pause = if number < reads.len() {
                (SAMPLE_RATE / 2) as usize
            } else {
                0
            };
            entries.push(AuditionEntry {
                audio: filename,
                voice: read.voice.clone(),
                rate: read.rate.clone(),
                comparison_start: round6(offset_frames as f64 / f64::from(SAMPLE_RATE)),
                take: take.record()?,
            });
            offset_frames += take.pcm.len() + pause;
            clips.push((take.pcm, pause));
        }

        let clip_refs: Vec<(&[i16], usize)> =
            clips.iter().map(|(pcm, pause)| (pcm.as_slice(), *pause)).collect();
        write_wav_clips(&bundle.join("comparison.wav"), &clip_refs)?;

        let manifest = AuditionManifest {
            sentence: sentence_id.to_owned(),
            text: sentence.text.clone(),
            candidates: entries.clone(),
        };
        fs::write(bundle.join("audition.json"), canonical_json_bytes(&manifest)?)?;
        fs::rename(&bundle, output_dir)?;

        Ok(AuditionResult {
            output_dir: output_dir.to_owned(),
            comparison_wav: output_dir.join("comparison.wav"),
            entries,
        })
    }

    /// Prepare a single paragraph candidate (`take.wav`, `take.speech.json`, `take.json`)
    /// in `candidate_dir`. Used directly by the GUI workbench worker.
    pub fn prepare_paragraph_take(
        &self,
        sentence: &SentenceSpec,
        source: ParagraphTakeSource<'_>,
        candidate_dir: &Path,
        cancel: &AtomicBool,
    ) -> Result<PreparedCandidate> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        let (take, voice, rate, kind) = match source {
            ParagraphTakeSource::Synthesize { voice, rate } => {
                let mut read = sentence.clone();
                read.voice = voice.trim().to_owned();
                if read.voice.is_empty() {
                    return Err(NarrationError::InvalidInput(
                        "candidate voice must be a nonempty string".into(),
                    ));
                }
                read.rate = format_signed_rate(rate)?;
                let take = self.synthesize_sentence(&read, cancel, None)?;
                (take, Some(read.voice), Some(read.rate), "synthesized")
            },
            ParagraphTakeSource::Import { audio, sidecar } => {
                let pcm = normalize_audio_file(audio, self.ffmpeg_bin.as_deref(), None)?;
                let raw_words = match sidecar {
                    Some(path) => {
                        let content = fs::read_to_string(path)?;
                        let trimmed = content.trim_start_matches('\u{feff}');
                        let raw: serde_json::Value = serde_json::from_str(trimmed)?;
                        parse_sidecar_words(&raw)?
                    },
                    None => self.align_audio(&pcm, &sentence.text, cancel)?,
                };
                let words = validate_words(&raw_words, pcm.len())?;
                let actual: String = words.iter().map(|w| normalized_text(&w.word)).collect();
                let expected = normalized_text(&sentence.text);
                if actual.is_empty() || actual != expected {
                    return Err(NarrationError::AlignmentMismatch(
                        "aligned recording words do not match the authored paragraph".into(),
                    ));
                }
                let input_payload = serde_json::json!({
                    "recording": pcm_digest(&pcm),
                    "text": sentence.text,
                });
                let input_id = sha256_hex(&canonical_json_bytes(&input_payload)?);
                let take = VerifiedTake {
                    input_id,
                    pcm,
                    words,
                };
                (take, None, None, "recorded")
            },
        };

        fs::create_dir_all(candidate_dir)?;
        let audio_wav = candidate_dir.join("take.wav");
        let transcript_json = candidate_dir.join("take.speech.json");
        let candidate_json = candidate_dir.join("take.json");

        let mut single = sentence.clone();
        single.pause_after = 0.0;
        let mut take_map = HashMap::new();
        take_map.insert(single.id.clone(), take.clone());
        let timing = assemble_sentences(&[single], &take_map, &audio_wav)?;
        let timing_bytes = canonical_json_bytes(&timing)?;
        fs::write(&transcript_json, &timing_bytes)?;

        let receipt = CandidateReceipt {
            version: CACHE_VERSION,
            paragraph: sentence.id.clone(),
            text: sentence.text.clone(),
            voice,
            rate,
            kind: kind.to_owned(),
            duration: timing.duration,
            timing: sha256_hex(&timing_bytes),
            take: take.record()?,
        };
        fs::write(&candidate_json, canonical_json_bytes(&receipt)?)?;

        Ok(PreparedCandidate {
            candidate_json,
            audio_wav,
            transcript_json,
            receipt,
        })
    }

    /// Adopt a prepared paragraph candidate into a chapter timeline, producing
    /// `chapter.wav`, `chapter.speech.json`, and `state.json` inside `output_dir`.
    /// Used directly by the GUI workbench worker (zero Python subprocesses).
    #[allow(clippy::too_many_arguments)]
    pub fn adopt_paragraph_take(
        &self,
        sentences: &[SentenceSpec],
        selected_id: &str,
        candidate_dir: &Path,
        candidate_id: &str,
        baseline: ChapterBaseline<'_>,
        workbench_bindings: Option<&HashMap<String, String>>,
        output_dir: &Path,
        cancel: &AtomicBool,
    ) -> Result<AdoptedChapter> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        let sentence = sentences
            .iter()
            .find(|s| s.id == selected_id)
            .ok_or_else(|| {
                NarrationError::InvalidInput(format!("unknown paragraph '{selected_id}'"))
            })?;

        let (mut chapter, previous_markers) = match baseline {
            ChapterBaseline::Empty => (ChapterTimeline::empty(sentences), BTreeMap::new()),
            ChapterBaseline::Managed {
                audio,
                transcript,
                layout_json,
            } => {
                let state_file: RevisionStateFile = serde_json::from_slice(layout_json)?;
                let pcm = read_wav_pcm(audio)?;
                let raw_transcript = fs::read(transcript)?;
                if state_file.version != CACHE_VERSION
                    || state_file.pcm != pcm_digest(&pcm)
                    || state_file.timing != sha256_hex(&raw_transcript)
                {
                    return Err(NarrationError::InvalidInput(
                        "revision audio or transcript was modified".into(),
                    ));
                }
                let parsed: serde_json::Value = serde_json::from_slice(&raw_transcript)?;
                let prev_markers = extract_markers_map(&parsed);
                let chapter = ChapterTimeline::from_state(&state_file.chapter, &pcm)?;
                (chapter, prev_markers)
            },
            ChapterBaseline::External { audio, transcript } => {
                let raw_bytes = fs::read(transcript)?;
                let text = std::str::from_utf8(&raw_bytes)
                    .map_err(|err| NarrationError::InvalidInput(err.to_string()))?
                    .trim_start_matches('\u{feff}');
                let raw: serde_json::Value = serde_json::from_str(text)?;
                let pcm = normalize_audio_file(audio, self.ffmpeg_bin.as_deref(), None)?;
                let prev_markers = extract_markers_map(&raw);
                let chapter = ChapterTimeline::from_external(sentences, &pcm, &raw, None)?;
                (chapter, prev_markers)
            },
        };

        if let Some(bindings) = workbench_bindings {
            chapter.reconcile_workbench(sentences, bindings, selected_id)?;
        } else {
            chapter.reconcile(sentences, true);
        }

        // Load & verify candidate take.
        let receipt_bytes = fs::read(candidate_dir.join("take.json"))?;
        let receipt: CandidateReceipt = serde_json::from_slice(&receipt_bytes)?;
        if receipt.version != CACHE_VERSION {
            return Err(NarrationError::InvalidInput(
                "unsupported candidate take format".into(),
            ));
        }
        if receipt.paragraph != sentence.id || receipt.text != sentence.text {
            return Err(NarrationError::InvalidInput(
                "candidate is stale for this paragraph; prepare a new take".into(),
            ));
        }
        let cand_wav = candidate_dir.join("take.wav");
        let cand_timing_bytes = fs::read(candidate_dir.join("take.speech.json"))?;
        let verified = TakeCache::verify_take_from_path(&receipt.take, &cand_wav, &receipt.take.input)
            .ok_or_else(|| {
                NarrationError::InvalidInput("candidate audio or alignment was modified".into())
            })?;
        if receipt.timing != sha256_hex(&cand_timing_bytes) {
            return Err(NarrationError::InvalidInput(
                "candidate audio or alignment was modified".into(),
            ));
        }

        let segment = build_speech_segment(&sentence.text, &verified.words, 0, 0);
        let mut markers = BTreeMap::new();
        for (name, target) in &sentence.markers {
            markers.insert(name.clone(), resolve_marker(name, target, &segment.words)?);
        }
        let region = Region {
            pcm: verified.pcm,
            segments: vec![segment],
            markers,
        };

        chapter.adopt_take(
            sentence,
            region,
            receipt.voice,
            receipt.rate,
            Some(candidate_id.to_owned()),
        );

        fs::create_dir_all(output_dir)?;
        let out_wav = output_dir.join("chapter.wav");
        let out_transcript = output_dir.join("chapter.speech.json");
        let (clips, timing) = chapter.assemble();
        let clip_refs: Vec<(&[i16], usize)> =
            clips.iter().map(|(pcm, pause)| (pcm.as_slice(), *pause)).collect();
        write_wav_clips(&out_wav, &clip_refs)?;

        let timing_bytes = canonical_json_bytes(&timing)?;
        fs::write(&out_transcript, &timing_bytes)?;

        let written_pcm = read_wav_pcm(&out_wav)?;
        let state_file = RevisionStateFile {
            version: CACHE_VERSION,
            pcm: pcm_digest(&written_pcm),
            timing: sha256_hex(&timing_bytes),
            chapter: chapter.state(),
        };
        let layout_json = canonical_json_bytes(&state_file)?;
        fs::write(output_dir.join("state.json"), &layout_json)?;

        let mut parts = HashMap::new();
        for (selector, take) in &state_file.chapter.takes {
            if let Some(id) = &take.candidate {
                parts.insert(selector.clone(), id.clone());
            }
        }
        let affected_markers = marker_report(&previous_markers, &timing.markers);

        Ok(AdoptedChapter {
            audio: out_wav,
            transcript: out_transcript,
            layout_json,
            parts,
            affected_markers,
        })
    }
}

struct InternalBuildOutcome {
    wav: PathBuf,
    transcript_path: PathBuf,
    transcript: ChapterTranscript,
    synthesized: usize,
    reused: usize,
    affected_markers: Vec<MarkerDelta>,
}

/// Assemble a list of sentences and their verified takes into a WAV file and `ChapterTranscript`.
pub fn assemble_sentences(
    sentences: &[SentenceSpec],
    takes: &HashMap<String, VerifiedTake>,
    wav_path: &Path,
) -> Result<ChapterTranscript> {
    let mut offset_frames: i64 = 0;
    let mut segments = Vec::with_capacity(sentences.len());
    let mut markers = BTreeMap::new();
    let mut clips: Vec<(&[i16], usize)> = Vec::with_capacity(sentences.len());

    for (index, sentence) in sentences.iter().enumerate() {
        let take = takes.get(&sentence.id).ok_or_else(|| {
            NarrationError::InvalidInput(format!("missing take for sentence '{}'", sentence.id))
        })?;
        let pause_frames = (sentence.pause_after * f64::from(SAMPLE_RATE)).round() as usize;
        let segment = build_speech_segment(&sentence.text, &take.words, offset_frames, index);
        for (name, target) in &sentence.markers {
            let time = resolve_marker(name, target, &segment.words)?;
            markers.insert(name.clone(), time);
        }
        segments.push(segment);
        clips.push((take.pcm.as_slice(), pause_frames));
        offset_frames += take.pcm.len() as i64 + pause_frames as i64;
    }

    write_wav_clips(wav_path, &clips)?;
    Ok(ChapterTranscript {
        duration: round6(offset_frames as f64 / f64::from(SAMPLE_RATE)),
        markers,
        segments,
        narration_takes: None,
    })
}

fn extract_markers_map(raw: &serde_json::Value) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    if let Some(obj) = raw.get("markers").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if let Some(t) = v.as_f64() {
                out.insert(k.clone(), t);
            }
        }
    }
    out
}
