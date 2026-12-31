use std::fs::OpenOptions;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use animatix_cli::commands;
use animatix_cli::commands::mcp::McpClient;
use animatix_cli::io_paths;
use clap::{Parser as ClapParser, Subcommand, ValueEnum};
use tracing::error;
use tracing_subscriber::EnvFilter;

#[cfg(test)]
mod tests;

fn cli_version() -> &'static str {
    static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VERSION
        .get_or_init(|| match option_env!("ANIMATIX_GIT_SHA") {
            Some(sha) if !sha.is_empty() => format!("{} ({})", env!("CARGO_PKG_VERSION"), sha),
            _ => env!("CARGO_PKG_VERSION").to_string(),
        })
        .as_str()
}

/// Optional coding-agent preset for `animatix init --agent <...>`.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
enum InitAgent {
    /// Claude Code (`.agents/skills/` + `.claude/skills/` + `.mcp.json`).
    Claude,
    /// Cursor (`.agents/skills/` + `.cursor/mcp.json`).
    Cursor,
    /// VS Code GitHub Copilot (`.agents/skills/` + `.vscode/mcp.json`).
    Vscode,
    /// Windsurf (`.agents/skills/` + `.windsurf/mcp.json`).
    Windsurf,
    /// Gemini CLI (`.agents/skills/` + `.gemini/settings.json`).
    Gemini,
    /// OpenAI Codex CLI (`.agents/skills/` + `.codex/config.toml`).
    Codex,
    /// Install both `.agents/skills/` and `.claude/skills/` (plus `.mcp.json` when `--with-mcp` is set).
    All,
}

impl InitAgent {
    const fn mcp_client(self) -> McpClient {
        match self {
            Self::Claude | Self::All => McpClient::Claude,
            Self::Cursor => McpClient::Cursor,
            Self::Vscode => McpClient::Vscode,
            Self::Windsurf => McpClient::Windsurf,
            Self::Gemini => McpClient::Gemini,
            Self::Codex => McpClient::Codex,
        }
    }
}

#[derive(ClapParser, Debug)]
#[command(
    author,
    version = cli_version(),
    about,
    long_about = "Animatix CLI Tool",
    disable_help_subcommand = true
)]
struct Args {
    /// Suppress non-error progress and summary output
    #[arg(short, long, global = true)]
    quiet: bool,

    /// Increase verbosity (-v for debug, -vv for trace)
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    verbose: u8,

    /// Suppress ANSI color codes in output
    #[arg(long, global = true)]
    no_color: bool,

    #[command(subcommand)]
    command: Commands,
}

fn template_ids() -> [&'static str; animatix_render::delivery::ProjectTemplate::ALL.len()] {
    animatix_render::delivery::ProjectTemplate::ALL.map(|template| template.id())
}

