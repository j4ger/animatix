//! Audit command value types shared by the structural, render, and rule tiers.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use clap::ValueEnum;

use super::rule_meta::AuditTier;

/// Policy profile selected by `--policy`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    /// Built-in tolerant defaults.
    Default,
    /// Website embedding policy (`web/tools/site/site-rest-check.py` semantics).
    Site,
    /// Portrait short-form platform policy (enables Shorts/Reels UI chrome safe-area checks).
    Shorts,
}

/// Sample-time selection mode from `--samples`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SampleSpec {
    /// Storyboard-style automatic beat selection.
    #[default]
    Auto,
    /// Every keyframe time plus the start and rest frame.
    Keyframes,
    /// Event boundaries (keyframes, cues, actions, transitions) plus interval midpoints.
    Events,
    /// `N` evenly spaced times including start and rest.
    Count(usize),
}

/// Parse `auto`, `keyframes`, `events`, or a positive integer count.
pub(crate) fn parse_sample_spec(raw: &str) -> Result<SampleSpec, String> {
    match raw.trim() {
        "auto" => Ok(SampleSpec::Auto),
        "keyframes" => Ok(SampleSpec::Keyframes),
        "events" => Ok(SampleSpec::Events),
        other => {
            let count = other.parse::<usize>().map_err(|_| {
                format!("expected auto, keyframes, events, or a frame count, got '{other}'")
            })?;
            if count < 2 {
                return Err("sample count must be at least 2".to_string());
            }
            Ok(SampleSpec::Count(count))
        },
    }
}

/// Sampling budget and truncation metadata emitted at the top level of audit JSON.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SamplingCaps {
    pub max_frames: usize,
    pub requested_base_samples: usize,
    pub emitted_base_samples: usize,
    pub base_samples_capped: bool,
    pub max_probe_frames: usize,
    pub requested_probe_frames: usize,
    pub emitted_probe_frames: usize,
    pub probe_frames_capped: bool,
}

impl SamplingCaps {
    pub(crate) fn json(self) -> serde_json::Value {
        serde_json::json!({
            "max_frames": self.max_frames,
            "requested_base_samples": self.requested_base_samples,
            "emitted_base_samples": self.emitted_base_samples,
            "base_samples_capped": self.base_samples_capped,
            "max_probe_frames": self.max_probe_frames,
            "requested_probe_frames": self.requested_probe_frames,
            "emitted_probe_frames": self.emitted_probe_frames,
            "probe_frames_capped": self.probe_frames_capped,
        })
    }
}

/// Report verbosity (summary vs `--full`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Detail {
    /// Counts and issues only.
    Summary,
    /// Counts, issues, and per-sample frame facts.
    Full,
}

/// Exit policy from `--fail-on`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum FailOn {
    /// Exit 1 only when an issue has `error` severity.
    Error,
    /// Exit 1 when any `error` or `warning` issue exists.
    Warning,
    /// Never fail because of issues (cannot-run still exits 2).
    Never,
}

/// Whether a finding is transient or persists across samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Persistence {
    #[default]
    Transient,
    Held,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FixHint {
    pub kind: &'static str,
    pub target: Option<String>,
    pub source_line: Option<usize>,
    pub snippet: Option<String>,
    pub marker: Option<String>,
    /// `machine`: deterministic edit; `maybe`: needs review; `None`: unspecified.
    pub applicability: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) enum Severity {
    #[default]
    /// Informational observation.
    Info,
    /// Likely defect; non-fatal by default.
    Warning,
    /// Hard failure.
    Error,
}

impl Severity {
    /// Stable JSON spelling.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// Which build shape produced the report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TargetKind {
    /// One `Timeline`.
    SingleScene,
    /// A `Composition`.
    MultiScene,
}

impl TargetKind {
    /// Stable JSON spelling.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::SingleScene => "single_scene",
            Self::MultiScene => "multi_scene",
        }
    }
}

/// Render-tier status reported in `render.status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RenderStatus {
    /// Every requested sample was rendered.
    Rendered,
    /// Rendering was not attempted (fast tier or no adapter).
    Skipped,
    /// An adapter existed but a frame failed; structural facts remain valid.
    Failed,
}

impl RenderStatus {
    /// Stable JSON spelling.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Rendered => "rendered",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }
}

/// One rule finding.
#[derive(Clone, Debug, Default)]
pub(crate) struct RuleIssue {
    /// Stable rule identifier, e.g. `actor.clipped`.
    pub rule_id: &'static str,
    /// Severity used by `--fail-on`.
    pub severity: Severity,
    pub persistence: Persistence,
    pub scene: Option<String>,
    pub time_s: Option<f64>,
    pub actors: Vec<String>,
    /// 1-based declaration line when known.
    pub source_line: Option<usize>,
    pub message: String,
    /// Structured measurements backing the finding.
    pub evidence: serde_json::Value,
    pub fix_hint: Option<FixHint>,
    pub waived_by: Option<String>,
    pub suggestion: String,
    pub baseline_state: Option<String>,
}

