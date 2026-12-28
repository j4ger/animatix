//! Stdout fd isolation for MCP stdio transport and client config helpers.
//!
//! MCP uses `stdout` exclusively for newline-delimited JSON-RPC 2.0 frames.
//! Before any logging or GPU driver (`wgpu`/Mesa/Vulkan/DX12) initializes, we
//! duplicate fd 1 (with non-inheritable handle flags) for the MCP writer and
//! redirect fd 1 -> fd 2 (`stderr`), guaranteeing zero stray text or
//! child-process leakage can corrupt the JSON-RPC stream.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::{ConfigFormat, McpClient};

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

/// Claim the process's original `stdout` on Windows (clearing `HANDLE_FLAG_INHERIT`
/// so child processes never inherit the JSON-RPC pipe) and redirect CRT fd 1 +
/// Win32 `STD_OUTPUT_HANDLE` to `stderr`.
#[cfg(windows)]
pub fn isolate_stdout_for_mcp() -> std::io::Result<Box<dyn Write + Send>> {
    use std::os::windows::io::{FromRawHandle, RawHandle};

    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;

    unsafe extern "C" {
        fn _dup(fd: i32) -> i32;
        fn _dup2(fd1: i32, fd2: i32) -> i32;
        fn _close(fd: i32) -> i32;
        fn _get_osfhandle(fd: i32) -> isize;
    }
    unsafe extern "system" {
        fn SetHandleInformation(handle: RawHandle, mask: u32, flags: u32) -> i32;
        fn SetStdHandle(std_handle: u32, handle: RawHandle) -> i32;
    }

    let _ = std::io::stdout().flush();
    // SAFETY: `_dup(1)` duplicates CRT stdout before `_dup2(2, 1)` points fd 1 at stderr;
    // `SetHandleInformation` marks the duplicated OS handle non-inheritable; and
    // `SetStdHandle` redirects Win32 `STD_OUTPUT_HANDLE` to stderr's OS handle.
    let raw_handle = unsafe {
        let dup_fd = _dup(1);
        if dup_fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if _dup2(2, 1) < 0 {
            let err = std::io::Error::last_os_error();
            let _ = _close(dup_fd);
            return Err(err);
        }
        let handle_val = _get_osfhandle(dup_fd);
        if handle_val == -1 || handle_val == -2 {
            let err = std::io::Error::last_os_error();
            let _ = _close(dup_fd);
            return Err(err);
        }
        let handle = handle_val as RawHandle;
        let _ = SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
        let err_handle = _get_osfhandle(2);
        if err_handle != -1 && err_handle != -2 {
            let _ = SetStdHandle(STD_OUTPUT_HANDLE, err_handle as RawHandle);
        }
        handle
    };
    let file = unsafe { std::fs::File::from_raw_handle(raw_handle) };
    Ok(Box::new(std::io::BufWriter::new(file)))
}

/// Fallback stdout writer for non-Unix, non-Windows targets.
#[cfg(not(any(unix, windows)))]
pub fn isolate_stdout_for_mcp() -> std::io::Result<Box<dyn Write + Send>> {
    Ok(Box::new(std::io::BufWriter::new(std::io::stdout())))
}

/// Strip Win32 verbatim prefixes (`\\?\C:\...` -> `C:\...`, `\\?\UNC\server\share` -> `\\server\share`)
/// produced by `Path::canonicalize()` and `env::current_exe()` on Windows so external
/// Node/Electron MCP hosts parse paths cleanly.
pub fn strip_windows_verbatim_str(raw: &str) -> String {
    if let Some(unc_tail) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc_tail}")
    } else if let Some(drive_tail) = raw.strip_prefix(r"\\?\") {
        drive_tail.to_string()
    } else {
        raw.to_string()
    }
}

pub fn clean_display_path(path: &Path) -> String {
    strip_windows_verbatim_str(&path.to_string_lossy())
}

fn resolved_exe_command() -> String {
    std::env::current_exe()
        .ok()
        .map(|p| clean_display_path(&p))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "animatix".to_string())
}

fn build_mcp_args(workspace_arg: String, studio_only: bool, headless: bool) -> Vec<String> {
    let mut args = vec!["mcp".to_string(), "--workspace".to_string(), workspace_arg];
    if studio_only {
        args.push("--studio-only".to_string());
    } else if headless {
        args.push("--headless".to_string());
    }
    args
}

/// Format a ready-to-paste MCP client configuration snippet in JSON (`mcpServers`)
/// or TOML (`[mcp_servers.animatix]`).
pub fn format_client_config(
    workspace: &Path,
    studio_only: bool,
    headless: bool,
    format: ConfigFormat,
) -> String {
    format_client_config_for(workspace, studio_only, headless, format, None)
}

