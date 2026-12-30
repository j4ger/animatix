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
    /// Skip GPU rendering and run static structural checks only
    #[arg(long, conflicts_with = "deep")]
    pub no_gpu: bool,
    /// Include deep GPU paint-attribution probes (actor ink/reveal and text occlusion)
    #[arg(long, conflicts_with = "no_gpu")]
    pub deep: bool,
    /// Precise sample times (comma-separated, e.g. `0,1.5s,400ms`, overrides --samples)
    #[arg(long, value_delimiter = ',', value_parser = parse_time_literal)]
    pub at: Option<Vec<f64>>,

    /// Rule policy profile
    #[arg(
        long,
        value_enum,
        default_value = "default",
        help_heading = "Advanced / CI"
    )]
    pub policy: Policy,
    /// Exit policy: error, warning, or never
    #[arg(
        long,
        value_enum,
        default_value = "error",
        help_heading = "Advanced / CI"
    )]
    pub fail_on: FailOn,
    /// Opt-in directory for persistent rounds, receipts, snapshots, and state
    #[arg(long, help_heading = "Advanced / CI")]
    pub run_dir: Option<PathBuf>,
    /// Capture and verify exact frames from a JSON plan
    #[arg(long, value_name = "PLAN_JSON", help_heading = "Advanced / CI")]
    pub verify_frames: Option<PathBuf>,
    /// Optional directory for rendered issue frames
    #[arg(long, help_heading = "Advanced / CI")]
    pub evidence: Option<PathBuf>,
    /// Sample times: auto, keyframes, events, or a frame count
    #[arg(long, default_value = "auto", value_parser = parse_sample_spec, help_heading = "Advanced / CI")]
    pub samples: SampleSpec,
    /// Upper bound on the automatic/regular sample grid
    #[arg(long, default_value_t = 24, help_heading = "Advanced / CI")]
    pub max_frames: usize,
    /// Intended display width in pixels, using the authored frame aspect ratio (default: 960)
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..), help_heading = "Advanced / CI")]
    pub display_width: Option<u32>,
    /// Optional extra storyboard PNG
    #[arg(long, help_heading = "Advanced / CI")]
    pub storyboard: Option<PathBuf>,
    /// Include Info-level candidates in findings/brief
    #[arg(long, default_value_t = false, help_heading = "Advanced / CI")]
    pub candidates: bool,
    /// Print full per-sample frame facts in text mode and expand brief anchors
    #[arg(long, help_heading = "Advanced / CI")]
    pub full: bool,

    /// Path to a previous audit JSON for delta analysis
    #[arg(long, hide = true)]
    pub delta: Option<PathBuf>,
    /// Path to the audit budget JSON
    #[arg(long, hide = true)]
    pub budget: Option<PathBuf>,
    /// Update the audit budget with current findings
    #[arg(long, requires = "budget", hide = true)]
    pub update_budget: bool,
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
        no_gpu,
        deep,
        at,
        policy,
        fail_on,
        run_dir,
        verify_frames,
        evidence,
        samples,
        max_frames,
        display_width,
        storyboard,
        candidates,
        full,
        delta,
        budget,
        update_budget,
    } = args;

    let resolved_input = match resolve_scene_input(&input) {
        Ok(path) => path,
        Err(err) => emit_input_error(format, &err),
    };

    let tier = if no_gpu {
        AuditTier::Fast
    } else if deep {
        AuditTier::Deep
    } else {
        AuditTier::Visual
    };
    let facts_only = format == AuditFormat::Facts;
    let detail = if full { Detail::Full } else { Detail::Summary };
    let anchors = if full { usize::MAX } else { 10 };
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
        min_text_height: None,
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
