use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::{self, JoinHandle};

use animatix_narration::{
    AlignerConfig, ChapterBaseline, DEFAULT_EDGE_VOICE, NarrationConfig, NarrationError,
    NarrationPipeline, ParagraphTakeSource, ProviderConfig, SentenceSpec, pcm,
};
use serde::Serialize;

use crate::app::i18n::StatusText;

use super::assets::{self, Pair};
use super::bindings::Binding;
use super::history::{History, Mix, Take};

#[derive(Clone, PartialEq, Eq, Serialize)]
pub(super) struct ManifestParagraph {
    pub id: String,
    pub text: String,
}

pub(super) struct Request {
    pub folder: PathBuf,
    pub name: String,
    pub paragraphs: Vec<ManifestParagraph>,
    pub bindings: Vec<Binding>,
    pub base: Option<Pair>,
    pub operation: Operation,
    pub take: Take,
    pub selector: String,
    pub history: Arc<History>,
}

pub(super) enum ImportTiming {
    Sidecar(PathBuf),
    Align(AlignerConfig),
    Missing,
}

pub(super) enum Operation {
    Synthesize {
        voice: String,
        rate: String,
        provider: ProviderConfig,
        aligner: AlignerConfig,
    },
    Import {
        audio: Option<PathBuf>,
        timing: ImportTiming,
    },
    Use,
}

impl Operation {
    fn status(&self) -> &'static str {
        match self {
            Self::Synthesize { .. } => "gui-narration-generating",
            Self::Import { .. } => "gui-narration-aligning",
            Self::Use => "gui-narration-updating",
        }
    }
}

pub(super) struct Adopted {
    pub audio: PathBuf,
    pub transcript: PathBuf,
}

pub(super) struct Finished {
    pub adopted: Adopted,
    pub base_hashes: Option<(String, String)>,
}

pub(super) struct Job {
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<Finished, StatusText>>,
    thread: Option<JoinHandle<()>>,
    pub status: &'static str,
}

impl Job {
    pub fn start(request: Request, ctx: egui::Context) -> Result<Self, StatusText> {
        let status = request.operation.status();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (send, result) = channel();
        let thread = thread::Builder::new()
            .name("narration-take".into())
            .spawn(move || {
                let _ = send.send(run(request, &worker_cancel));
                ctx.request_repaint();
            })
            .map_err(|error| {
                StatusText::message("gui-narration-worker-start", [("detail", error.to_string())])
            })?;
        Ok(Self {
            cancel,
            result,
            thread: Some(thread),
            status,
        })
    }

    fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn cancelling(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn poll(&self) -> Option<Result<Finished, StatusText>> {
        match self.result.try_recv() {
            Ok(_) if self.cancelling() => {
                Some(Err(StatusText::message("gui-narration-job-cancelled", [])))
            },
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err(StatusText::message("gui-narration-worker-stopped", [])))
            },
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(request: Request, cancel: &AtomicBool) -> Result<Finished, StatusText> {
    let outcome = run_update(&request, cancel);
    if let Err(error) = &outcome {
        tracing::debug!(
            error = error.canonical(),
            take = request.take.id,
            "Voiceover update did not finish"
        );
        if let Err(error) = request.history.issue(&request.take.id, Some(error.canonical())) {
            tracing::warn!(%error, "Could not save voiceover issue");
        }
    }
    outcome
}

fn run_update(request: &Request, cancel: &AtomicBool) -> Result<Finished, StatusText> {
    if cancel.load(Ordering::Relaxed) {
        return Err(StatusText::message("gui-narration-job-cancelled", []));
    }

    let scratch = tempfile::tempdir().map_err(narration_detail)?;
    let ffmpeg = crate::app::audio::packaged_ffmpeg();

    let sentences: Vec<SentenceSpec> = request
        .paragraphs
        .iter()
        .map(|p| SentenceSpec {
            id: p.id.clone(),
            text: p.text.clone(),
            voice: DEFAULT_EDGE_VOICE.into(),
            rate: "+0%".into(),
            pause_after: 0.0,
            markers: BTreeMap::new(),
        })
        .collect();

    let selected = sentences
        .iter()
        .find(|s| s.id == request.selector)
        .ok_or_else(|| {
            narration_detail(format!("unknown paragraph '{}'", request.selector))
        })?;

    // Even when an authored pair is missing or changes, keep the take.
    let original = request.base.as_ref().map(assets::fingerprint).transpose();

    let pipeline = build_pipeline_for_operation(request, ffmpeg.clone())?;
    prepare(request, selected, &pipeline, scratch.path(), ffmpeg.as_deref(), cancel)?;

    let base_hashes = original.map_err(|error| {
        StatusText::message("gui-narration-read-current", [("detail", error.to_string())])
    })?;

    let managed_layout = load_managed_layout(request, base_hashes.as_ref())?;
    let baseline = match (&request.base, &managed_layout) {
        (Some((audio, transcript)), Some(layout)) => ChapterBaseline::Managed {
            audio,
            transcript,
            layout_json: layout,
        },
        (Some((audio, transcript)), None) => ChapterBaseline::External { audio, transcript },
        (None, _) => ChapterBaseline::Empty,
    };

    let candidate_dir = scratch.path().join("candidates").join(&request.take.id);
    request
        .history
        .candidate(&request.take.id, &request.selector, &candidate_dir)
        .map_err(narration_detail)?;

    let selectors: HashMap<_, _> = request
        .bindings
        .iter()
        .map(|binding| (&binding.id, &binding.selector))
        .collect();
    let takes = request.history.takes().map_err(narration_detail)?;
    let bindings: HashMap<String, String> = takes
        .iter()
        .filter_map(|take| {
            selectors
                .get(&take.paragraph)
                .map(|selector| (take.id.clone(), (*selector).clone()))
        })
        .collect();

    let out_dir = scratch.path().join("adopted");
    let adopted = pipeline
        .adopt_paragraph_take(
            &sentences,
            &request.selector,
            &candidate_dir,
            &request.take.id,
            baseline,
            Some(&bindings),
            &out_dir,
            cancel,
        )
        .map_err(map_narration_error)?;

    if request
        .base
        .as_ref()
        .map(assets::fingerprint)
        .transpose()
        .map_err(narration_detail)?
        != base_hashes
    {
        return Err(StatusText::message("gui-narration-worker-stale", []));
    }

    let (pair, (audio_digest, transcript_digest)) =
        assets::publish(&request.folder, &request.name, &(adopted.audio, adopted.transcript))
            .map_err(narration_detail)?;
    let relative = |path: &Path| {
        path.strip_prefix(&request.folder)
            .map(Path::to_path_buf)
            .map_err(narration_detail)
    };
    let mix = Mix {
        audio_digest,
        transcript_digest,
        layout: adopted.layout_json,
        parts: adopted.parts,
    };
    request
        .history
        .store_mix(&relative(&pair.0)?, &relative(&pair.1)?, &mix)
        .map_err(narration_detail)?;
    request.history.issue(&request.take.id, None).map_err(narration_detail)?;

    Ok(Finished {
        adopted: Adopted {
            audio: pair.0,
            transcript: pair.1,
        },
        base_hashes,
    })
}

fn build_pipeline_for_operation(
    request: &Request,
    ffmpeg_bin: Option<PathBuf>,
) -> Result<NarrationPipeline, StatusText> {
    let config = match &request.operation {
        Operation::Synthesize {
            provider, aligner, ..
        } => NarrationConfig {
            provider: provider.clone(),
            aligner: aligner.clone(),
            default_voice: None,
            default_rate: "+0%".into(),
        },
        Operation::Import { timing, .. } => {
            let aligner = match timing {
                ImportTiming::Align(aligner) => aligner.clone(),
                ImportTiming::Sidecar(_) | ImportTiming::Missing => AlignerConfig::None,
            };
            NarrationConfig {
                provider: ProviderConfig::default(),
                aligner,
                default_voice: None,
                default_rate: "+0%".into(),
            }
        },
        Operation::Use => NarrationConfig::default(),
    };
    NarrationPipeline::from_config(&config, ffmpeg_bin)
        .map(|pipeline| pipeline.with_working_dir(request.folder.clone()))
        .map_err(map_narration_error)
}

fn prepare(
    request: &Request,
    sentence: &SentenceSpec,
    pipeline: &NarrationPipeline,
    scratch: &Path,
    ffmpeg_bin: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<(), StatusText> {
    let candidate_dir = scratch.join("prepared-candidate");
    match &request.operation {
        Operation::Use => return Ok(()),
        Operation::Synthesize { voice, rate, .. } => {
            let prepared = pipeline
                .prepare_paragraph_take(
                    sentence,
                    ParagraphTakeSource::Synthesize { voice, rate },
                    &candidate_dir,
                    cancel,
                )
                .map_err(map_narration_error)?;
            request
                .history
                .import_wave(&request.take, &prepared.audio_wav)
                .map_err(narration_detail)?;
            request
                .history
                .store_alignment(&request.take.id, &prepared.candidate_json)
                .map_err(narration_detail)?;
        },
        Operation::Import { audio, timing } => {
            let raw = scratch.join("original.wav");
            if let Some(audio) = audio {
                decode_to_pcm16_wav(audio, &raw, ffmpeg_bin)?;
                request.history.import_wave(&request.take, &raw).map_err(narration_detail)?;
            } else {
                request.history.raw_wave(&request.take.id, &raw).map_err(narration_detail)?;
            }
            let sidecar = match timing {
                ImportTiming::Sidecar(path) => Some(path.as_path()),
                ImportTiming::Align(_) => None,
                ImportTiming::Missing => {
                    return Err(StatusText::message("gui-narration-alignment-required", []));
                },
            };
            let prepared = pipeline
                .prepare_paragraph_take(
                    sentence,
                    ParagraphTakeSource::Import {
                        audio: &raw,
                        sidecar,
                    },
                    &candidate_dir,
                    cancel,
                )
                .map_err(map_narration_error)?;
            request
                .history
                .store_alignment(&request.take.id, &prepared.candidate_json)
                .map_err(narration_detail)?;
        },
    }
    Ok(())
}

fn decode_to_pcm16_wav(audio: &Path, raw: &Path, ffmpeg_bin: Option<&Path>) -> Result<(), StatusText> {
    if hound::WavReader::open(audio).is_ok_and(|wave| {
        wave.spec().bits_per_sample == 16 && wave.spec().sample_format == hound::SampleFormat::Int
    }) {
        fs::copy(audio, raw).map_err(narration_detail)?;
        return Ok(());
    }
    let samples = pcm::normalize_audio_file(audio, ffmpeg_bin, None).map_err(map_narration_error)?;
    pcm::write_wav_pcm(raw, &samples).map_err(map_narration_error)
}

fn load_managed_layout(
    request: &Request,
    hashes: Option<&(String, String)>,
) -> Result<Option<Vec<u8>>, StatusText> {
    let Some((original, hashes)) = request.base.as_ref().zip(hashes) else {
        return Ok(None);
    };
    let (Ok(audio), Ok(transcript)) = (
        original.0.strip_prefix(&request.folder),
        original.1.strip_prefix(&request.folder),
    ) else {
        return Ok(None);
    };
    let local = request.history.mix(audio, transcript).map_err(narration_detail)?;
    Ok(local
        .filter(|mix| mix.audio_digest == hashes.0 && mix.transcript_digest == hashes.1)
        .map(|mix| mix.layout))
}

fn map_narration_error(error: NarrationError) -> StatusText {
    match error {
        NarrationError::Cancelled => StatusText::message("gui-narration-job-cancelled", []),
        NarrationError::AlignmentRequired => {
            StatusText::message("gui-narration-alignment-required", [])
        },
        other => narration_detail(other),
    }
}

fn narration_detail(error: impl std::fmt::Display) -> StatusText {
    StatusText::message("gui-narration-worker-detail", [("detail", error.to_string())])
}

#[cfg(test)]
mod smoke;
