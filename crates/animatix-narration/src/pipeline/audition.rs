use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::cache::{TakeCache, VerifiedTake, canonical_json_bytes};
use crate::error::{NarrationError, Result};
use crate::pcm::{SAMPLE_RATE, format_signed_rate, write_wav_clips, write_wav_pcm};
use crate::timeline::{SentenceSpec, round6};

use super::{
    AuditionEntry, AuditionManifest, AuditionResult, NarrationPipeline, ProgressCallback,
    ProgressEvent,
};

impl NarrationPipeline {
    pub(super) fn read_audition_take(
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
            NarrationError::InvalidInput(format!(
                "audition manifest not found or unreadable: {}",
                manifest_path.display()
            ))
        })?;
        let manifest: AuditionManifest = serde_json::from_slice(&manifest_bytes)?;
        if manifest.sentence != sentence.id {
            return Err(NarrationError::InvalidInput(format!(
                "audition bundle is for sentence '{}', not '{}'",
                manifest.sentence, sentence.id
            )));
        }
        if manifest.text != sentence.text {
            return Err(NarrationError::InvalidInput(format!(
                "audition text does not match manifest text for sentence '{}'",
                sentence.id
            )));
        }
        let entry = manifest.candidates.get(candidate_index - 1).ok_or_else(|| {
            NarrationError::InvalidInput(format!(
                "audition candidate {candidate_index} is out of range (bundle has {} candidate(s))",
                manifest.candidates.len()
            ))
        })?;
        let wav_path = directory.join(format!("candidate-{candidate_index:02}.wav"));
        let mut effective = sentence.clone();
        effective.voice = entry.voice.clone();
        effective.rate = entry.rate.clone();
        let expected_id = self.sentence_input_id(&effective)?;
        TakeCache::verify_take_from_path(&entry.take, &wav_path, &expected_id).ok_or_else(|| {
            NarrationError::InvalidInput(format!(
                "audition candidate {candidate_index} ({}@{}) failed integrity or provider verification (check provider/revision and {})",
                entry.voice,
                entry.rate,
                wav_path.display()
            ))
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
        self.audition_with_overwrite(
            sentences,
            sentence_id,
            candidates,
            output_dir,
            false,
            cancel,
            progress,
        )
    }

    /// Synthesize multiple `VOICE` or `VOICE@RATE` candidates for one sentence, optionally overwriting `output_dir`.
    #[allow(clippy::too_many_arguments)]
    pub fn audition_with_overwrite(
        &self,
        sentences: &[SentenceSpec],
        sentence_id: &str,
        candidates: &[String],
        output_dir: &Path,
        overwrite: bool,
        cancel: &AtomicBool,
        progress: Option<&ProgressCallback>,
    ) -> Result<AuditionResult> {
        let sentence = sentences.iter().find(|s| s.id == sentence_id).ok_or_else(|| {
            NarrationError::InvalidInput(format!("unknown sentence '{sentence_id}'"))
        })?;
        if candidates.is_empty() {
            return Err(NarrationError::InvalidInput(
                "audition requires at least one candidate".into(),
            ));
        }
        if !overwrite && output_dir.exists() {
            return Err(NarrationError::InvalidInput(format!(
                "audition output already exists: {} (pass --force to overwrite)",
                output_dir.display()
            )));
        }
        self.ensure_alignment_ready()?;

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
                    sentence_id: format!("{} ({}@{})", read.id, read.voice, read.rate),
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
        let backup_path = if overwrite && output_dir.exists() {
            let parent = output_dir
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let backup = parent.join(format!(".audition-backup-{}", uuid::Uuid::new_v4().simple()));
            fs::rename(output_dir, &backup)?;
            Some(backup)
        } else {
            None
        };
        if let Err(err) = fs::rename(&bundle, output_dir) {
            if let Some(backup) = backup_path {
                let _ = fs::rename(&backup, output_dir);
            }
            return Err(err.into());
        }
        if let Some(backup) = backup_path {
            if backup.is_dir() {
                let _ = fs::remove_dir_all(&backup);
            } else {
                let _ = fs::remove_file(&backup);
            }
        }

        Ok(AuditionResult {
            output_dir: output_dir.to_owned(),
            comparison_wav: output_dir.join("comparison.wav"),
            entries,
        })
    }
}
