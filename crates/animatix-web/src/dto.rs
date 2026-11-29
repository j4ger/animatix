//! Serializable diagnostic shape crossing the wasm boundary to the JS shell.

use animatix_syntax::diagnostics::{Diagnostic, DiagnosticSeverity};
use serde::Serialize;

/// A flattened, JSON-friendly diagnostic for the web editor.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct DiagnosticDto {
    /// "error" | "warning" | "info" | "hint".
    pub severity: String,
    /// Kebab-case diagnostic code (e.g. "parse-error"), empty when unknown.
    pub code: String,
    pub message: String,
    /// Subject the diagnostic refers to, when known.
    pub subject: Option<String>,
    /// 1-based source line, when known.
    pub line: Option<usize>,
    /// 1-based source column (character offset), when known.
    pub column: Option<usize>,
    /// Byte-offset range into the source text, when known.
    pub span: Option<[usize; 2]>,
}

impl DiagnosticDto {
    pub fn from_diagnostic(d: &Diagnostic) -> Self {
        let severity = match d.severity {
            DiagnosticSeverity::Error => "error",
            DiagnosticSeverity::Warning => "warning",
            DiagnosticSeverity::Info => "info",
            DiagnosticSeverity::Hint => "hint",
        };
        Self {
            severity: severity.to_string(),
            code: d.code.to_string(),
            message: d.message.clone(),
            subject: d.location.subject.clone(),
            line: d.location.line,
            column: d.location.column,
            span: d.location.span.as_ref().map(|r| [r.start, r.end]),
        }
    }
}

/// One structural landmark or named anchor on the document's timeline.
/// Points (`keyframe`, `scene`, `step`, `cue`) carry `dur == 0`; `transition`
/// markers span `[t, t + dur]`.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct MarkerDto {
    /// Global time in seconds.
    pub t: f64,
    /// "keyframe" | "scene" | "transition" | "step" | "cue".
    pub kind: String,
    /// The public anchor name for a cue, qualified by scene in compositions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// One-based line of an authored keyframe in the editable entry file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// Span length in seconds (transitions only, else 0).
    pub dur: f64,
}

/// Result payload returned to JS from `load_source`.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct LoadResultDto {
    /// Whether a renderable document is now loaded (parse + build succeeded).
    pub ok: bool,
    /// Document duration in seconds (0.1 floor, mirroring the GUI).
    pub duration_s: f64,
    /// Scene dimensions in pixels (the canvas aspect should follow these).
    pub width: u32,
    pub height: u32,
    /// Engine feature bitmask, unioned with catalog requirements before
    /// the shell chooses a package. It is not a scene schema.
    pub required_features: u32,
    pub diagnostics: Vec<DiagnosticDto>,
    /// Resolved paths on missing-file failure; empty otherwise. Fetch each
    /// relative to the scene URL, register via `add_module`, retry `load_source`.
    pub missing_imports: Vec<String>,
    /// Time-sorted landmarks for scrubber marks and snapping.
    pub markers: Vec<MarkerDto>,
    /// Interactive pause points in seconds, sorted by time.
    pub pause_points: Vec<f64>,
    /// Numeric names declared in `config.runtime_inputs` for a single scene.
    /// Multi-scene documents do not expose runtime inputs in v1.
    pub runtime_inputs: Vec<String>,
}

/// Build-time override, equivalent to a repeatable CLI `--set NAME=VALUE`.
///
/// `value` is Animatix expression text (`320`, `"Q3 Revenue"`, `(1.0, 0.2, 0.3)`),
/// parsed by `animatix::timeline::build::defines`. `AmxPlayer::set_vars` renders
/// JS scalars such as `{ amp: 320, label: "Q3" }`; `AmxPlayer::vars` reads back
/// the rendered set.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct VarOverrideDto {
    /// Build-environment name. The scene's `let NAME = …` is its default; the
    /// override shadows that default (single-scene documents only).
    pub name: String,
    /// Expression text seeded into the build environment.
    pub value: String,
}

/// Counts actual GPU draws and ticks skipped before surface acquisition
/// because the canvas already holds the same frame.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct DedupStatsDto {
    pub drawn: u64,
    pub deduped: u64,
}
