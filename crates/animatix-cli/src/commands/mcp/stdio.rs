//! Stdout fd isolation for MCP stdio transport and client config helper.
//!
//! MCP uses `stdout` exclusively for newline-delimited JSON-RPC 2.0 frames.
//! Before any logging or GPU driver (`wgpu`/Mesa/Vulkan) initializes, we
//! duplicate fd 1 with `FD_CLOEXEC` for the MCP writer and redirect fd 1 -> fd 2
//! (`stderr`), guaranteeing zero stray text or child-process leakage can corrupt
//! the JSON-RPC stream.

use std::io::Write;
use std::path::Path;

use serde_json::json;

use super::ConfigFormat;

/// Claim the process's original `stdout` (with `FD_CLOEXEC` so child processes
/// never inherit the JSON-RPC pipe) and redirect fd 1 to `stderr` on Unix.
#[cfg(unix)]
pub fn isolate_stdout_for_mcp() -> std::io::Result<Box<dyn Write + Send>> {
    use std::os::fd::FromRawFd;

    let _ = std::io::stdout().flush();
    // SAFETY: `F_DUPFD_CLOEXEC` atomically duplicates STDOUT_FILENO with `FD_CLOEXEC`
    // to a new owned fd >= 3, and `dup2(2, 1)` redirects fd 1 to STDERR_FILENO.
    let mcp_fd = unsafe {
        let fd = libc::fcntl(libc::STDOUT_FILENO, libc::F_DUPFD_CLOEXEC, 3);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if libc::dup2(libc::STDERR_FILENO, libc::STDOUT_FILENO) < 0 {
            let err = std::io::Error::last_os_error();
            libc::close(fd);
            return Err(err);
        }
        fd
    };
    let file = unsafe { std::fs::File::from_raw_fd(mcp_fd) };
    Ok(Box::new(std::io::BufWriter::new(file)))
}

/// Fallback stdout writer for non-Unix platforms.
#[cfg(not(unix))]
pub fn isolate_stdout_for_mcp() -> std::io::Result<Box<dyn Write + Send>> {
    Ok(Box::new(std::io::BufWriter::new(std::io::stdout())))
}

/// Format a ready-to-paste MCP client configuration snippet in JSON (`mcpServers`)
/// or TOML (`[mcp_servers.animatix]`).
pub fn format_client_config(
    workspace: &Path,
    studio_only: bool,
    headless: bool,
    format: ConfigFormat,
) -> String {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(str::to_string))
        .unwrap_or_else(|| "animatix".to_string());
    let ws = workspace.canonicalize().unwrap_or_else(|_| workspace.to_path_buf());
    let mut args = vec![
        "mcp".to_string(),
        "--workspace".to_string(),
        ws.display().to_string(),
    ];
    if studio_only {
        args.push("--studio-only".to_string());
    } else if headless {
        args.push("--headless".to_string());
    }

    match format {
        ConfigFormat::Json => {
            let payload = json!({
                "mcpServers": {
                    "animatix": {
                        "command": exe,
                        "args": args
                    }
                }
            });
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into())
        },
        ConfigFormat::Toml => {
            let cmd = serde_json::to_string(&exe).unwrap_or_else(|_| "\"animatix\"".into());
            let encoded_args = args
                .iter()
                .map(|a| serde_json::to_string(a).unwrap_or_else(|_| "\"\"".into()))
                .collect::<Vec<_>>()
                .join(", ");
            format!("[mcp_servers.animatix]\ncommand = {cmd}\nargs = [{encoded_args}]")
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_client_config_preserves_flags_and_supports_toml() {
        let dir = std::env::temp_dir();
        let json_out = format_client_config(&dir, false, true, ConfigFormat::Json);
        let parsed: serde_json::Value = serde_json::from_str(&json_out).expect("valid json");
        let args = parsed["mcpServers"]["animatix"]["args"].as_array().unwrap();
        assert!(args.iter().any(|v| v == "--headless"));

        let toml_out = format_client_config(&dir, true, false, ConfigFormat::Toml);
        assert!(toml_out.starts_with(
            "[mcp_servers.animatix]
"
        ));
        assert!(toml_out.contains("--studio-only"));
    }
}
