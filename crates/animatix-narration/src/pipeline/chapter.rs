use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::cache::{
    CACHE_VERSION, ChapterReceipt, TakeCache, VerifiedTake, canonical_json_bytes, publish_batch,
};
use crate::error::{NarrationError, Result};
use crate::pcm::{SAMPLE_RATE, write_wav_clips};
use crate::timeline::{
    ChapterTranscript, MarkerDelta, SentenceSpec, build_speech_segment, marker_report,
    resolve_marker, round6,
};

use super::{BuildChapterResult, NarrationPipeline, ProgressCallback, ProgressEvent, RetakeResult};

struct InternalBuildOutcome {
    wav: PathBuf,
    transcript_path: PathBuf,
    transcript: ChapterTranscript,
    synthesized: usize,
    reused: usize,
    affected_markers: Vec<MarkerDelta>,
}

impl NarrationPipeline {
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
            return Err(NarrationError::InvalidInput(format!("unknown sentence '{sel}'")));
        }

        let raw_prefix = prefix.to_string_lossy();
        if prefix.is_dir() || raw_prefix.ends_with('/') || raw_prefix.ends_with('\\') {
            return Err(NarrationError::InvalidInput(format!(
                "chapter output prefix '{}' must be a file prefix (e.g. 'media/chapter'), not a directory",
                prefix.display()
            )));
        }

        let name = prefix
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .ok_or_else(|| {
                NarrationError::InvalidInput("chapter output prefix must include a filename".into())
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
            let mut loaded =
                previous.takes.get(&sentence.id).and_then(|rec| cache.load_take(rec, &input_id));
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

        let needs_synthesis = sentences.iter().any(|sentence| {
            !takes.contains_key(&sentence.id)
                && !(selected == Some(sentence.id.as_str()) && from_audition.is_some())
        });
        if needs_synthesis {
            self.ensure_alignment_ready()?;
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
        if !sentence.pause_after.is_finite() || !(0.0..=3600.0).contains(&sentence.pause_after) {
            return Err(NarrationError::InvalidInput(format!(
                "invalid pause_after for sentence '{}': {} (expected 0..=3600s)",
                sentence.id, sentence.pause_after
            )));
        }
        let pause_frames = (sentence.pause_after * f64::from(SAMPLE_RATE)).round() as usize;
        let segment = build_speech_segment(&sentence.text, &take.words, offset_frames, index);
        for (name, target) in &sentence.markers {
            let time = resolve_marker(name, target, &segment.words)?;
            markers.insert(name.clone(), time);
        }
        segments.push(segment);
        clips.push((take.pcm.as_slice(), pause_frames));
        offset_frames = offset_frames
            .saturating_add(i64::try_from(take.pcm.len()).unwrap_or(i64::MAX))
            .saturating_add(i64::try_from(pause_frames).unwrap_or(i64::MAX));
    }

    write_wav_clips(wav_path, &clips)?;
    Ok(ChapterTranscript {
        duration: round6(offset_frames as f64 / f64::from(SAMPLE_RATE)),
        markers,
        segments,
        narration_takes: None,
    })
}