/// Format a ready-to-paste MCP client configuration snippet, honoring an optional
/// target `McpClient` (such as VS Code's `servers` + `"type": "stdio"` schema or
/// Codex's TOML schema).
pub fn format_client_config_for(
    workspace: &Path,
    studio_only: bool,
    headless: bool,
    format: ConfigFormat,
    client: Option<McpClient>,
) -> String {
    let exe = resolved_exe_command();
    let ws = workspace.canonicalize().unwrap_or_else(|_| workspace.to_path_buf());
    let args = build_mcp_args(clean_display_path(&ws), studio_only, headless);

    let effective_format = if client == Some(McpClient::Codex) {
        ConfigFormat::Toml
    } else {
        format
    };

    match effective_format {
        ConfigFormat::Json => {
            let payload = if client == Some(McpClient::Vscode) {
                json!({
                    "servers": {
                        "animatix": {
                            "type": "stdio",
                            "command": exe,
                            "args": args
                        }
                    }
                })
            } else {
                json!({
                    "mcpServers": {
                        "animatix": {
                            "command": exe,
                            "args": args
                        }
                    }
                })
            };
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into())
        },
        ConfigFormat::Toml => format_codex_toml_snippet(&exe, &args),
    }
}

fn format_codex_toml_snippet(exe: &str, args: &[String]) -> String {
    let cmd = serde_json::to_string(exe).unwrap_or_else(|_| "\"animatix\"".into());
    let encoded_args = args
        .iter()
        .map(|a| serde_json::to_string(a).unwrap_or_else(|_| "\"\"".into()))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[mcp_servers.animatix]\ncommand = {cmd}\nargs = [{encoded_args}]")
}

/// Write or non-destructively merge the `animatix` MCP entry into the project-scoped
/// configuration file for `client` inside `workspace`, preserving existing keys,
/// neighboring MCP servers, and (for Codex TOML) comments.
///
/// Project-scoped configs default to `"--workspace", "."` so the configuration
/// remains portable across machines and Git clones.
pub fn write_client_config(
    workspace: &Path,
    client: McpClient,
    studio_only: bool,
    headless: bool,
) -> Result<PathBuf, String> {
    let dest = workspace.join(client.project_config_rel_path());
    let exe = resolved_exe_command();
    let args = build_mcp_args(".".to_string(), studio_only, headless);

    let rendered = match client {
        McpClient::Codex => merge_codex_toml(&dest, &exe, &args)?,
        McpClient::Vscode => merge_json_config(
            &dest,
            "servers",
            json!({
                "type": "stdio",
                "command": exe,
                "args": args,
            }),
        )?,
        McpClient::Claude | McpClient::Cursor | McpClient::Windsurf | McpClient::Gemini => {
            merge_json_config(
                &dest,
                "mcpServers",
                json!({
                    "command": exe,
                    "args": args,
                }),
            )?
        },
    };

    write_atomic(&dest, rendered.as_bytes())?;
    Ok(dest)
}