fn parse_template_name(raw: &str) -> Result<String, String> {
    raw.parse::<animatix_render::delivery::ProjectTemplate>()
        .map(|_| raw.to_string())
        .map_err(|_| {
            format!("unknown template '{raw}'; expected one of: {}", template_ids().join(", "))
        })
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Create a starter project in a new or empty directory, or scaffold from a Markdown script.
    Init {
        #[arg(default_value = ".")]
        directory: PathBuf,
        /// Starter project to copy (`minimal`, `article`, `explainer`, `code`, `algorithm`, `derivation`, `architecture`, `metrics`, `mechanism-3d`, `narrated`, `launch`, `shorts`, `square`).
        #[arg(long, default_value = "minimal", conflicts_with = "from", value_parser = parse_template_name)]
        template: String,
        /// Markdown script with `# SceneName` headings and optional `[marker]` anchors to scaffold (generates `chapters/*.json` + offline stub `chapters/*.speech.json` so `check`/`audit` work before TTS).
        #[arg(long, value_name = "SCRIPT_MD", conflicts_with = "template")]
        from: Option<PathBuf>,
        /// Theme name (built-in: `studio`, `paper`, `chalk`, `blueprint`, `print-neutral`; or a custom theme) to write into `config { ... }`.
        #[arg(long, value_name = "NAME")]
        theme: Option<String>,
        /// Appearance mode to write into `config { ... }`.
        #[arg(long, value_parser = ["dark", "light", "auto"])]
        appearance: Option<String>,
        /// Also install embedded AI Agent Skills into the new project directory.
        #[arg(long)]
        skills: bool,
        /// Also write the project MCP server configuration file.
        #[arg(long)]
        with_mcp: bool,
        /// Configure both Agent Skills and MCP for a specific coding agent (`claude`, `cursor`, `vscode`, `windsurf`, `gemini`, `codex`, or `all`).
        #[arg(long, value_enum)]
        agent: Option<InitAgent>,
    },
    /// Copy a built-in `std/*` module into the project for local customization.
    Eject {
        /// Standard library module name (e.g. `std/layout`, `std/diagram`, `std/media`, `std/fx`).
        module: String,
        /// Output file path (defaults to `./<module_stem>.amx`).
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Diagnose GPU, font, audio muxing, and video encoder availability, or manage FFmpeg.
    Doctor(commands::doctor::DoctorArgs),
    /// Format .amx files in-place (always 2-space indentation)
    Fmt {
        /// Files or directories to format (default: current directory)
        #[arg(default_value = ".")]
        paths: Vec<PathBuf>,

        /// Check formatting without modifying files (exit 1 if not formatted)
        #[arg(long)]
        check: bool,
    },
    /// Parse, analyze, and typecheck .amx files or directories (zero-GPU)
    Check(commands::check::CheckArgs),
    /// Automatically audit a scene for layout, visibility, timing and ink defects
    Audit(Box<commands::audit::AuditArgs>),
    /// Render a storyboard contact sheet, beat plan, animatic, or interactive HTML review
    Storyboard(commands::storyboard::StoryboardArgs),
    /// Render a scene to video, image, GIF, HTML embed, subtitles, audio, or frame sequence
    Render(Box<commands::render::RenderArgs>),
    /// Build, audition, retake, list voices, or normalize narration transcripts
    Narration(commands::narration::NarrationArgs),
    /// Run the Model Context Protocol (MCP) stdio server or write client configs
    Mcp(commands::mcp::McpArgs),
    /// Install, check, or list embedded AI Agent Skills (`animatix-explainer`, `animatix-scene`, `animatix-component`)
    Skills(commands::skills::SkillsArgs),
    /// Convert CAD meshes (.stl, .step, .stp) to .glb with optional .amx scaffold
    Convert(commands::convert::ConvertArgs),
    /// Query embedded DSL specification topics (`syntax-card`, `actors`, `properties`, etc.)
    Spec(commands::spec::SpecArgs),
}

/// Decide whether headless Linux needs a fallback `XDG_RUNTIME_DIR` and whether
/// `ANIMATIX_MCP_BRIDGE_DIR` must be pinned first so `animatix_mcp::bridge_dir_path()`
/// stays aligned with `animatix-gui`'s `/tmp/amx-<uid>` discovery directory.
#[cfg(target_os = "linux")]
fn linux_xdg_runtime_fallback(
    xdg_runtime_dir: Option<&std::ffi::OsStr>,
    bridge_dir_override: Option<&std::ffi::OsStr>,
    default_bridge_dir: impl FnOnce() -> PathBuf,
    temp_dir: impl FnOnce() -> PathBuf,
) -> Option<(Option<PathBuf>, PathBuf)> {
    let has_valid_xdg = xdg_runtime_dir.is_some_and(|val| {
        let path = std::path::Path::new(val);
        path.is_absolute() && path.is_dir()
    });
    if has_valid_xdg {
        return None;
    }

    let pinned_bridge =
        bridge_dir_override.is_none_or(|val| val.is_empty()).then(default_bridge_dir);
    Some((pinned_bridge, temp_dir()))
}

/// Ensure `XDG_RUNTIME_DIR` points to an existing absolute directory on Linux
/// before `wgpu` / Mesa Vulkan ICD probes Wayland (`wl_display_connect`), which
/// otherwise prints `error: XDG_RUNTIME_DIR is invalid or not set in the
/// environment.` twice to stderr in headless containers and CI runners.
#[cfg(target_os = "linux")]
fn ensure_linux_xdg_runtime_dir() {
    let xdg_runtime_dir = std::env::var_os("XDG_RUNTIME_DIR");
    let bridge_dir_override = std::env::var_os(animatix_mcp::BRIDGE_DIR_ENV);
    let Some((pinned_bridge, fallback_xdg)) = linux_xdg_runtime_fallback(
        xdg_runtime_dir.as_deref(),
        bridge_dir_override.as_deref(),
        animatix_mcp::bridge_dir_path,
        std::env::temp_dir,
    ) else {
        return;
    };

    // SAFETY: Called once on the main thread during CLI startup before any
    // worker threads, tracing subscribers, or GPU drivers are initialized.
    unsafe {
        if let Some(dir) = pinned_bridge {
            std::env::set_var(animatix_mcp::BRIDGE_DIR_ENV, dir);
        }
        std::env::set_var("XDG_RUNTIME_DIR", fallback_xdg);
    }
}

fn main() {
    let args = Args::parse();

    #[cfg(target_os = "linux")]
    ensure_linux_xdg_runtime_dir();
    let is_mcp_stdio =
        matches!(&args.command, Commands::Mcp(mcp) if !mcp.print_config && !mcp.write);

    // Isolate fd 1 -> stderr BEFORE any logging or GPU driver initializes so
    // stdout remains 100% pure newline-delimited JSON-RPC 2.0 for MCP clients.
    let mcp_writer = if is_mcp_stdio {
        match commands::mcp::stdio::isolate_stdout_for_mcp() {
            Ok(writer) => Some(writer),
            Err(err) => {
                eprintln!("failed to isolate MCP stdout: {err}");
                std::process::exit(1);
            },
        }
    } else {
        None
    };

    if args.quiet {
        io_paths::set_quiet(true);
    }

    let filter = if let Ok(env_filter) = std::env::var("RUST_LOG") {
        EnvFilter::new(env_filter)
    } else if args.quiet {
        EnvFilter::new("error")
    } else {
        match args.verbose {
            0 => EnvFilter::new("warn,wgpu_core=error,wgpu_hal=error,naga=error"),
            1 => EnvFilter::new("info,animatix=debug"),
            2 => EnvFilter::new("info,animatix=trace"),
            _ => EnvFilter::new("trace"),
        }
    };
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(!args.no_color && !is_mcp_stdio && std::io::stderr().is_terminal())
        .init();

    dispatch(args.command, mcp_writer, args.no_color);
}

fn exit_on_error(result: Result<(), String>) {
    if let Err(error) = result {
        tracing::error!("{error}");
        std::process::exit(1);
    }
}

fn apply_init_agent_extras(
    directory: &Path,
    skills: bool,
    with_mcp: bool,
    agent: Option<InitAgent>,
) -> Result<(), String> {
    let want_skills = skills || agent.is_some();
    let want_mcp = with_mcp || agent.is_some();
    let mcp_client = agent.map(InitAgent::mcp_client);

    if want_skills {
        let installed_dirs = commands::skills::install_for_init(
            directory,
            mcp_client,
            agent == Some(InitAgent::All),
            cli_version(),
        )?;
        for dir in installed_dirs {
            io_paths::emit_summary(format!("Installed Agent Skills in {}", dir.display()));
        }
    }

    if want_mcp {
        let client = mcp_client.unwrap_or(McpClient::Claude);
        let cfg = commands::mcp::stdio::write_client_config(directory, client, false, false)?;
        io_paths::emit_summary(format!(
            "Configured {} MCP server in {}",
            client.label(),
            cfg.display()
        ));
    }

    Ok(())
}

fn eject_std_module(module: &str, output: Option<PathBuf>) -> Result<(String, PathBuf), String> {
    use animatix_syntax::module::std_modules::{STD_MODULE_NAMES, std_module_source};

    let (canonical, source) = if let Some(src) = std_module_source(module) {
        (module.to_string(), src)
    } else if !module.starts_with("std/") {
        let candidate = format!("std/{module}");
        if let Some(src) = std_module_source(&candidate) {
            (candidate, src)
        } else {
            return Err(format!(
                "unknown standard library module '{module}'; available modules: {}",
                STD_MODULE_NAMES.join(", ")
            ));
        }
    } else {
        return Err(format!(
            "unknown standard library module '{module}'; available modules: {}",
            STD_MODULE_NAMES.join(", ")
        ));
    };

    let stem = canonical
        .trim_end_matches(".amx")
        .rsplit('/')
        .next()
        .unwrap_or(canonical.as_str());
    let destination = output.unwrap_or_else(|| PathBuf::from(format!("{stem}.amx")));
    if let Some(parent) = destination.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create directory '{}': {err}", parent.display()))?;
    }
    let mut file =
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination)
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::AlreadyExists {
                    format!("refusing to overwrite existing file '{}'", destination.display())
                } else {
                    format!("failed to create '{}': {err}", destination.display())
                }
            })?;
    file.write_all(source.as_bytes())
        .map_err(|err| format!("failed to write '{}': {err}", destination.display()))?;
    Ok((canonical, destination))
}

