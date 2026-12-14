//! `animatix setup` command: managed runtime dependency setup (starting with
//! the pinned FFmpeg sidecar binary).

use std::io::{self, IsTerminal, Write};
use std::path::Path;

use animatix_render::encode::ffmpeg_download::{
    DownloadPhase, DownloadProgress, FfmpegDownloadSpec, current_platform_spec,
    install_managed_ffmpeg, remove_managed_ffmpeg,
};
use animatix_render::encode::ffmpeg_sidecar::{
    FfmpegSource, managed_cache_path_default, missing_ffmpeg_message, probe_capabilities,
    resolve_ffmpeg,
};
use clap::{Args as ClapArgs, Subcommand};

/// CLI argument bundle for `animatix setup`.
#[derive(ClapArgs, Debug)]
pub struct SetupArgs {
    #[command(subcommand)]
    pub target: SetupTarget,
}

#[derive(Subcommand, Debug)]
pub enum SetupTarget {
    /// Download, inspect, or remove the Animatix-managed FFmpeg sidecar binary
    Ffmpeg(SetupFfmpegArgs),
}

#[derive(ClapArgs, Debug)]
pub struct SetupFfmpegArgs {
    /// Skip interactive confirmation prompt (required in non-interactive shells)
    #[arg(short = 'y', long)]
    pub yes: bool,

    /// Re-download the managed FFmpeg binary even if FFmpeg is already available
    #[arg(long)]
    pub reinstall: bool,

    /// Remove the Animatix-managed FFmpeg binary from the user cache
    #[arg(long, conflicts_with = "reinstall")]
    pub remove: bool,

    /// Show current FFmpeg resolution status without modifying anything
    #[arg(long, conflicts_with_all = ["reinstall", "remove"])]
    pub status: bool,
}

/// Dispatch `animatix setup`. Returns `Ok(())` on success or an error string.
pub fn run(args: SetupArgs) -> Result<(), String> {
    match args.target {
        SetupTarget::Ffmpeg(ffmpeg_args) => run_ffmpeg(ffmpeg_args),
    }
}

fn run_ffmpeg(args: SetupFfmpegArgs) -> Result<(), String> {
    let dest = managed_cache_path_default().ok_or_else(|| {
        "could not determine managed cache directory (HOME / USERPROFILE / XDG_DATA_HOME is unset)"
            .to_string()
    })?;

    if args.status {
        print_status(&dest);
        return Ok(());
    }

    if args.remove {
        return match remove_managed_ffmpeg(&dest) {
            Ok(true) => {
                println!("Removed managed FFmpeg at {}", dest.display());
                Ok(())
            },
            Ok(false) => {
                println!("No managed FFmpeg installed at {}", dest.display());
                Ok(())
            },
            Err(err) => {
                Err(format!("failed to remove managed FFmpeg at {}: {err}", dest.display()))
            },
        };
    }

    if !args.reinstall
        && let Ok(bin) = resolve_ffmpeg()
    {
        let version = probe_capabilities(&bin)
            .map(|caps| caps.version_line)
            .unwrap_or_else(|_| "unknown version".to_string());
        println!(
            "FFmpeg is already available ({}, {}): {}",
            bin.source,
            bin.path.display(),
            version
        );
        if bin.source != FfmpegSource::ManagedCache {
            println!("Pass --reinstall to also install a managed copy at {}.", dest.display());
        }
        return Ok(());
    }

    let spec = current_platform_spec().map_err(|err| err.to_string())?;
    if !args.yes {
        if !is_interactive() {
            return Err(format!(
                "refusing to download FFmpeg {} ({}) in a non-interactive shell without --yes.\nRun `animatix setup ffmpeg --yes` to confirm.",
                spec.version,
                format_mib(spec.size_bytes),
            ));
        }
        if !prompt_user_consent(&spec, &dest)? {
            println!("Cancelled FFmpeg download.");
            return Ok(());
        }
    }

    perform_install(&spec, &dest)?;
    Ok(())
}

/// Check that FFmpeg is available before `animatix render video` starts.
///
/// If FFmpeg is missing and the CLI is attached to an interactive terminal,
/// offers to download the pinned managed FFmpeg binary right away so the
/// render can proceed seamlessly. In non-interactive shells, fails fast with
/// an actionable installation hint.
pub fn ensure_ffmpeg_for_render() -> Result<(), String> {
    if resolve_ffmpeg().is_ok() {
        return Ok(());
    }

    if !is_interactive() {
        return Err(missing_ffmpeg_message());
    }

    let spec = match current_platform_spec() {
        Ok(spec) => spec,
        Err(_) => return Err(missing_ffmpeg_message()),
    };
    let Some(dest) = managed_cache_path_default() else {
        return Err(missing_ffmpeg_message());
    };

    eprintln!("FFmpeg is required for video export, but no `ffmpeg` binary was found.");
    if !prompt_user_consent(&spec, &dest)? {
        return Err(missing_ffmpeg_message());
    }

    perform_install(&spec, &dest)?;
    Ok(())
}

