//! `animatix doctor` command: capability report and managed FFmpeg setup.

use std::io::{self, IsTerminal, Write};
use std::path::Path;

use animatix_render::delivery::{DoctorCheck, DoctorReport, doctor_report};
use animatix_render::encode::ffmpeg_download::{
    DownloadPhase, DownloadProgress, FfmpegDownloadSpec, current_platform_spec,
    install_managed_ffmpeg, remove_managed_ffmpeg,
};
use animatix_render::encode::ffmpeg_sidecar::{
    FfmpegSource, managed_cache_path_default, missing_ffmpeg_message, probe_capabilities,
    resolve_ffmpeg,
};
use clap::Args as ClapArgs;

use crate::diagnostics::OutputFormat;

/// CLI argument bundle for `animatix doctor`.
#[derive(ClapArgs, Debug)]
pub struct DoctorArgs {
    /// Output format (text or json)
    #[arg(long, value_enum, default_value = "text")]
    pub format: OutputFormat,

    /// Install the managed FFmpeg sidecar binary if no FFmpeg is available
    #[arg(long, conflicts_with = "remove")]
    pub install: bool,

    /// Re-download the managed FFmpeg binary even if FFmpeg is already available
    #[arg(long, conflicts_with = "remove")]
    pub reinstall: bool,

    /// Remove the Animatix-managed FFmpeg binary from the user cache
    #[arg(long, conflicts_with_all = ["install", "reinstall"])]
    pub remove: bool,

    /// Skip interactive confirmation prompt (required in non-interactive shells)
    #[arg(short = 'y', long)]
    pub yes: bool,
}

/// Run the doctor (or managed FFmpeg install/reinstall/remove) and return whether it succeeded.
pub fn run(args: DoctorArgs) -> bool {
    if args.install || args.reinstall || args.remove {
        if let Err(err) = run_ffmpeg_manage(args.reinstall, args.remove, args.yes) {
            tracing::error!("{err}");
            return false;
        }
        return true;
    }

    let report = doctor_report();
    match args.format {
        OutputFormat::Text => print_text(&report),
        OutputFormat::Json => println!("{}", report_json(&report)),
    }
    report.ok
}

fn run_ffmpeg_manage(reinstall: bool, remove: bool, yes: bool) -> Result<(), String> {
    let dest = managed_cache_path_default().ok_or_else(|| {
        "could not determine managed cache directory (HOME / USERPROFILE / XDG_DATA_HOME is unset)"
            .to_string()
    })?;

    if remove {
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

    if !reinstall && let Ok(bin) = resolve_ffmpeg() {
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
    if !yes {
        if !is_interactive() {
            return Err(format!(
                "refusing to download FFmpeg {} ({}) in a non-interactive shell without --yes.\nRun `animatix doctor --install --yes` to confirm.",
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

/// Check that FFmpeg is available before `animatix render` video export starts.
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

fn print_text(report: &DoctorReport) {
    for check in &report.checks {
        match (check.ok, check.optional, &check.detail) {
            (true, _, Some(detail)) => println!("OK      {}: {detail}", check.name),
            (true, _, None) => println!("OK      {}", check.name),
            (false, true, Some(detail)) => println!("SKIP    {}: {detail}", check.name),
            (false, true, None) => println!("SKIP    {}", check.name),
            (false, false, Some(detail)) => println!("MISSING {}: {detail}", check.name),
            (false, false, None) => println!("MISSING {}", check.name),
        }
    }
    println!(
        "Environment: {}/{} • video={} • gpu={}",
        report.environment.os,
        report.environment.arch,
        if report.environment.video_feature {
            "enabled"
        } else {
            "disabled"
        },
        report.environment.gpu_backend,
    );
}

fn report_json(report: &DoctorReport) -> serde_json::Value {
    serde_json::json!({
        "schema_version": 1,
        "kind": "doctor",
        "ok": report.ok,
        "environment": {
            "os": report.environment.os,
            "arch": report.environment.arch,
            "video_feature": report.environment.video_feature,
            "gpu_backend": report.environment.gpu_backend,
        },
        "checks": report.checks.iter().map(check_json).collect::<Vec<_>>(),
    })
}

fn check_json(check: &DoctorCheck) -> serde_json::Value {
    serde_json::json!({
        "id": check.id,
        "name": check.name,
        "ok": check.ok,
        "optional": check.optional,
        "detail": check.detail,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_report_has_a_stable_versioned_schema() {
        let report = DoctorReport {
            ok: false,
            environment: animatix_render::delivery::DoctorEnvironment {
                os: "linux",
                arch: "x86_64",
                video_feature: true,
                gpu_backend: "vulkan".to_string(),
            },
            checks: vec![DoctorCheck {
                id: "gpu",
                name: "GPU preview and rendering",
                ok: false,
                optional: false,
                detail: Some("no adapter".to_string()),
            }],
        };
        let value = report_json(&report);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["kind"], "doctor");
        assert_eq!(value["ok"], false);
        assert_eq!(value["environment"]["gpu_backend"], "vulkan");
        assert_eq!(value["environment"]["video_feature"], true);
        assert_eq!(value["checks"][0]["id"], "gpu");
        assert_eq!(value["checks"][0]["ok"], false);
        assert_eq!(value["checks"][0]["optional"], false);
        assert_eq!(value["checks"][0]["detail"], "no adapter");
    }
}
