//! `animatix audit` command: render-free structural review by default, with
//! an optional GPU pixel tier and optional storyboard emission.

use std::path::PathBuf;

use clap::Args as ClapArgs;
use tracing::error;

use crate::diagnostics::OutputFormat;
use crate::extensions::CliExtensions;
use crate::review::{
    Detail, FailOn, Policy, RenderMode, ReviewOptions, SampleSpec, parse_sample_spec, run_review,
};

/// CLI argument bundle for `animatix audit`.
#[derive(ClapArgs, Debug)]
pub(crate) struct AuditArgs {
    /// Path to the .amx file
    pub(crate) input: PathBuf,
    /// Override a build-time variable: `--set NAME=VALUE` (repeatable)
    #[arg(long = "set", value_parser = crate::build::parse_set_pair)]
    pub(crate) set: Vec<(String, String)>,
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
    /// Render tier: auto, always, or never
    #[arg(long, value_enum, default_value = "auto")]
    pub(crate) render: RenderMode,
    /// Report detail: summary or full text (JSON is always complete)
    #[arg(long, value_enum, default_value = "summary")]
    pub(crate) detail: Detail,
    /// Optional storyboard PNG to render after the review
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
        render,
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
    } = args;
    let options = ReviewOptions {
        policy,
        samples,
        max_frames,
        render,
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
    };
    let report =
        match run_review(&input, &set, extensions, &options, "audit", brief, evidence.as_deref()) {
            Ok(report) => report,
            Err(e) => {
                error!("audit could not run: {e}");
                std::process::exit(2);
            },
        };

    if let Some(path) = storyboard {
        let sample_times = report.sample_times_s.clone();
        match crate::commands::storyboard::render_storyboard(
            &input,
            crate::commands::storyboard::Sampling::Auto,
            &set,
            None,
            None,
            None,
            1536,
            0.005,
            false,
            sample_times.len().max(2),
            false,
            Some(path.clone()),
            extensions,
        ) {
            Ok((output, frames)) => {
                if format == OutputFormat::Text {
                    println!("Storyboard saved to {} ({} frames)", output.display(), frames);
                }
            },
            Err(e) => {
                error!("audit could not render storyboard: {e}");
                std::process::exit(2);
            },
        }
    }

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

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::AuditArgs;

    #[derive(Parser)]
    struct AuditParser {
        #[command(flatten)]
        args: AuditArgs,
    }

    #[test]
    fn audit_args_parse_all_documented_flags() {
        let parsed = AuditParser::try_parse_from([
            "audit",
            "demo.amx",
            "--format",
            "json",
            "--policy",
            "site",
            "--samples",
            "8",
            "--max-frames",
            "8",
            "--render",
            "never",
            "--detail",
            "full",
            "--storyboard",
            "board.png",
            "--frames-dir",
            "frames",
            "--fail-on",
            "warning",
            "--brief",
            "--evidence",
            "evidence",
            "--set",
            "answer=42",
        ])
        .expect("audit arguments must parse");
        assert_eq!(parsed.args.samples, crate::review::SampleSpec::Count(8));
        assert_eq!(parsed.args.render, crate::review::RenderMode::Never);
        assert_eq!(parsed.args.fail_on, crate::review::FailOn::Warning);
        assert_eq!(parsed.args.max_frames, 8);
        assert!(parsed.args.brief);
        assert_eq!(parsed.args.evidence, Some(std::path::PathBuf::from("evidence")));
        assert_eq!(parsed.args.set, vec![("answer".to_string(), "42".to_string())]);
    }

    #[test]
    fn audit_args_reject_unknown_sample_mode() {
        assert!(AuditParser::try_parse_from(["audit", "demo.amx", "--samples", "bogus"]).is_err());
    }
}
