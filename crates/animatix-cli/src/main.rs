use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

use animatix_cli::commands;
use animatix_cli::io_paths;
use clap::{Parser as ClapParser, Subcommand};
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

fn template_ids() -> [&'static str; 7] {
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
        /// Starter project to copy (`minimal`, `article`, `explainer`, `code`, `narrated`, `launch`, `shorts`).
        #[arg(long, default_value = "minimal", conflicts_with = "from", value_parser = parse_template_name)]
        template: String,
        /// Markdown script with `# SceneName` headings and optional `[marker]` anchors to scaffold.
        #[arg(long, value_name = "SCRIPT_MD", conflicts_with = "template")]
        from: Option<PathBuf>,
        /// Theme name (built-in: `studio`, `paper`, `chalk`, `blueprint`; or a custom theme) to write into `config { ... }`.
        #[arg(long, value_name = "NAME")]
        theme: Option<String>,
        /// Appearance mode to write into `config { ... }`.
        #[arg(long, value_parser = ["dark", "light", "auto"])]
        appearance: Option<String>,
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
    Audit(commands::audit::AuditArgs),
    /// Render a storyboard contact sheet, beat plan, animatic, or interactive HTML review
    Storyboard(commands::storyboard::StoryboardArgs),
    /// Render a scene to video, image, GIF, HTML embed, subtitles, audio, or frame sequence
    Render(commands::render::RenderArgs),
    /// Render a parameterized work across a JSON or CSV dataset with progress, retry, and provenance
    Batch(commands::batch::BatchArgs),
    /// Build, audition, retake, list voices, or normalize narration transcripts
    Narration(commands::narration::NarrationArgs),
    /// Run the Model Context Protocol (MCP) stdio server for AI coding agents
    Mcp(commands::mcp::McpArgs),
    /// Query embedded DSL specification topics (`syntax-card`, `actors`, `properties`, etc.)
    Spec(commands::spec::SpecArgs),
}

fn main() {
    let args = Args::parse();
    let is_mcp_stdio = matches!(&args.command, Commands::Mcp(mcp) if !mcp.print_config);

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
        .with_ansi(!args.no_color && !is_mcp_stdio)
        .init();

    dispatch(args.command, mcp_writer);
}

fn exit_on_error(result: Result<(), String>) {
    if let Err(error) = result {
        tracing::error!("{error}");
        std::process::exit(1);
    }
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

fn dispatch(command: Commands, mcp_writer: Option<Box<dyn Write + Send>>) {
    match command {
        Commands::Init {
            directory,
            template,
            from,
            theme,
            appearance,
        } => {
            if let Some(script) = from {
                match commands::narration::scaffold_project(
                    &script,
                    &directory,
                    theme.as_deref(),
                    appearance.as_deref(),
                ) {
                    Ok(count) => {
                        io_paths::emit_summary(format!(
                            "Scaffolded {count} scene(s) from {} into {}",
                            script.display(),
                            directory.display()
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
                    println!("Created {} project in {}", resolved.id(), path.display());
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
        Commands::Render(args) => commands::render::dispatch(args),
        Commands::Batch(args) => exit_on_error(commands::batch::run(args)),
        Commands::Storyboard(args) => commands::storyboard::run(args),
        Commands::Audit(args) => commands::audit::run(args),
        Commands::Fmt { paths, check } => {
            commands::fmt::run(&paths, check);
        },
        Commands::Mcp(args) => {
            let writer =
                mcp_writer.unwrap_or_else(|| Box::new(std::io::BufWriter::new(std::io::stdout())));
            exit_on_error(commands::mcp::run(args, cli_version(), writer));
        },
        Commands::Spec(args) => exit_on_error(commands::spec::run(args)),
    }
}
