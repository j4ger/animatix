#![allow(dead_code)] // Shared review/frame_source modules are compiled by both
// the bin and the test-library target; items reachable only
// from the latter are intentionally unused here (mirrors lib.rs).

use std::ffi::OsString;
use std::path::PathBuf;

pub use animatix::composition::BuildTarget;
use clap::{Parser as ClapParser, Subcommand};
use tracing::error;
use tracing_subscriber::EnvFilter;

mod build;
mod commands;
mod diagnostics;
mod extensions;
mod frame_source;
mod review;

#[cfg(test)]
mod tests;

pub use build::parse_set_pair;
pub use diagnostics::OutputFormat;
use extensions::{CliExtensions, load_cli_extensions};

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
    /// Increase verbosity (-v for debug, -vv for trace)
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    verbose: u8,

    /// Suppress ANSI color codes in output
    #[arg(long, global = true)]
    no_color: bool,

    /// Load an extension manifest or native plugin library (repeatable)
    #[arg(long, global = true, value_name = "PLUGIN", action = clap::ArgAction::Append)]
    plugin: Vec<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

fn template_ids() -> [&'static str; 3] {
    animatix_render::delivery::ProjectTemplate::ALL.map(|template| template.id())
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Create a starter project in a new or empty directory.
    Init {
        #[arg(default_value = ".")]
        directory: PathBuf,
        /// Starter project to copy.
        #[arg(long, default_value = "narrated", value_parser = clap::builder::PossibleValuesParser::new(template_ids()))]
        template: String,
    },
    /// Diagnose GPU, font, audio muxing, and video encoder availability.
    Doctor(commands::doctor::DoctorArgs),
    /// Format .amx files in-place
    Fmt {
        /// Files or directories to format (default: current directory)
        #[arg(default_value = ".")]
        paths: Vec<PathBuf>,

        /// Check formatting without modifying files (exit 1 if not formatted)
        #[arg(long)]
        check: bool,

        /// Number of spaces per indentation level
        #[arg(long, default_value_t = 2)]
        indent: usize,
    },
    /// Parse, analyze, and optionally smoke-render .amx files or directories
    Check(commands::check::CheckArgs),
    /// Automatically audit a scene for layout, visibility, timing and ink defects
    Audit {
        #[command(flatten)]
        args: commands::audit::AuditArgs,
    },
    /// Render a storyboard contact sheet or an interactive HTML review
    Storyboard(commands::storyboard::StoryboardArgs),
    /// Render a frame, video, or animated GIF (route by output extension)
    Render(commands::render::RenderArgs),
    /// Normalize transcripts, export subtitles, or mix narration audio
    Narration(commands::narration::NarrationArgs),
}

fn main() {
    let raw = normalize_argv(std::env::args_os().collect());
    #[cfg(feature = "video")]
    let args = Args::parse_from(raw);
    #[cfg(not(feature = "video"))]
    let args = parse_args_with_feature_help(raw);

    let filter = match args.verbose {
        0 => EnvFilter::new("warn,wgpu_core=error,wgpu_hal=error,naga=error"),
        1 => EnvFilter::new("info,animatix=debug"),
        2 => EnvFilter::new("info,animatix=trace"),
        _ => EnvFilter::new("trace"),
    };
    let filter = if let Ok(env_filter) = std::env::var("RUST_LOG") {
        EnvFilter::new(env_filter)
    } else {
        filter
    };
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(!args.no_color)
        .init();

    let extensions = match load_cli_extensions(&args.plugin) {
        Ok(extensions) => extensions,
        Err(e) => {
            error!("{e}");
            std::process::exit(2);
        },
    };

    dispatch(args.command, &extensions);
}

