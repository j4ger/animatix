//! `animatix mcp` subcommand: dual-mode Model Context Protocol (MCP) stdio server
//! supporting both Live Studio Bridge and standalone Headless operation.

mod backend;
mod bridge_client;
mod compile;
mod discovery;
mod narration_guard;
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
    /// Standard JSON (`mcpServers`) for Claude Code, Cursor, VS Code Copilot, Windsurf, Gemini CLI, and Claude Desktop.
    #[default]
    Json,
    /// TOML (`[mcp_servers.animatix]`) for Codex CLI.
    Toml,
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
    #[arg(long)]
    pub print_config: bool,

    /// Output format used with `--print-config` (`json` or `toml`).
    #[arg(long, value_enum, default_value_t = ConfigFormat::Json)]
    pub format: ConfigFormat,
}

/// Run the `animatix mcp` subcommand using the isolated MCP stdout writer.
pub fn run(args: McpArgs, version: &str, writer: Box<dyn Write + Send>) -> Result<(), String> {
    if args.print_config {
        let mut out = writer;
        let snippet = stdio::format_client_config(
            &args.workspace,
            args.studio_only,
            args.headless,
            args.format,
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