fn merge_json_config(dest: &Path, root_key: &str, entry_value: Value) -> Result<String, String> {
    let mut root_obj = if dest.is_file() {
        let raw = fs::read_to_string(dest)
            .map_err(|e| format!("failed to read {}: {e}", dest.display()))?;
        if raw.trim().is_empty() {
            Map::new()
        } else {
            let parsed: Value = serde_json::from_str(&raw).map_err(|e| {
                format!("refusing to overwrite malformed JSON in {}: {e}", dest.display())
            })?;
            match parsed {
                Value::Object(map) => map,
                _ => {
                    return Err(format!("expected top-level JSON object in {}", dest.display()));
                },
            }
        }
    } else {
        Map::new()
    };

    let servers_val = root_obj
        .entry(root_key.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(servers_obj) = servers_val.as_object_mut() else {
        return Err(format!("expected `{root_key}` in {} to be a JSON object", dest.display()));
    };
    servers_obj.insert("animatix".to_string(), entry_value);

    let mut out = serde_json::to_string_pretty(&Value::Object(root_obj))
        .map_err(|e| format!("failed to serialize JSON config: {e}"))?;
    out.push('\n');
    Ok(out)
}

fn merge_codex_toml(dest: &Path, exe: &str, args: &[String]) -> Result<String, String> {
    use toml_edit::{Array, DocumentMut, Item, Table, value};

    let mut doc: DocumentMut = if dest.is_file() {
        let raw = fs::read_to_string(dest)
            .map_err(|e| format!("failed to read {}: {e}", dest.display()))?;
        raw.parse::<DocumentMut>().map_err(|e| {
            format!("refusing to overwrite malformed TOML in {}: {e}", dest.display())
        })?
    } else {
        DocumentMut::new()
    };

    if !doc.contains_key("mcp_servers") {
        let mut parent = Table::new();
        parent.set_implicit(true);
        doc.insert("mcp_servers", Item::Table(parent));
    }
    let Some(mcp_servers) = doc["mcp_servers"].as_table_like_mut() else {
        return Err(format!("expected `mcp_servers` in {} to be a TOML table", dest.display()));
    };

    if !mcp_servers.contains_key("animatix") {
        mcp_servers.insert("animatix", Item::Table(Table::new()));
    }
    let Some(animatix_tbl) = mcp_servers.get_mut("animatix").and_then(Item::as_table_like_mut)
    else {
        return Err(format!(
            "expected `mcp_servers.animatix` in {} to be a TOML table",
            dest.display()
        ));
    };

    animatix_tbl.insert("command", value(exe));
    let mut arr = Array::new();
    for a in args {
        arr.push(a.as_str());
    }
    animatix_tbl.insert("args", value(arr));

    let mut rendered = doc.to_string();
    if !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    Ok(rendered)
}

fn write_atomic(dest: &Path, contents: &[u8]) -> Result<(), String> {
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
    }
    let file_name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("mcp.tmp");
    let staged = dest.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&staged, contents)
        .map_err(|e| format!("failed to write {}: {e}", staged.display()))?;
    if let Err(err) = fs::rename(&staged, dest) {
        if cfg!(windows) && dest.exists() {
            let _ = fs::remove_file(dest);
            if fs::rename(&staged, dest).is_ok() {
                return Ok(());
            }
        }
        let _ = fs::remove_file(&staged);
        return Err(format!("failed to move {} into {}: {err}", staged.display(), dest.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_windows_verbatim_handles_drive_and_unc_paths() {
        assert_eq!(strip_windows_verbatim_str(r"\\?\C:\Users\alice\proj"), r"C:\Users\alice\proj");
        assert_eq!(strip_windows_verbatim_str(r"\\?\UNC\srv\share\proj"), r"\\srv\share\proj");
        assert_eq!(strip_windows_verbatim_str("/home/alice/proj"), "/home/alice/proj");
    }

    #[test]
    fn format_client_config_preserves_flags_and_supports_toml_and_vscode() {
        let dir = std::env::temp_dir();
        let json_out = format_client_config(&dir, false, true, ConfigFormat::Json);
        let parsed: Value = serde_json::from_str(&json_out).expect("valid json");
        let args = parsed["mcpServers"]["animatix"]["args"].as_array().unwrap();
        assert!(args.iter().any(|v| v == "--headless"));

        let vscode_out = format_client_config_for(
            &dir,
            false,
            false,
            ConfigFormat::Json,
            Some(McpClient::Vscode),
        );
        let vs_parsed: Value = serde_json::from_str(&vscode_out).expect("valid vscode json");
        assert_eq!(vs_parsed["servers"]["animatix"]["type"], "stdio");

        let toml_out = format_client_config(&dir, true, false, ConfigFormat::Toml);
        assert!(toml_out.starts_with("[mcp_servers.animatix]\n"));
        assert!(toml_out.contains("--studio-only"));
    }

    #[test]
    fn write_client_config_merges_json_and_codex_toml_without_clobbering_neighbors() {
        let dir = tempfile::tempdir().unwrap();

        // Pre-populate `.mcp.json` with another server and top-level metadata.
        let claude_path = dir.path().join(".mcp.json");
        fs::write(
            &claude_path,
            r#"{"customKey": true, "mcpServers": {"github": {"command": "gh-mcp", "args": []}}}"#,
        )
        .unwrap();
        write_client_config(dir.path(), McpClient::Claude, false, false).unwrap();
        let merged_claude: Value =
            serde_json::from_str(&fs::read_to_string(&claude_path).unwrap()).unwrap();
        assert_eq!(merged_claude["customKey"], true);
        assert_eq!(merged_claude["mcpServers"]["github"]["command"], "gh-mcp");
        assert_eq!(
            merged_claude["mcpServers"]["animatix"]["args"],
            json!(["mcp", "--workspace", "."])
        );

        // VS Code `.vscode/mcp.json` uses `servers` + `type: "stdio"`.
        let vscode_path = write_client_config(dir.path(), McpClient::Vscode, false, true).unwrap();
        let merged_vs: Value =
            serde_json::from_str(&fs::read_to_string(&vscode_path).unwrap()).unwrap();
        assert_eq!(merged_vs["servers"]["animatix"]["type"], "stdio");
        assert_eq!(
            merged_vs["servers"]["animatix"]["args"],
            json!(["mcp", "--workspace", ".", "--headless"])
        );

        // Codex `.codex/config.toml` preserves comments and neighboring tables.
        let codex_dir = dir.path().join(".codex");
        fs::create_dir_all(&codex_dir).unwrap();
        let codex_path = codex_dir.join("config.toml");
        fs::write(
            &codex_path,
            "# User comment preserved\nmodel = \"gpt-5\"\n\n[mcp_servers.other]\ncommand = \"other-mcp\"\n",
        )
        .unwrap();
        write_client_config(dir.path(), McpClient::Codex, true, false).unwrap();
        let merged_toml = fs::read_to_string(&codex_path).unwrap();
        assert!(merged_toml.contains("# User comment preserved"), "{merged_toml}");
        assert!(merged_toml.contains("model = \"gpt-5\""), "{merged_toml}");
        assert!(merged_toml.contains("[mcp_servers.other]"), "{merged_toml}");
        assert!(merged_toml.contains("[mcp_servers.animatix]"), "{merged_toml}");
        assert!(merged_toml.contains("\"--studio-only\""), "{merged_toml}");
    }
}
