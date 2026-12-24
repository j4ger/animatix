//! Workspace developer tooling, invoked as `cargo xtask <command>`.
//!
//! Baseline snapshot generation and comparison keep their full visual-review
//! behavior here rather than in the public `animatix` CLI.

use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

mod baseline;
mod baseline_regions;
mod cpu_budget;
mod gpu_budget;
mod sync_docs;
mod sync_theme;

#[derive(Parser, Debug)]
#[command(name = "xtask", about = "Animatix workspace developer tooling")]
struct Args {
    /// Increase verbosity (-v for debug, -vv for trace)
    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Generate or compare visual regression snapshots.
    Baseline(baseline::BaselineArgs),
    /// Verify or update deterministic CPU build/eval budgets and Dual-Rail VM lowering invariants.
    CpuBudget(cpu_budget::CpuBudgetArgs),
    /// Verify or update deterministic `FrameGpuCounters` GPU budgets via `NoopHarness`.
    GpuBudget(gpu_budget::GpuBudgetArgs),
    /// Generate or verify Markdown reference tables and Web API reference JSON from Rust descriptors.
    SyncDocs(sync_docs::SyncDocsArgs),
    /// Generate or verify Web CSS tokens from `crates/animatix-gui/src/app/design_tokens/editor-theme.json`.
    SyncTheme(sync_theme::SyncThemeArgs),
}

fn main() {
    let args = Args::parse();
    let filter = match args.verbose {
        0 => EnvFilter::new("warn"),
        1 => EnvFilter::new("info"),
        _ => EnvFilter::new("trace"),
    };
    let filter = std::env::var("RUST_LOG").map(EnvFilter::new).unwrap_or(filter);
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    match args.command {
        Command::Baseline(baseline) => baseline::run(baseline),
        Command::CpuBudget(cpu_budget) => cpu_budget::run(cpu_budget),
        Command::GpuBudget(gpu_budget) => gpu_budget::run(gpu_budget),
        Command::SyncDocs(sync_docs) => sync_docs::run(sync_docs),
        Command::SyncTheme(sync_theme) => sync_theme::run(sync_theme),
    }
}
