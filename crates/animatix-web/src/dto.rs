//! Serializable diagnostic shape crossing the wasm boundary to the JS shell.

use std::path::Path;

use animatix_i18n::{Language, diagnostics::diagnostic_message};
use animatix_syntax::diagnostics::{
    Diagnostic, DiagnosticLocation, DiagnosticPhase, DiagnosticSeverity,
};
use serde::Serialize;

/// A flattened, JSON-friendly diagnostic for the web editor.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct DiagnosticDto {
    /// "error" | "warning" | "info" | "hint".
    pub severity: String,
    /// "parse" | "build" | "render", shared with Studio.
    pub phase: &'static str,
    /// Source module if the location isn't in the editable entry document.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Kebab-case diagnostic code (e.g. "parse-error"), empty when unknown.
    pub code: String,
    pub message: String,
    /// Display texts from the same Fluent catalog as Studio.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub localized: Vec<LocalizedDiagnostic>,
    /// Named composition scene that produced this diagnostic.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    /// Subject the diagnostic refers to, when known.
    pub subject: Option<String>,
    /// 1-based source line, when known.
    pub line: Option<usize>,
    /// 1-based source column (character offset), when known.
    pub column: Option<usize>,
    /// End of the authored range, exclusive, in one-based character coordinates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_column: Option<usize>,
    /// Actor declaration that established the previous parent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_declaration: Option<DeclarationLocationDto>,
    /// Byte-offset range into the source text, when known.
    pub span: Option<[usize; 2]>,
}

/// Original source range for a related actor declaration.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct DeclarationLocationDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub end_line: Option<usize>,
    pub end_column: Option<usize>,
}

fn module_file(location: &DiagnosticLocation, entry: &Path) -> Option<String> {
    location
        .path
        .as_deref()
        .and_then(|path| crate::host::display_module_path(entry, path))
}

/// One available translation of a canonical diagnostic.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct LocalizedDiagnostic {
    /// IETF locale of this display text.
    pub locale: &'static str,
    /// Message formatted for display in this locale.
    pub message: String,
}

impl DiagnosticDto {
    pub fn from_diagnostic(d: &Diagnostic) -> Self {
        Self::from_diagnostic_for_entry(d, Path::new(crate::host::ENTRY_PATH))
    }

    pub fn from_diagnostic_for_entry(d: &Diagnostic, entry: &Path) -> Self {
        let severity = match d.severity {
            DiagnosticSeverity::Error => "error",
            DiagnosticSeverity::Warning => "warning",
            DiagnosticSeverity::Info => "info",
            DiagnosticSeverity::Hint => "hint",
        };
        let phase = match d.phase {
            DiagnosticPhase::Parse => "parse",
            DiagnosticPhase::Build => "build",
            DiagnosticPhase::Render => "render",
        };
        let localized = Language::ALL
            .into_iter()
            .filter_map(|language| {
                let message = diagnostic_message(language, d);
                (message != d.message).then(|| LocalizedDiagnostic {
                    locale: language.locale(),
                    message: message.into_owned(),
                })
            })
            .collect();
        Self {
            localized,
            severity: severity.to_string(),
            phase,
            file: module_file(&d.location, entry),
            code: d.code.to_string(),
            message: d.message.clone(),
            scene: d.scene.clone(),
            subject: d.location.subject.clone(),
            line: d.location.line,
            column: d.location.column,
            end_line: d.location.end_line,
            end_column: d.location.end_col,
            previous_declaration: d.previous_declaration.as_deref().map(|previous| {
                DeclarationLocationDto {
                    file: module_file(previous, entry),
                    line: previous.line,
                    column: previous.column,
                    end_line: previous.end_line,
                    end_column: previous.end_col,
                }
            }),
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
    /// Typed work-level parameter schema declared in `config.inputs` (single- and multi-scene).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub input_schema: Vec<WorkInputSpecDto>,
}

/// Untagged JSON-compatible default value for [`WorkInputSpecDto`] without linking `serde_json` into WASM.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(untagged)]
pub enum WorkInputDefaultDto {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<WorkInputDefaultDto>),
    Object(std::collections::BTreeMap<String, WorkInputDefaultDto>),
}

impl WorkInputDefaultDto {
    pub fn from_value(value: &animatix::timeline::Value) -> Option<Self> {
        use animatix::timeline::Value;
        match value {
            Value::Null => Some(Self::Null),
            Value::Bool(b) => Some(Self::Bool(*b)),
            Value::Num(n) if n.is_finite() => {
                if n.fract() == 0.0 && (*n >= i64::MIN as f64) && (*n <= i64::MAX as f64) {
                    Some(Self::Int(*n as i64))
                } else {
                    Some(Self::Float(*n))
                }
            },
            Value::Str(s) => Some(Self::Str(s.clone())),
            Value::Vec2([x, y]) => Some(Self::List(vec![Self::Float(*x), Self::Float(*y)])),
            Value::Vec3([x, y, z]) => {
                Some(Self::List(vec![Self::Float(*x), Self::Float(*y), Self::Float(*z)]))
            },
            Value::Vec4([x, y, z, w]) => Some(Self::List(vec![
                Self::Float(*x),
                Self::Float(*y),
                Self::Float(*z),
                Self::Float(*w),
            ])),
            Value::Color([r, g, b, a]) => {
                let to_u8 = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
                let (rb, gb, bb, ab) = (to_u8(*r), to_u8(*g), to_u8(*b), to_u8(*a));
                if ab == 255 {
                    Some(Self::Str(format!("#{rb:02x}{gb:02x}{bb:02x}")))
                } else {
                    Some(Self::Str(format!("#{rb:02x}{gb:02x}{bb:02x}{ab:02x}")))
                }
            },
            Value::List(items) => {
                items.iter().map(Self::from_value).collect::<Option<Vec<_>>>().map(Self::List)
            },
            Value::Object(_, fields) => {
                let mut map = std::collections::BTreeMap::new();
                for (k, v) in fields.iter() {
                    map.insert(k.clone(), Self::from_value(v)?);
                }
                Some(Self::Object(map))
            },
            _ => None,
        }
    }
}

/// One typed work-level parameter declared in `config { inputs: { ... } }`.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct WorkInputSpecDto {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<WorkInputDefaultDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl WorkInputSpecDto {
    pub fn from_spec(spec: &animatix::timeline::InputSpec) -> Self {
        Self {
            name: spec.name.clone(),
            ty: spec.ty.as_str().to_string(),
            default: spec.default.as_ref().and_then(WorkInputDefaultDto::from_value),
            min: spec.min,
            max: spec.max,
            options: spec.options.clone(),
            description: spec.description.clone(),
        }
    }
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
