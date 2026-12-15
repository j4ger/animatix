use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cache::TakeRecord;
use crate::timeline::{ChapterState, ChapterTranscript, MarkerDelta};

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