fn dispatch(command: Commands, mcp_writer: Option<Box<dyn Write + Send>>, no_color: bool) {
    match command {
        Commands::Init {
            directory,
            template,
            from,
            theme,
            appearance,
            skills,
            with_mcp,
            agent,
        } => {
            if let Some(script) = from {
                match commands::narration::scaffold_project(
                    &script,
                    &directory,
                    theme.as_deref(),
                    appearance.as_deref(),
                ) {
                    Ok(count) => {
                        if let Err(err) =
                            apply_init_agent_extras(&directory, skills, with_mcp, agent)
                        {
                            error!(
                                "Could not configure Agent Skills / MCP in {}: {err}",
                                directory.display()
                            );
                            std::process::exit(1);
                        }
                        let main_path = directory.join("main.amx");
                        io_paths::emit_summary(format!(
                            "Scaffolded {count} scene(s) from {} into {}\nNext: run `animatix narration build {}` to synthesize chapter audio, then `animatix render {} -o out.mp4`",
                            script.display(),
                            directory.display(),
                            directory.join("chapters").display(),
                            main_path.display()
                        ));
                    },
                    Err(err) => {
                        error!("Could not scaffold project in {}: {err}", directory.display());
                        std::process::exit(1);
                    },
                }
                return;
            }
            let result = template.parse::<animatix_render::delivery::ProjectTemplate>().and_then(
                |resolved| {
                    resolved
                        .create_with_options(&directory, theme.as_deref(), appearance.as_deref())
                        .map(|path| (resolved, path))
                },
            );
            match result {
                Ok((resolved, path)) => {
                    if let Err(err) = apply_init_agent_extras(&directory, skills, with_mcp, agent) {
                        error!(
                            "Could not configure Agent Skills / MCP in {}: {err}",
                            directory.display()
                        );
                        std::process::exit(1);
                    }
                    if !io_paths::is_quiet() {
                        println!("Created {} project in {}", resolved.id(), path.display());
                    }
                    io_paths::emit_summary(format!(
                        "Next: `animatix check {}` or `animatix render {} -o out.mp4`",
                        path.display(),
                        path.display()
                    ));
                },
                Err(err) => {
                    error!("Could not create a project in {}: {err}", directory.display());
                    std::process::exit(1);
                },
            }
        },
        Commands::Eject { module, output } => match eject_std_module(&module, output) {
            Ok((canonical, dest)) => println!("Ejected {} to {}", canonical, dest.display()),
            Err(err) => {
                error!("{err}");
                std::process::exit(1);
            },
        },
        Commands::Doctor(args) => {
            if !commands::doctor::run(args) {
                std::process::exit(1);
            }
        },
        Commands::Check(args) => commands::check::run(args),
        Commands::Narration(args) => exit_on_error(commands::narration::run(args)),
        Commands::Render(args) => commands::render::dispatch(*args),
        Commands::Storyboard(args) => commands::storyboard::run(args),
        Commands::Audit(args) => commands::audit::run(*args),
        Commands::Fmt { paths, check } => {
            commands::fmt::run(&paths, check);
        },
        Commands::Mcp(args) => {
            let writer =
                mcp_writer.unwrap_or_else(|| Box::new(std::io::BufWriter::new(std::io::stdout())));
            exit_on_error(commands::mcp::run(args, cli_version(), writer));
        },
        Commands::Skills(args) => exit_on_error(commands::skills::run(args, cli_version())),
        Commands::Convert(args) => exit_on_error(commands::convert::run(args)),
        Commands::Spec(args) => exit_on_error(commands::spec::run(args, no_color)),
    }
}
