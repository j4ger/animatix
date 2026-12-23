//! `animatix mcp` subcommand: headless Model Context Protocol (MCP) stdio server.

mod backend;
mod compile;
mod narration_guard;
pub mod stdio;
mod visual;

use std::io::{BufReader, Write};
use std::path::PathBuf;

use animatix_mcp::McpServer;
use clap::Args as ClapArgs;

use backend::HeadlessBackend;

/// CLI arguments for `animatix mcp`.
#[derive(ClapArgs, Debug)]
pub struct McpArgs {
    /// Workspace root directory that all MCP file tools are sandboxed to.
    #[arg(long, value_name = "DIR", default_value = ".")]
    pub workspace: PathBuf,

    /// Print a ready-to-paste MCP client configuration snippet (Claude Code / Cursor / Codex) and exit.
    #[arg(long)]
    pub print_config: bool,
}

/// Run the `animatix mcp` subcommand using the isolated MCP stdout writer.
pub fn run(args: McpArgs, version: &str, writer: Box<dyn Write + Send>) -> Result<(), String> {
    if args.print_config {
        let mut out = writer;
        let snippet = stdio::format_client_config(&args.workspace);
        out.write_all(snippet.as_bytes())
            .and_then(|()| out.write_all(b"\n"))
            .and_then(|()| out.flush())
            .map_err(|err| format!("failed to write MCP client config: {err}"))?;
        return Ok(());
    }

    let backend = HeadlessBackend::new(&args.workspace, version)?;
    let mut server = McpServer::new(backend);
    let stdin = std::io::stdin();
    let reader = BufReader::new(stdin.lock());
    server
        .run_stdio(reader, writer)
        .map_err(|err| format!("MCP stdio transport error: {err}"))
}