fn print_status(managed_dest: &Path) {
    match resolve_ffmpeg() {
        Ok(bin) => {
            let caps = probe_capabilities(&bin);
            println!("Active FFmpeg:  {} ({})", bin.path.display(), bin.source);
            match caps {
                Ok(c) => {
                    println!("Version:        {}", c.version_line);
                    let mp4 = c.best_mp4_software_encoder().unwrap_or("none");
                    let vp9 = c.best_vp9_encoder().unwrap_or("none");
                    println!("Encoders:       mp4={mp4}, webm={vp9}");
                },
                Err(err) => println!("Probe error:    {err}"),
            }
        },
        Err(err) => {
            println!("Active FFmpeg:  missing");
            println!("Hint:           {err}");
        },
    }
    println!(
        "Managed cache:  {} ({})",
        managed_dest.display(),
        if managed_dest.is_file() {
            "installed"
        } else {
            "not installed"
        }
    );
}

fn prompt_user_consent(spec: &FfmpegDownloadSpec, dest: &Path) -> Result<bool, String> {
    eprintln!("  Version:  FFmpeg {} ({}, {})", spec.version, spec.license, spec.provider);
    eprintln!("  Size:     {}", format_mib(spec.size_bytes));
    eprintln!("  Install:  {}", dest.display());
    eprint!("Download and install managed FFmpeg now? [Y/n] ");
    io::stderr().flush().map_err(|err| err.to_string())?;

    let mut input = String::new();
    io::stdin()
        .read_line(&mut input)
        .map_err(|err| format!("failed to read confirmation from stdin: {err}"))?;
    let trimmed = input.trim().to_ascii_lowercase();
    Ok(trimmed.is_empty() || trimmed == "y" || trimmed == "yes")
}

fn perform_install(spec: &FfmpegDownloadSpec, dest: &Path) -> Result<(), String> {
    let interactive_stderr = io::stderr().is_terminal();
    let mut last_phase = None;

    install_managed_ffmpeg(spec, dest, None, |progress| {
        render_progress(spec, progress, interactive_stderr, &mut last_phase);
    })
    .map_err(|err| err.to_string())?;

    if interactive_stderr {
        eprintln!();
    }

    // Verify the newly installed binary immediately so the user sees encoder readiness.
    let bin = resolve_ffmpeg()?;
    let caps = probe_capabilities(&bin)?;
    let mp4 = caps.best_mp4_software_encoder().unwrap_or("none");
    eprintln!(
        "Installed FFmpeg {} to {} (source={}, mp4_encoder={mp4})",
        spec.version,
        dest.display(),
        bin.source
    );
    Ok(())
}

fn render_progress(
    spec: &FfmpegDownloadSpec,
    progress: DownloadProgress,
    interactive_stderr: bool,
    last_phase: &mut Option<DownloadPhase>,
) {
    let phase_changed = *last_phase != Some(progress.phase);
    *last_phase = Some(progress.phase);

    match progress.phase {
        DownloadPhase::Downloading => {
            if interactive_stderr {
                if let Some(total) = progress.total_bytes
                    && total > 0
                {
                    let pct = (progress.downloaded_bytes.saturating_mul(100) / total).min(100);
                    eprint!(
                        "\rDownloading FFmpeg {}... {} / {} ({pct}%)   ",
                        spec.version,
                        format_mib(progress.downloaded_bytes),
                        format_mib(total),
                    );
                } else {
                    eprint!(
                        "\rDownloading FFmpeg {}... {}   ",
                        spec.version,
                        format_mib(progress.downloaded_bytes),
                    );
                }
                let _ = io::stderr().flush();
            } else if phase_changed {
                eprintln!(
                    "Downloading FFmpeg {} ({})...",
                    spec.version,
                    format_mib(spec.size_bytes)
                );
            }
        },
        DownloadPhase::Verifying => {
            if interactive_stderr {
                eprint!("\rVerifying SHA-256 checksum...                      ");
                let _ = io::stderr().flush();
            } else if phase_changed {
                eprintln!("Verifying SHA-256 checksum...");
            }
        },
        DownloadPhase::Extracting => {
            if interactive_stderr {
                eprint!("\rExtracting {}...                                   ", spec.binary_name);
                let _ = io::stderr().flush();
            } else if phase_changed {
                eprintln!("Extracting {}...", spec.binary_name);
            }
        },
        DownloadPhase::Installing => {
            if interactive_stderr {
                eprint!("\rInstalling managed FFmpeg...                       ");
                let _ = io::stderr().flush();
            } else if phase_changed {
                eprintln!("Installing managed FFmpeg...");
            }
        },
    }
}

fn is_interactive() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

fn format_mib(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}
