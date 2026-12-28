//! Local Studio Bridge IPC protocol, discovery records, and security primitives.
//!
//! Pure synchronous standard-library primitives shared between `animatix-gui`
//! (the Live Studio Bridge server) and `animatix-cli` (the `animatix mcp`
//! client). Zero `tokio`, zero `egui`, zero `wgpu`.

use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::patch::PatchHunk;

/// Current Studio Bridge wire protocol version.
pub const BRIDGE_PROTOCOL_VERSION: u32 = 1;

/// Maximum byte length of the initial authentication line (prevents pre-auth DoS).
pub const MAX_BRIDGE_AUTH_BYTES: usize = 256;

/// Maximum byte length of a single JSON bridge request line (4 MiB).
pub const MAX_BRIDGE_REQUEST_BYTES: usize = 4 * 1024 * 1024;

/// Maximum byte length of a single JSON bridge response line (16 MiB).
pub const MAX_BRIDGE_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

/// Maximum Unix domain socket path byte length (macOS `SUN_LEN` is 104 incl. NUL).
pub const MAX_UNIX_SOCKET_PATH_BYTES: usize = 102;

/// Environment variable allowing tests or users to override the discovery directory.
pub const BRIDGE_DIR_ENV: &str = "ANIMATIX_MCP_BRIDGE_DIR";

/// Transport used by a live Studio Bridge instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeTransport {
    Unix,
    Tcp,
}

/// How Live Studio handles disk persistence after an MCP edit succeeds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavePolicy {
    /// Save to disk automatically if the Studio buffer was clean before the edit;
    /// otherwise keep the edit in the live buffer so user drafts are not silently saved.
    #[default]
    AutoIfClean,
    /// Apply only to the live Studio buffer without writing to disk.
    BufferOnly,
    /// Always atomically write to disk after committing to the live buffer.
    Save,
}

/// Target actor to select in Live Studio preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectActorTarget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    pub label: String,
}

/// Discovery record written atomically to `<bridge_dir>/s-<pid>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryRecord {
    pub version: u32,
    pub pid: u32,
    pub transport: BridgeTransport,
    pub endpoint: String,
    pub token: String,
    pub workspace_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_file: Option<String>,
    pub started_at_ms: u64,
}

/// First line sent by a bridge client on every connection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BridgeAuthFrame {
    pub token: String,
}

/// Server acknowledgment sent immediately after constant-time token verification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeAuthAck {
    pub ok: bool,
    pub started_at_ms: u64,
}

/// RPC requests sent from `animatix mcp` to `animatix-gui`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum BridgeRequest {
    Ping,
    GetStudioState,
    GetActiveSource,
    ApplyPatch {
        path: String,
        hunks: Vec<PatchHunk>,
        #[serde(default)]
        allow_diagnostics: bool,
        #[serde(default)]
        allow_drop_narration: bool,
        #[serde(default)]
        save_policy: SavePolicy,
        #[serde(default = "default_true")]
        auto_seek: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_sha256: Option<String>,
    },
    ReplaceScene {
        path: String,
        code: String,
        #[serde(default)]
        allow_diagnostics: bool,
        #[serde(default)]
        allow_drop_narration: bool,
        #[serde(default)]
        save_policy: SavePolicy,
        #[serde(default = "default_true")]
        auto_seek: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_sha256: Option<String>,
    },
    SeekPreview {
        #[serde(default)]
        time_sec: Option<f64>,
        #[serde(default)]
        scene: Option<String>,
        #[serde(default)]
        select_actor: Option<SelectActorTarget>,
    },
}

fn default_true() -> bool {
    true
}

/// RPC response returned by `animatix-gui` to `animatix mcp`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BridgeResponse {
    Ok {
        data: Value,
    },
    Err {
        code: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<Value>,
    },
}

impl BridgeResponse {
    pub fn ok(data: Value) -> Self {
        Self::Ok { data }
    }

    pub fn err(
        code: impl Into<String>,
        message: impl Into<String>,
        details: Option<Value>,
    ) -> Self {
        Self::Err {
            code: code.into(),
            message: message.into(),
            details,
        }
    }
}

/// Current epoch timestamp in milliseconds.
pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Constant-time equality comparison for bearer tokens.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= std::hint::black_box(x ^ y);
    }
    std::hint::black_box(diff) == 0
}

/// Generate a 256-bit (64 hex character) random session token.
pub fn generate_session_token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    fill_random_bytes(&mut bytes)?;
    let mut hex = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

fn fill_random_bytes(buf: &mut [u8]) -> io::Result<()> {
    getrandom::fill(buf).map_err(|err| io::Error::other(format!("OS CSPRNG failed: {err}")))
}

