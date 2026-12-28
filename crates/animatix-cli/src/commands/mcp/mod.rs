//! `animatix mcp` subcommand: dual-mode Model Context Protocol (MCP) stdio server
//! supporting both Live Studio Bridge and standalone Headless operation, plus
//! client configuration printing and non-destructive project config writing.

mod backend;
mod bridge_client;
mod compile;
mod discovery;
mod review_support;
pub mod stdio;
mod visual;

use std::io::{BufReader, Write};
use std::path::PathBuf;

use animatix_mcp::McpServer;
use clap::{Args as ClapArgs, ValueEnum};

use backend::{BackendMode, HeadlessBackend};

/// Output format for `animatix mcp --print-config`.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConfigFormat {
    /// Standard JSON (`mcpServers` for Claude/Cursor/Windsurf/Gemini, or `servers` when `--client vscode` is selected).
    #[default]
    Json,
    /// TOML (`[mcp_servers.animatix]`) for Codex CLI.
    Toml,
}

/// Target coding agent client for `--write` or client-specific `--print-config`.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum McpClient {
    /// Claude Code (`.mcp.json` with `mcpServers`).
    #[default]
    Claude,
    /// Cursor (`.cursor/mcp.json` with `mcpServers`).
    Cursor,
    /// VS Code GitHub Copilot (`.vscode/mcp.json` with `servers` and `"type": "stdio"`).
    Vscode,
    /// Windsurf (`.windsurf/mcp.json` with `mcpServers`).
    Windsurf,
    /// Gemini CLI (`.gemini/settings.json` with `mcpServers`).
    Gemini,
    /// OpenAI Codex CLI (`.codex/config.toml` with `[mcp_servers.animatix]`).
    Codex,
}

impl McpClient {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Cursor => "Cursor",
            Self::Vscode => "VS Code",
            Self::Windsurf => "Windsurf",
            Self::Gemini => "Gemini CLI",
            Self::Codex => "Codex",
        }
    }

    pub const fn project_config_rel_path(self) -> &'static str {
        match self {
            Self::Claude => ".mcp.json",
            Self::Cursor => ".cursor/mcp.json",
            Self::Vscode => ".vscode/mcp.json",
            Self::Windsurf => ".windsurf/mcp.json",
            Self::Gemini => ".gemini/settings.json",
            Self::Codex => ".codex/config.toml",
        }
    }
}

/// CLI arguments for `animatix mcp`.
#[derive(ClapArgs, Debug)]
pub struct McpArgs {
    /// Workspace root directory that all MCP file tools are sandboxed to.
    #[arg(long, value_name = "DIR", default_value = ".")]
    pub workspace: PathBuf,

    /// Require a live Animatix Studio GUI session (fail instead of falling back to headless mode).
    #[arg(long, conflicts_with = "headless")]
    pub studio_only: bool,

    /// Force standalone headless mode without connecting to a running Animatix Studio GUI.
    #[arg(long, conflicts_with = "studio_only")]
    pub headless: bool,

    /// Print a ready-to-paste MCP client configuration snippet and exit.
    #[arg(long, conflicts_with = "write")]
    pub print_config: bool,

    /// Write or non-destructively merge the Animatix MCP entry into the project config file for `--client` and exit.
    #[arg(long, conflicts_with = "print_config")]
    pub write: bool,

    /// Target MCP client when using `--write` (or `--print-config`).
    #[arg(long, value_enum)]
    pub client: Option<McpClient>,

    /// Output format used with `--print-config` (`json` or `toml`).
    #[arg(long, value_enum, default_value_t = ConfigFormat::Json)]
    pub format: ConfigFormat,
}

/// Run the `animatix mcp` subcommand using the isolated MCP stdout writer.
pub fn run(args: McpArgs, version: &str, writer: Box<dyn Write + Send>) -> Result<(), String> {
    if args.write {
        let mut out = writer;
        let client = args.client.unwrap_or_default();
        let dest =
            stdio::write_client_config(&args.workspace, client, args.studio_only, args.headless)?;
        writeln!(out, "Configured {} MCP server in {}", client.label(), dest.display())
            .and_then(|()| out.flush())
            .map_err(|err| format!("failed to write confirmation: {err}"))?;
        return Ok(());
    }

    if args.print_config {
        let mut out = writer;
        let snippet = stdio::format_client_config_for(
            &args.workspace,
            args.studio_only,
            args.headless,
            args.format,
            args.client,
        );
        out.write_all(snippet.as_bytes())
            .and_then(|()| out.write_all(b"\n"))
            .and_then(|()| out.flush())
            .map_err(|err| format!("failed to write MCP client config: {err}"))?;
        return Ok(());
    }

    let mode = if args.studio_only {
        BackendMode::StudioOnly
    } else if args.headless {
        BackendMode::Headless
    } else {
        BackendMode::Auto
    };

    let backend = HeadlessBackend::with_mode(&args.workspace, version, mode)?;
    let mut server = McpServer::new(backend);
    let stdin = std::io::stdin();
    let reader = BufReader::new(stdin.lock());
    server
        .run_stdio(reader, writer)
        .map_err(|err| format!("MCP stdio transport error: {err}"))
}