impl RuleIssue {
    /// Returns the display string for `actor` in schema v5 JSON/text outputs.
    pub(crate) fn actor_display(&self) -> Option<std::borrow::Cow<'_, str>> {
        match self.actors.as_slice() {
            [] => None,
            [only] => Some(std::borrow::Cow::Borrowed(only.as_str())),
            many => Some(std::borrow::Cow::Owned(many.join(", "))),
        }
    }

    /// Returns the actor label when the finding targets a single actor.
    pub(crate) fn single_actor(&self) -> Option<&str> {
        match self.actors.as_slice() {
            [only] => Some(only.as_str()),
            _ => None,
        }
    }
}

/// A finding the rule engine intentionally withheld because a root cause
/// already explains it, or because it could not be attributed to a target.
#[derive(Clone, Debug, Default)]
pub(crate) struct SuppressedFinding {
    pub code: String,
    pub scene: Option<String>,
    pub target: Option<String>,
    pub reason: String,
}

/// Render measurements for one sample.
#[derive(Clone, Debug)]
pub(crate) struct RenderSampleFacts {
    /// Sample time in seconds.
    pub time_s: f64,
    /// Whole-frame ink fraction (`0..1`).
    pub ink_fraction: f32,
    /// Fraction of pixels changed from the previous rendered sample.
    pub changed_from_prev: Option<f32>,
    /// Ink within actor bounds, keyed by `(scene, label)` to distinguish scenes.
    pub actor_ink: std::collections::BTreeMap<(String, String), f32>,
    /// Active transition, when this sample landed inside a blend.
    pub transition: Option<crate::frame_source::TransitionFact>,
    pub occlusions: Vec<crate::review::probe::OcclusionFact>,
    pub missed_reveals: Vec<crate::review::probe::RevealCandidate>,
}

/// Resting-frame measurements matching `web/tools/site/site-rest-check.py`.
#[derive(Clone, Debug)]
pub(crate) struct SiteRestFacts {
    pub held_time_s: f64,
    pub held_ink_fraction: f32,
    /// Peak ink fraction over the measured plateau.
    pub peak_ink_fraction: f32,
    pub peak_time_s: f64,
}

/// Aggregate render-tier result.
#[derive(Clone, Debug)]
pub(crate) struct RenderFacts {
    pub status: RenderStatus,
    /// Why rendering was skipped/failed, or a short success note.
    pub reason: String,
    /// Per-sample measurements, ordered by time.
    pub samples: Vec<RenderSampleFacts>,
    pub site_rest: Option<SiteRestFacts>,
    /// Tier requested by the caller.
    pub requested_tier: AuditTier,
    /// Tier actually executed after GPU availability is known.
    pub tier: AuditTier,
    /// Visual/deep was requested but no GPU adapter could be initialized.
    pub gpu_unavailable: bool,
    /// In-memory readbacks shared with evidence crops and storyboard assembly.
    pub frames: Vec<(f64, animatix_render::offscreen::RenderedFrame)>,
    pub deep_probes_used: usize,
    pub deep_probes_budget: usize,
}

/// Default reference display width (in px) used by `text.small-at-display` when
/// `--display-width` is not explicitly specified.
pub(crate) const DEFAULT_DISPLAY_WIDTH: u32 = 960;

/// Everything the command layer needs to know about a review run.
#[derive(Clone, Debug)]
pub(crate) struct ReviewOptions {
    /// Optional named scene scope in a multi-scene composition.
    pub scene: Option<String>,
    pub policy: Policy,
    pub samples: SampleSpec,
    /// Upper bound on the automatic/regular sample grid.
    pub max_frames: usize,
    pub tier: AuditTier,
    /// Emit measured facts without evaluating audit rules.
    pub facts_only: bool,
    pub detail: Detail,
    pub fail_on: FailOn,
    pub times: Option<Vec<f64>>,
    pub display_width: Option<u32>,
    pub min_text_height: Option<f64>,
    pub anchors: usize,
    pub candidates: bool,
    pub delta: Option<PathBuf>,
    pub budget: Option<PathBuf>,
    pub update_budget: bool,
    /// Optional external storyboard path. The run directory always receives its own copy.
    pub storyboard: Option<PathBuf>,
    /// Opt-in persistent run directory. `None` avoids creating `.animatix-runs/`.
    pub run_dir: Option<PathBuf>,
    /// Frame-evidence plan to capture and verify before reporting.
    pub verify_frames: Option<PathBuf>,
}

/// Result of an `audit --verify-frames` capture, embedded in the report.
#[derive(Clone, Debug)]
pub(crate) struct VerifyFramesOutcome {
    pub receipt_path: PathBuf,
    pub output_dir: PathBuf,
    pub fps: String,
    pub plan_sha256: String,
    pub frames: Vec<super::verify_frames::PlannedFrame>,
    /// Capture or plan failure; `None` when every frame was captured.
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PipelineCounters {
    pub builds: usize,
    pub timeline_evals: usize,
    pub gpu_renders: usize,
    pub deep_probe_renders: usize,
}

impl PipelineCounters {
    pub(crate) fn json(self) -> serde_json::Value {
        serde_json::json!({
            "builds": self.builds,
            "timeline_evals": self.timeline_evals,
            "gpu_renders": self.gpu_renders,
            "deep_probe_renders": self.deep_probe_renders,
        })
    }
}