/// Read a single `\n`-terminated UTF-8 line with a strict byte ceiling so
/// malicious or buggy peers cannot trigger unbounded allocations.
pub fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let mut limited = reader.take((max_bytes as u64).saturating_add(1));
    let n = limited.read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame exceeds maximum size of {max_bytes} bytes"),
        ));
    }
    while buf.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
        buf.pop();
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// Read a single `\n`-terminated UTF-8 line with both a strict byte ceiling and
/// an overall monotonic wall deadline (defending against Slowloris drip attacks)
/// while honoring an optional `shutdown` flag.
pub fn read_bounded_line_with_deadline<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
    deadline: Instant,
    shutdown: Option<&AtomicBool>,
) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    loop {
        if shutdown.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "bridge shutting down"));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "bridge frame read exceeded total deadline",
            ));
        }
        let avail = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            },
            Err(err) => return Err(err),
        };
        if avail.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if buf.len() + take > max_bytes {
                reader.consume(take);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("frame exceeds maximum size of {max_bytes} bytes"),
                ));
            }
            buf.extend_from_slice(&avail[..take]);
            reader.consume(take);
            break;
        }
        let take = avail.len();
        if buf.len() + take > max_bytes {
            reader.consume(take);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("frame exceeds maximum size of {max_bytes} bytes"),
            ));
        }
        buf.extend_from_slice(avail);
        reader.consume(take);
    }
    while buf.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
        buf.pop();
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// Resolve the user-private discovery directory path without creating it.
pub fn bridge_dir_path() -> PathBuf {
    if let Some(override_dir) = std::env::var_os(BRIDGE_DIR_ENV)
        && !override_dir.is_empty()
    {
        return PathBuf::from(override_dir);
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
            && !runtime.is_empty()
        {
            return PathBuf::from(runtime).join("amx");
        }
        let uid = unsafe { libc::geteuid() };
        PathBuf::from(format!("/tmp/amx-{uid}"))
    }

    #[cfg(target_os = "macos")]
    {
        let uid = unsafe { libc::geteuid() };
        if let Some(tmp) = std::env::var_os("TMPDIR")
            && !tmp.is_empty()
        {
            return PathBuf::from(tmp).join(format!("amx-{uid}"));
        }
        PathBuf::from(format!("/tmp/amx-{uid}"))
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA")
            && !local.is_empty()
        {
            return PathBuf::from(local).join("Animatix").join("mcp");
        }
        std::env::temp_dir().join("amx")
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        std::env::temp_dir().join("amx")
    }
}

/// Ensure the discovery directory exists and passes strict ownership & permission
/// checks (`0700`, non-symlink, owned by current user on Unix).
pub fn ensure_bridge_dir() -> io::Result<PathBuf> {
    let dir = bridge_dir_path();
    ensure_secure_dir(&dir)?;
    Ok(dir)
}

/// Validate an existing directory or create it with `0700` permissions.
pub fn ensure_secure_dir(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("bridge directory '{}' must not be a symlink", dir.display()),
                ));
            }
            if !meta.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("bridge path '{}' is not a directory", dir.display()),
                ));
            }
            verify_unix_dir_security(dir, &meta)?;
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            create_secure_dir(dir)?;
        },
        Err(err) => return Err(err),
    }
    Ok(())
}

#[cfg(unix)]
fn create_secure_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let meta = fs::symlink_metadata(dir)?;
    verify_unix_dir_security(dir, &meta)
}

#[cfg(not(unix))]
fn create_secure_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)
}

#[cfg(unix)]
fn verify_unix_dir_security(dir: &Path, meta: &fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let uid = unsafe { libc::geteuid() };
    if meta.uid() != uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("bridge directory '{}' is not owned by current user", dir.display()),
        ));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn verify_unix_dir_security(_dir: &Path, _meta: &fs::Metadata) -> io::Result<()> {
    Ok(())
}

/// Compute the candidate Unix domain socket path for a PID, returning `None` if
/// it exceeds `MAX_UNIX_SOCKET_PATH_BYTES` (so callers fall back to loopback TCP).
pub fn unix_socket_path(dir: &Path, pid: u32) -> Option<PathBuf> {
    let path = dir.join(format!("s-{pid}.sock"));
    let byte_len = path.as_os_str().as_encoded_bytes().len();
    (byte_len <= MAX_UNIX_SOCKET_PATH_BYTES).then_some(path)
}

/// Discovery JSON path for a Studio PID.
pub fn discovery_record_path(dir: &Path, pid: u32) -> PathBuf {
    dir.join(format!("s-{pid}.json"))
}