/// Route `render <input> -o <output>` into the explicit subcommand named by
/// the output extension. Explicit `render image|video|gif` invocations pass
/// through untouched.
fn normalize_argv(mut args: Vec<OsString>) -> Vec<OsString> {
    let Some(command_index) = top_level_command_index(&args) else {
        return args;
    };
    if args[command_index] != "render" {
        return args;
    }
    let Some(next) = args.get(command_index + 1).and_then(|arg| arg.to_str()) else {
        return args;
    };
    if matches!(next, "image" | "video" | "gif") || next.starts_with('-') {
        return args;
    }
    let input_like = next == "-"
        || std::path::Path::new(next)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("amx"))
        || std::path::Path::new(next).exists();
    if !input_like {
        return args;
    }
    let Some(extension) = output_extension(&args[command_index + 1..]) else {
        eprintln!(
            "error: `animatix render <input>` needs -o/--output ending in .png, .webp, .mp4, .webm, .mov, or .gif"
        );
        std::process::exit(2);
    };
    let subcommand = match extension.as_str() {
        "png" | "webp" => "image",
        "mp4" | "webm" | "mov" => "video",
        "gif" => "gif",
        other => {
            eprintln!(
                "error: unsupported render output extension '.{other}'; expected .png, .webp, .mp4, .webm, .mov, or .gif"
            );
            std::process::exit(2);
        },
    };
    #[cfg(not(feature = "video"))]
    if matches!(subcommand, "video") {
        print_video_feature_hint();
        std::process::exit(2);
    }
    args.insert(command_index + 1, OsString::from(subcommand));
    args
}

/// Index of the first non-flag argument, skipping global flags and `--plugin` values.
fn top_level_command_index(args: &[OsString]) -> Option<usize> {
    let mut index = 1;
    while index < args.len() {
        let arg = args[index].to_str()?;
        if arg == "--plugin" {
            index += 2;
            continue;
        }
        if arg.starts_with("--plugin=")
            || arg == "--no-color"
            || arg == "--verbose"
            || arg.starts_with("-v")
        {
            index += 1;
            continue;
        }
        return (!arg.starts_with('-')).then_some(index);
    }
    None
}

fn output_extension(args: &[OsString]) -> Option<String> {
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].to_str()?;
        if arg == "--" {
            break;
        }
        let value = if arg == "-o" || arg == "--output" {
            args.get(index + 1).and_then(|value| value.to_str())?
        } else if let Some(value) = arg.strip_prefix("--output=") {
            value
        } else if let Some(value) = arg.strip_prefix("-o").filter(|value| !value.is_empty()) {
            value
        } else {
            index += 1;
            continue;
        };
        return std::path::Path::new(value)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase);
    }
    None
}

#[cfg(not(feature = "video"))]
fn parse_args_with_feature_help(raw: Vec<OsString>) -> Args {
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    use clap::{CommandFactory, FromArgMatches};

    let mut command = Args::command();
    let mut matches = match command.try_get_matches_from_mut(raw) {
        Ok(matches) => matches,
        Err(mut error) => {
            let video_subcommand = matches!(
                error.get(ContextKind::InvalidSubcommand),
                Some(ContextValue::String(name)) if matches!(name.as_str(), "video" | "audio")
            );
            if error.kind() == ErrorKind::InvalidSubcommand && video_subcommand {
                error.insert(
                    ContextKind::Suggested,
                    ContextValue::StyledStrs(vec![
                        "This command requires the optional 'video' feature. Build it with 'nix develop --command cargo build -p animatix-cli --features video'.".into(),
                    ]),
                );
            }
            error.exit();
        },
    };
    Args::from_arg_matches_mut(&mut matches)
        .unwrap_or_else(|error| error.format(&mut command).exit())
}

#[cfg(not(feature = "video"))]
fn print_video_feature_hint() {
    eprintln!(
        "error: this command requires the optional 'video' feature. Build it with 'nix develop --command cargo build -p animatix-cli --features video'."
    );
}

fn exit_on_error(result: Result<(), String>) {
    if let Err(error) = result {
        tracing::error!("{error}");
        std::process::exit(1);
    }
}

fn dispatch(command: Commands, extensions: &CliExtensions) {
    match command {
        Commands::Init {
            directory,
            template,
        } => {
            let result = template
                .parse::<animatix_render::delivery::ProjectTemplate>()
                .and_then(|template| template.create(&directory));
            match result {
                Ok(path) => println!("Created {} project in {}", template, path.display()),
                Err(err) => {
                    error!("Could not create a project in {}: {err}", directory.display());
                    std::process::exit(1);
                },
            }
        },
        Commands::Doctor(args) => {
            if !commands::doctor::run(args) {
                std::process::exit(1);
            }
        },
        Commands::Check(args) => commands::check::run(args, extensions),
        Commands::Narration(args) => exit_on_error(commands::narration::run(args, extensions)),
        Commands::Render(args) => commands::render::dispatch(args, extensions),
        Commands::Storyboard(args) => commands::storyboard::run(args, extensions),
        Commands::Audit { args } => commands::audit::run(args, extensions),
        Commands::Fmt {
            paths,
            check,
            indent,
        } => {
            commands::fmt::run(&paths, check, indent);
        },
    }
}
