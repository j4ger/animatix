//! `animatix audit` command: one build, one timeline evaluation, and one
//! optional GPU pass.

use std::path::PathBuf;

use clap::{Args as ClapArgs, ValueEnum};
use tracing::error;

use crate::build::SetArgs;
use crate::io_paths::{parse_time_literal, resolve_scene_input};
use crate::review::{
    AuditTier, Detail, FailOn, Policy, ReviewOptions, SampleSpec, parse_sample_spec, run_review,
};

/// Output format for `animatix audit`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum AuditFormat {
    #[default]
    Text,
    Brief,
    Json,
    Facts,
}

/// CLI argument bundle for `animatix audit`.
#[derive(ClapArgs, Debug)]
pub struct AuditArgs {
    /// Path to the .amx file or project directory
    #[arg(default_value = ".")]
    pub input: PathBuf,
    #[command(flatten)]
    pub set: SetArgs,
    /// Scope auditing to a single named scene in a multi-scene composition
    #[arg(long, value_name = "NAME")]
    pub scene: Option<String>,
    /// Output format: text, brief (compact LLM JSON), json, or facts (measured facts JSON)
    #[arg(long, value_enum, default_value_t = AuditFormat::Text)]
    pub format: AuditFormat,
    /// Rule policy profile
    #[arg(long, value_enum, default_value = "default")]
    pub policy: Policy,
    /// Sample times: auto, keyframes, events, or a frame count
    #[arg(long, default_value = "auto", value_parser = parse_sample_spec)]
    pub samples: SampleSpec,
    /// Upper bound on the automatic/regular sample grid
    #[arg(long, default_value_t = 24)]
    pub max_frames: usize,
    /// Audit tier: fast (structure only), visual (one GPU pass), or deep (visual plus paint probes)
    #[arg(long, value_enum, default_value = "visual")]
    pub tier: AuditTier,
    /// Opt-in directory for persistent rounds, receipts, snapshots, and state
    #[arg(long)]
    pub run_dir: Option<PathBuf>,
    /// Print full per-sample frame facts in text mode (summary by default)
    #[arg(long)]
    pub full: bool,
    /// Optional extra storyboard PNG
    #[arg(long)]
    pub storyboard: Option<PathBuf>,
    /// Exit policy: error, warning, or never
    #[arg(long, value_enum, default_value = "error")]
    pub fail_on: FailOn,
    /// Maximum number of brief anchors to report (default: 10)
    #[arg(long, default_value_t = 10)]
    pub anchors: usize,
    /// Include Info-level candidates in findings/brief
    #[arg(long, default_value_t = false)]
    pub candidates: bool,
    /// Optional directory for rendered issue frames
    #[arg(long)]
    pub evidence: Option<PathBuf>,
    /// Precise sample times (comma-separated, e.g. `0,1.5s,400ms`, overrides --samples)
    #[arg(long, value_delimiter = ',', value_parser = parse_time_literal)]
    pub at: Option<Vec<f64>>,
    /// Intended display width in pixels, using the authored frame aspect ratio
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    pub display_width: Option<u32>,
    /// Flag visible text bounds shorter than this at --display-width (default: 8, notes: 6)
    #[arg(long, requires = "display_width", value_parser = crate::review::types::parse_positive_text_height)]
    pub min_text_height: Option<f64>,
    /// Path to a previous audit JSON for delta analysis
    #[arg(long)]
    pub delta: Option<PathBuf>,
    /// Path to the audit budget JSON
    #[arg(long)]
    pub budget: Option<PathBuf>,
    /// Update the audit budget with current findings
    #[arg(long, requires = "budget")]
    pub update_budget: bool,
    /// Capture and verify exact frames from a JSON plan
    #[arg(long, value_name = "PLAN_JSON")]
    pub verify_frames: Option<PathBuf>,
}

fn emit_input_error(format: AuditFormat, message: &str) -> ! {
    match format {
        AuditFormat::Brief | AuditFormat::Json | AuditFormat::Facts => {
            let kind = match format {
                AuditFormat::Brief => "audit.brief",
                AuditFormat::Facts => "audit.facts",
                _ => "audit",
            };
            let envelope = serde_json::json!({
                "schema_version": 5,
                "kind": kind,
                "passed": false,
                "failed_stage": "input",
                "error": message,
            });
            println!("{envelope}");
        },
        AuditFormat::Text => {
            error!("audit could not run: {message}");
        },
    }
    std::process::exit(2);
}

/// Run one audit and own its exit code.
pub fn run(args: AuditArgs) {
    let AuditArgs {
        input,
        set,
        scene,
        format,
        policy,
        samples,
        max_frames,
        tier,
        run_dir,
        full,
        storyboard,
        fail_on,
        anchors,
        candidates,
        evidence,
        at,
        display_width,
        min_text_height,
        delta,
        budget,
        update_budget,
        verify_frames,
    } = args;

    let resolved_input = match resolve_scene_input(&input) {
        Ok(path) => path,
        Err(err) => emit_input_error(format, &err),
    };

    let facts_only = format == AuditFormat::Facts;
    let detail = if full { Detail::Full } else { Detail::Summary };
    let overrides = set.overrides();
    let options = ReviewOptions {
        scene,
        policy,
        samples,
        max_frames,
        tier,
        facts_only,
        detail,
        fail_on,
        times: at,
        display_width,
        min_text_height,
        anchors,
        candidates,
        delta,
        budget,
        update_budget,
        storyboard,
        run_dir,
        verify_frames,
    };
    let report =
        match run_review(&resolved_input, &overrides, &options, "audit", evidence.as_deref()) {
            Ok(report) => report,
            Err(e) => emit_input_error(format, &e),
        };

    match format {
        AuditFormat::Brief => {
            println!("{}", report.to_brief_json(options.anchors, options.candidates));
        },
        AuditFormat::Json | AuditFormat::Facts => {
            println!("{}", report.to_json(options.detail));
        },
        AuditFormat::Text => {
            report.print_text(options.detail, options.candidates);
        },
    }

    let code = report.exit_code(options.fail_on);
    if code != 0 {
        std::process::exit(code);
    }
}