/// Atomically write a discovery record (`0600`, `O_NOFOLLOW`, temp file + rename).
pub fn write_discovery_record(dir: &Path, record: &DiscoveryRecord) -> io::Result<PathBuf> {
    ensure_secure_dir(dir)?;
    let target = discovery_record_path(dir, record.pid);
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".s-{}-{}-{seq}.tmp", record.pid, now_epoch_ms()));
    let json = serde_json::to_vec_pretty(record)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(&tmp)?;
    file.write_all(&json)?;
    file.sync_all()?;
    drop(file);

    fs::rename(&tmp, &target)?;
    Ok(target)
}

/// Remove a discovery record and its companion Unix socket if present.
pub fn remove_discovery_record(dir: &Path, pid: u32) {
    let _ = fs::remove_file(discovery_record_path(dir, pid));
    let _ = fs::remove_file(dir.join(format!("s-{pid}.sock")));
}

/// List all valid discovery records currently present in `dir`.
pub fn list_discovery_records(dir: &Path) -> io::Result<Vec<(PathBuf, DiscoveryRecord)>> {
    let meta = match fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("invalid bridge directory '{}'", dir.display()),
        ));
    }
    verify_unix_dir_security(dir, &meta)?;

    let mut records = Vec::new();
    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("s-") || !name.ends_with(".json") {
            continue;
        }
        let Ok(file_meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if file_meta.file_type().is_symlink() || !file_meta.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let uid = unsafe { libc::geteuid() };
            if file_meta.uid() != uid {
                continue;
            }
        }
        let Ok(bytes) = fs::read(&path) else { continue };
        if let Ok(record) = serde_json::from_slice::<DiscoveryRecord>(&bytes)
            && record.version == BRIDGE_PROTOCOL_VERSION
        {
            records.push((path, record));
        }
    }
    records.sort_by_key(|(_, r)| std::cmp::Reverse(r.started_at_ms));
    Ok(records)
}

/// Best-effort check whether a PID is still alive on the local machine.
pub fn is_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if rc == 0 {
            return true;
        }
        let err = io::Error::last_os_error();
        matches!(err.raw_os_error(), Some(libc::EPERM))
    }
    #[cfg(windows)]
    {
        windows_is_process_alive(pid)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        true
    }
}

#[cfg(windows)]
fn windows_is_process_alive(pid: u32) -> bool {
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: i32 = 5;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(
            desired_access: u32,
            inherit_handle: i32,
            process_id: u32,
        ) -> *mut std::ffi::c_void;
        fn GetExitCodeProcess(process: *mut std::ffi::c_void, exit_code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED);
        }
        let mut exit_code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut exit_code);
        CloseHandle(handle);
        ok != 0 && exit_code == STILL_ACTIVE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn constant_time_eq_checks_exact_match() {
        assert!(constant_time_eq(b"abcdef012345", b"abcdef012345"));
        assert!(!constant_time_eq(b"abcdef012345", b"abcdef012346"));
        assert!(!constant_time_eq(b"short", b"longer"));
    }

    #[test]
    fn generated_tokens_are_64_hex_and_unique() {
        let a = generate_session_token().expect("token a");
        let b = generate_session_token().expect("token b");
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn read_bounded_line_enforces_limit() {
        let mut cursor = Cursor::new(b"hello world\nsecond\n".as_slice());
        assert_eq!(read_bounded_line(&mut cursor, 32).unwrap().as_deref(), Some("hello world"));
        assert_eq!(read_bounded_line(&mut cursor, 32).unwrap().as_deref(), Some("second"));
        assert_eq!(read_bounded_line(&mut cursor, 32).unwrap(), None);

        let mut oversized = Cursor::new(b"0123456789abcdef\n".as_slice());
        let err = read_bounded_line(&mut oversized, 8).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn discovery_record_atomic_write_list_and_remove() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("amx-test");
        let rec = DiscoveryRecord {
            version: BRIDGE_PROTOCOL_VERSION,
            pid: std::process::id(),
            transport: BridgeTransport::Unix,
            endpoint: "/tmp/test.sock".into(),
            token: generate_session_token().unwrap(),
            workspace_root: "/tmp/ws".into(),
            active_file: Some("/tmp/ws/main.amx".into()),
            started_at_ms: now_epoch_ms(),
        };
        let path = write_discovery_record(&dir, &rec).expect("write");
        assert!(path.exists());

        let listed = list_discovery_records(&dir).expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].1, rec);

        remove_discovery_record(&dir, rec.pid);
        assert!(list_discovery_records(&dir).expect("list after remove").is_empty());
    }

    #[test]
    fn unix_socket_path_enforces_sun_len_cap() {
        let short_dir = PathBuf::from("/tmp/amx-1000");
        assert!(unix_socket_path(&short_dir, 12345).is_some());

        let long_dir = PathBuf::from(format!("/tmp/{}", "a".repeat(100)));
        assert!(unix_socket_path(&long_dir, 12345).is_none());
    }
}
