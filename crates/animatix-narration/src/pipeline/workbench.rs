use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::cache::{CACHE_VERSION, TakeCache, VerifiedTake, canonical_json_bytes};
use crate::error::{NarrationError, Result};
use crate::pcm::{
    format_signed_rate, normalize_audio_file, pcm_digest, read_wav_pcm, sha256_hex, write_wav_clips,
};
use crate::timeline::{
    ChapterTimeline, Region, SentenceSpec, build_speech_segment, marker_report, normalized_text,
    parse_sidecar_words, resolve_marker, validate_words,
};

use super::{
    AdoptedChapter, CandidateReceipt, ChapterBaseline, NarrationPipeline, ParagraphTakeSource,
    PreparedCandidate, RevisionStateFile, assemble_sentences,
};

impl NarrationPipeline {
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
                    let recognized_preview: String =
                        words.iter().map(|w| w.word.as_str()).collect::<Vec<_>>().join(" ");
                    return Err(NarrationError::AlignmentMismatch(format!(
                        "aligned recording words do not match the authored paragraph (expected {:?}, recognized {:?})",
                        truncate_preview(&sentence.text, 80),
                        truncate_preview(&recognized_preview, 80),
                    )));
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
        let sentence = sentences.iter().find(|s| s.id == selected_id).ok_or_else(|| {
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
            return Err(NarrationError::InvalidInput("unsupported candidate take format".into()));
        }
        if receipt.paragraph != sentence.id || receipt.text != sentence.text {
            return Err(NarrationError::InvalidInput(
                "candidate is stale for this paragraph; prepare a new take".into(),
            ));
        }
        let cand_wav = candidate_dir.join("take.wav");
        let cand_timing_bytes = fs::read(candidate_dir.join("take.speech.json"))?;
        let verified =
            TakeCache::verify_take_from_path(&receipt.take, &cand_wav, &receipt.take.input)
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

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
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
