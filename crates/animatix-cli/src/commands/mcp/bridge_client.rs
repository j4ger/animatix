//! Local IPC client used by `animatix mcp` to discover and talk to a live
//! `animatix-gui` Studio Bridge instance.

use std::io::{self, BufReader, Read, Write};
use std::net::TcpStream;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use animatix_mcp::{
    BridgeAuthAck, BridgeAuthFrame, BridgeRequest, BridgeResponse, BridgeTransport,
    DiscoveryRecord, MAX_BRIDGE_AUTH_BYTES, MAX_BRIDGE_RESPONSE_BYTES, bridge_dir_path,
    is_process_alive, list_discovery_records, read_bounded_line, remove_discovery_record,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const RPC_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug)]
pub enum BridgeClientError {
    /// Failed before transmitting the request frame (safe to rediscover/retry or degrade).
    Connect(io::Error),
    /// Failed after transmitting the request frame (do not blindly replay mutating calls).
    Transport(io::Error),
    Protocol(String),
}

impl std::fmt::Display for BridgeClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect(err) => write!(f, "bridge connect error: {err}"),
            Self::Transport(err) => write!(f, "bridge transport error: {err}"),
            Self::Protocol(msg) => write!(f, "bridge protocol error: {msg}"),
        }
    }
}

/// Active connection metadata for a verified live Studio Bridge instance.
#[derive(Debug, Clone)]
pub struct BridgeClient {
    record: DiscoveryRecord,
}

impl BridgeClient {
    /// Discover a live Studio instance matching `workspace_root` (exact/ancestor
    /// workspace match preferred, else single live instance fallback).
    /// Stale records for dead PIDs owned by the current user are cleaned up.
    pub fn discover(workspace_root: &Path) -> Option<Self> {
        let dir = bridge_dir_path();
        Self::discover_in(&dir, workspace_root)
    }

    pub fn discover_in(dir: &Path, workspace_root: &Path) -> Option<Self> {
        let records = list_discovery_records(dir).ok()?;
        let canonical_ws =
            std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());

        let mut live: Vec<BridgeClient> = Vec::new();
        for (_path, rec) in records {
            if !is_process_alive(rec.pid) {
                remove_discovery_record(dir, rec.pid);
                continue;
            }
            let client = Self {
                record: rec.clone(),
            };
            match client.call(&BridgeRequest::Ping) {
                Ok(BridgeResponse::Ok { data })
                    if data.get("started_at_ms").and_then(|v| v.as_u64())
                        == Some(rec.started_at_ms) =>
                {
                    live.push(client);
                },
                Ok(_) | Err(BridgeClientError::Protocol(_)) => {
                    // PID reuse (`started_at_ms` mismatch) or incompatible stale endpoint.
                    remove_discovery_record(dir, rec.pid);
                },
                Err(BridgeClientError::Connect(err))
                    if matches!(
                        err.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                    ) || !is_process_alive(rec.pid) =>
                {
                    remove_discovery_record(dir, rec.pid);
                },
                Err(_) => {
                    if !is_process_alive(rec.pid) {
                        remove_discovery_record(dir, rec.pid);
                    }
                },
            }
        }

        if live.is_empty() {
            return None;
        }

        // 1. Exact workspace match
        if let Some(exact) =
            live.iter().find(|c| canonical_path(&c.record.workspace_root) == canonical_ws)
        {
            return Some(exact.clone());
        }

        // 2. Ancestor/descendant workspace match
        if let Some(related) = live.iter().find(|c| {
            let rec_ws = canonical_path(&c.record.workspace_root);
            canonical_ws.starts_with(&rec_ws) || rec_ws.starts_with(&canonical_ws)
        }) {
            return Some(related.clone());
        }

        // 3. Single live instance fallback
        if live.len() == 1 {
            return live.into_iter().next();
        }

