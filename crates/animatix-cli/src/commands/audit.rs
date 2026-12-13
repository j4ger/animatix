//! `animatix audit` command: one build, one timeline evaluation, and one
//! optional GPU pass. The run directory records every non-overwriting round.

use std::path::PathBuf;

use clap::Args as ClapArgs;
use tracing::error;

use crate::build::SetArgs;
use crate::diagnostics::OutputFormat;
use crate::extensions::CliExtensions;
use crate::review::{
    AuditTier, Detail, FailOn, Policy, ReviewOptions, SampleSpec, parse_sample_spec, run_review,
};

/// CLI argument bundle for `animatix audit`.
#[derive(ClapArgs, Debug)]
pub(crate) struct AuditArgs {
    /// Path to the .amx file
    pub(crate) input: PathBuf,
    #[command(flatten)]
    pub(crate) set: SetArgs,
    /// Output format (text or json)
    #[arg(long, default_value = "text")]
    pub(crate) format: OutputFormat,
    /// Rule policy profile
    #[arg(long, value_enum, default_value = "default")]
    pub(crate) policy: Policy,
    /// Sample times: auto, keyframes, or a frame count
    #[arg(long, default_value = "auto", value_parser = parse_sample_spec)]
    pub(crate) samples: SampleSpec,
    /// Upper bound on the automatic/regular sample grid
    #[arg(long, default_value_t = 24)]
    pub(crate) max_frames: usize,
    /// Audit tier: fast (structure only), visual (one GPU pass), or deep
    /// (visual plus paint probes)
    #[arg(long, value_enum, default_value = "visual")]
    pub(crate) tier: AuditTier,
    /// Emit measured facts without evaluating audit rules
    #[arg(long)]
    pub(crate) facts_only: bool,
    /// Directory for this run's rounds, receipts, snapshots, and state
    #[arg(long)]
    pub(crate) run_dir: Option<PathBuf>,
    /// Suppress creating a run directory (`.animatix-runs/`)
    #[arg(long, conflicts_with = "run_dir")]
    pub(crate) no_run_dir: bool,
    /// Report detail: summary or full text (JSON is always complete)
    #[arg(long, value_enum, default_value = "summary")]
    pub(crate) detail: Detail,
    /// Optional extra storyboard PNG; the run directory always gets its own copy
    #[arg(long)]
    pub(crate) storyboard: Option<PathBuf>,
    /// Optional directory for rendered review PNG samples
    #[arg(long)]
    pub(crate) frames_dir: Option<PathBuf>,
    /// Exit policy: error, warning, or never
    #[arg(long, value_enum, default_value = "error")]
    pub(crate) fail_on: FailOn,
    /// Emit a compact JSON brief for an LLM repair loop
    #[arg(long)]
    pub(crate) brief: bool,
    /// Maximum number of brief anchors to report (default: 10)
    #[arg(long, default_value_t = 10)]
    pub(crate) anchors: usize,
    /// Include Info-level candidates in findings/brief
    #[arg(long, default_value_t = false)]
    pub(crate) candidates: bool,
    /// Optional directory for rendered issue frames
    #[arg(long)]
    pub(crate) evidence: Option<PathBuf>,
    /// Precise sample times in seconds (comma-separated, overrides --samples)
    #[arg(long, value_delimiter = ',')]
    pub(crate) times: Option<Vec<f64>>,
    /// Intended display width in pixels, using the authored frame aspect ratio
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    pub(crate) display_width: Option<u32>,
    /// Flag visible text bounds shorter than this at --display-width (default: 8, notes: 6)
    #[arg(long, requires = "display_width", value_parser = crate::review::types::parse_positive_text_height)]
    pub(crate) min_text_height: Option<f64>,
    /// Path to a previous audit JSON for delta analysis
    #[arg(long)]
    pub(crate) delta: Option<PathBuf>,
    /// Path to the audit budget JSON
    #[arg(long)]
    pub(crate) budget: Option<PathBuf>,
    /// Update the audit budget with current findings
    #[arg(long, requires = "budget")]
    pub(crate) update_budget: bool,
    /// Capture and verify exact frames from a JSON plan
    #[arg(long, value_name = "PLAN_JSON")]
    pub(crate) verify_frames: Option<PathBuf>,
}

/// Run one audit and own its exit code.
pub(crate) fn run(args: AuditArgs, extensions: &CliExtensions) {
    let AuditArgs {
        input,
        set,
        format,
        policy,
        samples,
        max_frames,
        tier,
        facts_only,
        run_dir,
        no_run_dir,
        detail,
        storyboard,
        frames_dir,
        fail_on,
        brief,
        anchors,
        candidates,
        evidence,
        times,
        display_width,
        min_text_height,
        delta,
        budget,
        update_budget,
        verify_frames,
    } = args;
    let defines = set.overrides();
    let options = ReviewOptions {
        policy,
        samples,
        max_frames,
        tier,
        facts_only,
        detail,
        fail_on,
        frames_dir,
        times,
        display_width,
        min_text_height,
        anchors,
        candidates,
        delta,
        budget,
        update_budget,
        storyboard,
        run_dir,
        no_run_dir,
        verify_frames,
    };
    let report = match run_review(
        &input,
        &defines,
        extensions,
        &options,
        "audit",
        brief,
        evidence.as_deref(),
    ) {
        Ok(report) => report,
        Err(e) => {
            if brief || format == OutputFormat::Json {
                let kind = if brief {
                    "audit.brief"
                } else if options.facts_only {
                    "audit.facts"
                } else {
                    "audit"
                };
                let envelope = serde_json::json!({
                    "schema_version": 5,
                    "kind": kind,
                    "passed": false,
                    "failed_stage": "input",
                    "error": e.to_string(),
                });
                println!("{envelope}");
            } else {
                error!("audit could not run: {e}");
            }
            std::process::exit(2);
        },
    };

    if brief {
        println!("{}", report.to_brief_json(options.anchors, options.candidates));
    } else {
        match format {
            OutputFormat::Json => println!("{}", report.to_json(options.detail)),
            OutputFormat::Text => report.print_text(options.detail, options.candidates),
        }
    }

    let code = report.exit_code(options.fail_on);
    if code != 0 {
        std::process::exit(code);
    }
}
