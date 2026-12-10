//! `animatix-plugin` developer tool: generate native plugin manifests.

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(name = "animatix-plugin", about = "Animatix native plugin tooling")]
struct Args {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Describe a native plugin library as an `.amx-plugin.toml` manifest.
    Describe {
        /// Path to the native plugin library.
        library: PathBuf,
        /// Write the manifest to this file instead of stdout.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

fn main() {
    let args = Args::parse();
    let result = match args.command {
        Commands::Describe { library, output } => describe(&library, output.as_deref()),
    };
    if let Err(error) = result {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn describe(library: &Path, output: Option<&Path>) -> Result<(), String> {
    let manifest = animatix_plugin_tooling::generate_manifest_toml(library, output)?;
    match output {
        Some(path) => std::fs::write(path, manifest)
            .map_err(|err| format!("Cannot write {}: {err}", path.display())),
        None => {
            print!("{manifest}");
            Ok(())
        },
    }
}