        None
    }

    /// Execute one authenticated RPC round-trip against the live Studio Bridge.
    pub fn call(&self, request: &BridgeRequest) -> Result<BridgeResponse, BridgeClientError> {
        match self.record.transport {
            BridgeTransport::Unix => {
                #[cfg(unix)]
                {
                    let stream = UnixStream::connect(&self.record.endpoint)
                        .map_err(BridgeClientError::Connect)?;
                    let _ = stream.set_read_timeout(Some(CONNECT_TIMEOUT));
                    let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT));
                    perform_rpc(
                        stream,
                        &self.record.token,
                        self.record.started_at_ms,
                        request,
                        |s| {
                            let _ = s.set_read_timeout(Some(RPC_TIMEOUT));
                            let _ = s.set_write_timeout(Some(RPC_TIMEOUT));
                        },
                    )
                }
                #[cfg(not(unix))]
                {
                    Err(BridgeClientError::Protocol(
                        "Unix domain sockets are not supported on this platform".into(),
                    ))
                }
            },
            BridgeTransport::Tcp => {
                let addr = self.record.endpoint.parse().map_err(|err| {
                    BridgeClientError::Protocol(format!("invalid TCP endpoint: {err}"))
                })?;
                let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
                    .map_err(BridgeClientError::Connect)?;
                let _ = stream.set_nodelay(true);
                let _ = stream.set_read_timeout(Some(CONNECT_TIMEOUT));
                let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT));
                perform_rpc(stream, &self.record.token, self.record.started_at_ms, request, |s| {
                    let _ = s.set_read_timeout(Some(RPC_TIMEOUT));
                    let _ = s.set_write_timeout(Some(RPC_TIMEOUT));
                })
            },
        }
    }
}

fn perform_rpc<S, F>(
    stream: S,
    token: &str,
    expected_started_at_ms: u64,
    request: &BridgeRequest,
    extend_timeout: F,
) -> Result<BridgeResponse, BridgeClientError>
where
    S: Read + Write,
    F: Fn(&S),
{
    let mut reader = BufReader::new(stream);
    let auth_json = serde_json::to_string(&BridgeAuthFrame {
        token: token.to_owned(),
    })
    .map_err(|err| BridgeClientError::Protocol(err.to_string()))?;

    writeln!(reader.get_mut(), "{auth_json}").map_err(BridgeClientError::Connect)?;
    reader.get_mut().flush().map_err(BridgeClientError::Connect)?;

    let ack_line = read_bounded_line(&mut reader, MAX_BRIDGE_AUTH_BYTES)
        .map_err(BridgeClientError::Connect)?
        .ok_or_else(|| {
            BridgeClientError::Connect(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "bridge closed connection during authentication",
            ))
        })?;
    let ack: BridgeAuthAck = serde_json::from_str(&ack_line)
        .map_err(|err| BridgeClientError::Protocol(format!("invalid auth ack: {err}")))?;
    if !ack.ok || ack.started_at_ms != expected_started_at_ms {
        return Err(BridgeClientError::Protocol(
            "bridge authentication or instance identity mismatch".into(),
        ));
    }

    extend_timeout(reader.get_ref());

    let req_json = serde_json::to_string(request)
        .map_err(|err| BridgeClientError::Protocol(err.to_string()))?;
    writeln!(reader.get_mut(), "{req_json}").map_err(BridgeClientError::Transport)?;
    reader.get_mut().flush().map_err(BridgeClientError::Transport)?;

    let resp_line = read_bounded_line(&mut reader, MAX_BRIDGE_RESPONSE_BYTES)
        .map_err(BridgeClientError::Transport)?
        .ok_or_else(|| {
            BridgeClientError::Transport(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "bridge closed connection before sending response",
            ))
        })?;
    serde_json::from_str(&resp_line)
        .map_err(|err| BridgeClientError::Protocol(format!("invalid bridge response: {err}")))
}

fn canonical_path(raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    std::fs::canonicalize(&p).unwrap_or(p)
}
