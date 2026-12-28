//! Synchronous local IPC listener (short-path `0700` UDS with loopback TCP
//! fallback) and per-connection constant-time bearer-token authentication.

use std::io::{self, BufReader, Read, Write};
use std::net::TcpListener;
#[cfg(unix)]
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;
use std::time::Instant;

use animatix_mcp::{
    BRIDGE_PROTOCOL_VERSION, BridgeAuthAck, BridgeAuthFrame, BridgeRequest, BridgeResponse,
    BridgeTransport, DiscoveryRecord, MAX_BRIDGE_AUTH_BYTES, MAX_BRIDGE_REQUEST_BYTES,
    constant_time_eq, ensure_bridge_dir, generate_session_token, now_epoch_ms,
    read_bounded_line_with_deadline, remove_discovery_record, unix_socket_path,
    write_discovery_record,
};
use crossbeam_channel::Sender;
use serde_json::json;

use super::snapshot::SharedBridgeState;
use super::write_path::{
    EditOptions, PendingBridgeCommand, prepare_patch_edit, prepare_replace_edit,
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const UI_COMMIT_TIMEOUT: Duration = Duration::from_millis(1500);
const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(25);
const SOCKET_POLL_SLICE: Duration = Duration::from_millis(200);
const MAX_CONCURRENT_CONNECTIONS: usize = 8;

pub(crate) struct ListenerHandle {
    pub dir: PathBuf,
    pub pid: u32,
    pub transport: BridgeTransport,
    pub endpoint: String,
    pub token: String,
    pub started_at_ms: u64,
    shutdown: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl ListenerHandle {
    pub(crate) fn update_discovery(&self, workspace_root: &Path, active_file: &Path) {
        let record = DiscoveryRecord {
            version: BRIDGE_PROTOCOL_VERSION,
            pid: self.pid,
            transport: self.transport,
            endpoint: self.endpoint.clone(),
            token: self.token.clone(),
            workspace_root: workspace_root.display().to_string(),
            active_file: Some(active_file.display().to_string()),
            started_at_ms: self.started_at_ms,
        };
        if let Err(err) = write_discovery_record(&self.dir, &record) {
            tracing::warn!("Failed to update MCP bridge discovery record: {err}");
        }
    }

    pub(crate) fn stop(mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        remove_discovery_record(&self.dir, self.pid);
    }
}

impl Drop for ListenerHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        remove_discovery_record(&self.dir, self.pid);
    }
}

enum BoundListener {
    #[cfg(unix)]
    Unix(UnixListener, PathBuf),
    Tcp(TcpListener, String),
}

/// Bind the local bridge socket, write the atomic discovery record, and spawn
/// the background accept thread.
pub(crate) fn start_listener(
    shared: Arc<SharedBridgeState>,
    write_tx: Sender<PendingBridgeCommand>,
    workspace_root: &Path,
    active_file: &Path,
    dir_override: Option<&Path>,
) -> io::Result<ListenerHandle> {
    let dir = match dir_override {
        Some(custom) => {
            std::fs::create_dir_all(custom)?;
            custom.to_path_buf()
        },
        None => ensure_bridge_dir()?,
    };
    let pid = std::process::id();
    let token = generate_session_token()?;
    let started_at_ms = now_epoch_ms();

    let listener = bind_local_listener(&dir, pid)?;
    let (transport, endpoint) = match &listener {
        #[cfg(unix)]
        BoundListener::Unix(_, path) => (BridgeTransport::Unix, path.display().to_string()),
        BoundListener::Tcp(_, addr) => (BridgeTransport::Tcp, addr.clone()),
    };

    let record = DiscoveryRecord {
        version: BRIDGE_PROTOCOL_VERSION,
        pid,
        transport,
        endpoint: endpoint.clone(),
        token: token.clone(),
        workspace_root: workspace_root.display().to_string(),
        active_file: Some(active_file.display().to_string()),
        started_at_ms,
    };
    write_discovery_record(&dir, &record)?;

    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_bg = Arc::clone(&shutdown);
    let token_bg = token.clone();

    let thread = thread::Builder::new().name("animatix-mcp-bridge".into()).spawn(move || {
        accept_loop(listener, shared, write_tx, token_bg, started_at_ms, shutdown_bg);
    })?;

    Ok(ListenerHandle {
        dir,
        pid,
        transport,
        endpoint,
        token,
        started_at_ms,
        shutdown,
        thread: Some(thread),
    })
}

fn bind_local_listener(dir: &Path, pid: u32) -> io::Result<BoundListener> {
    #[cfg(unix)]
    if let Some(sock_path) = unix_socket_path(dir, pid) {
        let _ = std::fs::remove_file(&sock_path);
        match UnixListener::bind(&sock_path) {
            Ok(listener) => {
                use std::os::unix::fs::PermissionsExt;
                if let Err(err) =
                    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600))
                {
                    tracing::warn!(
                        "Failed to set 0600 permissions on MCP bridge socket '{}': {err}",
                        sock_path.display()
                    );
                }
                listener.set_nonblocking(true)?;
                return Ok(BoundListener::Unix(listener, sock_path));
            },
            Err(err) => {
                tracing::warn!(
                    "Unix socket bind failed at '{}': {err}; falling back to loopback TCP",
                    sock_path.display()
                );
            },
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?.to_string();
    listener.set_nonblocking(true)?;
    Ok(BoundListener::Tcp(listener, addr))
}

struct ActiveConnGuard(Arc<AtomicUsize>);

impl Drop for ActiveConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire_conn_slot(counter: &Arc<AtomicUsize>) -> Option<ActiveConnGuard> {
    let mut current = counter.load(Ordering::Acquire);
    while current < MAX_CONCURRENT_CONNECTIONS {
        match counter.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return Some(ActiveConnGuard(Arc::clone(counter))),
            Err(observed) => current = observed,
        }
    }
    None
}

fn accept_loop(
    listener: BoundListener,
    shared: Arc<SharedBridgeState>,
    write_tx: Sender<PendingBridgeCommand>,
    token: String,
    started_at_ms: u64,
    shutdown: Arc<AtomicBool>,
) {
    let active_conns = Arc::new(AtomicUsize::new(0));
    while !shutdown.load(Ordering::Acquire) {
        match &listener {
            #[cfg(unix)]
            BoundListener::Unix(unix_listener, _) => match unix_listener.accept() {
                Ok((stream, _)) => {
                    let Some(guard) = try_acquire_conn_slot(&active_conns) else {
                        drop(stream);
                        continue;
                    };
                    if let Err(err) = stream.set_nonblocking(false) {
                        tracing::debug!("MCP bridge Unix set_nonblocking failed: {err}");
                    }
                    if let Err(err) = stream.set_read_timeout(Some(SOCKET_POLL_SLICE)) {
                        tracing::debug!("MCP bridge Unix set_read_timeout failed: {err}");
                    }
                    if let Err(err) = stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT)) {
                        tracing::debug!("MCP bridge Unix set_write_timeout failed: {err}");
                    }
                    let shared = Arc::clone(&shared);
                    let write_tx = write_tx.clone();
                    let token = token.clone();
                    let shutdown = Arc::clone(&shutdown);
                    if let Err(err) =
                        thread::Builder::new().name("animatix-mcp-conn".into()).spawn(move || {
                            let _guard = guard;
                            handle_connection(
                                stream,
                                &shared,
                                &write_tx,
                                &token,
                                started_at_ms,
                                &shutdown,
                                |s, dur| {
                                    if let Err(err) = s.set_write_timeout(Some(dur)) {
                                        tracing::debug!(
                                            "MCP bridge Unix set_write_timeout failed: {err}"
                                        );
                                    }
                                },
                            );
                        })
                    {
                        tracing::warn!("MCP bridge failed to spawn Unix connection thread: {err}");
                    }
                },
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(ACCEPT_POLL_INTERVAL);
                },
                Err(err) => {
                    tracing::warn!("MCP bridge Unix accept error: {err}");
                    thread::sleep(ACCEPT_POLL_INTERVAL);
                },
            },
            BoundListener::Tcp(tcp_listener, _) => match tcp_listener.accept() {
                Ok((stream, _)) => {
                    let Some(guard) = try_acquire_conn_slot(&active_conns) else {
                        drop(stream);
                        continue;
                    };
                    if let Err(err) = stream.set_nonblocking(false) {
                        tracing::debug!("MCP bridge TCP set_nonblocking failed: {err}");
                    }
                    if let Err(err) = stream.set_nodelay(true) {
                        tracing::debug!("MCP bridge TCP set_nodelay failed: {err}");
                    }
                    if let Err(err) = stream.set_read_timeout(Some(SOCKET_POLL_SLICE)) {
                        tracing::debug!("MCP bridge TCP set_read_timeout failed: {err}");
                    }
                    if let Err(err) = stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT)) {
                        tracing::debug!("MCP bridge TCP set_write_timeout failed: {err}");
                    }
                    let shared = Arc::clone(&shared);
                    let write_tx = write_tx.clone();
                    let token = token.clone();
                    let shutdown = Arc::clone(&shutdown);
                    if let Err(err) =
                        thread::Builder::new().name("animatix-mcp-conn".into()).spawn(move || {
                            let _guard = guard;
                            handle_connection(
                                stream,
                                &shared,
                                &write_tx,
                                &token,
                                started_at_ms,
                                &shutdown,
                                |s, dur| {
                                    if let Err(err) = s.set_write_timeout(Some(dur)) {
                                        tracing::debug!(
                                            "MCP bridge TCP set_write_timeout failed: {err}"
                                        );
                                    }
                                },
                            );
                        })
                    {
                        tracing::warn!("MCP bridge failed to spawn TCP connection thread: {err}");
                    }
                },
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(ACCEPT_POLL_INTERVAL);
                },
                Err(err) => {
                    tracing::warn!("MCP bridge TCP accept error: {err}");
                    thread::sleep(ACCEPT_POLL_INTERVAL);
                },
            },
        }
    }
}

fn handle_connection<S, F>(
    stream: S,
    shared: &SharedBridgeState,
    write_tx: &Sender<PendingBridgeCommand>,
    expected_token: &str,
    started_at_ms: u64,
    shutdown: &AtomicBool,
    set_write_timeout: F,
) where
    S: Read + Write,
    F: Fn(&S, Duration),
{
    let mut reader = BufReader::new(stream);
    let auth_deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let Ok(Some(auth_line)) = read_bounded_line_with_deadline(
        &mut reader,
        MAX_BRIDGE_AUTH_BYTES,
        auth_deadline,
        Some(shutdown),
    ) else {
        return;
    };
    let Ok(auth) = serde_json::from_str::<BridgeAuthFrame>(&auth_line) else {
        return;
    };
    if !constant_time_eq(auth.token.as_bytes(), expected_token.as_bytes()) {
        return;
    }

    let ack = BridgeAuthAck {
        ok: true,
        started_at_ms,
    };
    let Ok(ack_json) = serde_json::to_string(&ack) else {
        return;
    };
    if writeln!(reader.get_mut(), "{ack_json}").is_err() || reader.get_mut().flush().is_err() {
        return;
    }

    set_write_timeout(reader.get_ref(), REQUEST_TIMEOUT);

    let req_deadline = Instant::now() + REQUEST_TIMEOUT;
    let req_line = match read_bounded_line_with_deadline(
        &mut reader,
        MAX_BRIDGE_REQUEST_BYTES,
        req_deadline,
        Some(shutdown),
    ) {
        Ok(Some(line)) => line,
        _ => return,
    };
    let response = match serde_json::from_str::<BridgeRequest>(&req_line) {
        Ok(req) => dispatch_request(req, shared, write_tx, started_at_ms),
        Err(err) => {
            BridgeResponse::err("INVALID_PARAMS", format!("invalid bridge request: {err}"), None)
        },
    };

    if let Ok(resp_json) = serde_json::to_string(&response) {
        if let Err(err) = writeln!(reader.get_mut(), "{resp_json}") {
            tracing::debug!("MCP bridge failed to write response: {err}");
        } else if let Err(err) = reader.get_mut().flush() {
            tracing::debug!("MCP bridge failed to flush response: {err}");
        }
    }
}

fn dispatch_request(
    req: BridgeRequest,
    shared: &SharedBridgeState,
    write_tx: &Sender<PendingBridgeCommand>,
    started_at_ms: u64,
) -> BridgeResponse {
    match req {
        BridgeRequest::Ping => {
            let Ok(pub_state) = shared.published.read() else {
                return BridgeResponse::err("INTERNAL", "bridge state lock poisoned", None);
            };
            BridgeResponse::ok(json!({
                "started_at_ms": started_at_ms,
                "workspace_root": pub_state.workspace_root.display().to_string(),
                "active_file": pub_state.active_file.display().to_string(),
            }))
        },
        BridgeRequest::GetStudioState => {
            let Ok(pub_state) = shared.published.read() else {
                return BridgeResponse::err("INTERNAL", "bridge state lock poisoned", None);
            };
            BridgeResponse::ok(pub_state.state_json.clone())
        },
        BridgeRequest::GetActiveSource => {
            let Ok(snap) = shared.compile.read() else {
                return BridgeResponse::err("INTERNAL", "compile snapshot lock poisoned", None);
            };
            BridgeResponse::ok(json!({
                "path": snap.file_path.display().to_string(),
                "source": snap.source_text,
                "is_dirty": snap.is_dirty,
                "epoch": snap.epoch.0,
                "source_revision": snap.source_revision,
            }))
        },
        BridgeRequest::ApplyPatch {
            path,
            hunks,
            allow_diagnostics,
            allow_drop_narration,
            save_policy,
            auto_seek,
            expected_sha256,
        } => {
            if let Some(err) = check_write_preconditions(shared) {
                return err;
            }
            let snap = match shared.compile.read() {
                Ok(guard) => guard.clone(),
                Err(_) => {
                    return BridgeResponse::err("INTERNAL", "compile snapshot lock poisoned", None);
                },
            };
            let options = EditOptions {
                allow_diagnostics,
                allow_drop_narration,
                save_policy,
                auto_seek,
                expected_sha256: expected_sha256.as_deref(),
            };
            let prepared = match prepare_patch_edit(&snap, &path, &hunks, options) {
                Ok(p) => p,
                Err(resp) => return resp,
            };
            send_to_ui_thread(shared, write_tx, |reply, canceled| {
                PendingBridgeCommand::CommitEdit {
                    prepared: Box::new(prepared),
                    reply,
                    canceled,
                }
            })
        },
        BridgeRequest::ReplaceScene {
            path,
            code,
            allow_diagnostics,
            allow_drop_narration,
            save_policy,
            auto_seek,
            expected_sha256,
        } => {
            if let Some(err) = check_write_preconditions(shared) {
                return err;
            }
            let snap = match shared.compile.read() {
                Ok(guard) => guard.clone(),
                Err(_) => {
                    return BridgeResponse::err("INTERNAL", "compile snapshot lock poisoned", None);
                },
            };
            let options = EditOptions {
                allow_diagnostics,
                allow_drop_narration,
                save_policy,
                auto_seek,
                expected_sha256: expected_sha256.as_deref(),
            };
            let prepared = match prepare_replace_edit(&snap, &path, &code, options) {
                Ok(p) => p,
                Err(resp) => return resp,
            };
            send_to_ui_thread(shared, write_tx, |reply, canceled| {
                PendingBridgeCommand::CommitEdit {
                    prepared: Box::new(prepared),
                    reply,
                    canceled,
                }
            })
        },
        BridgeRequest::SeekPreview {
            time_sec,
            scene,
            select_actor,
        } => {
            if let Some(err) = check_write_preconditions(shared) {
                return err;
            }
            send_to_ui_thread(shared, write_tx, |reply, canceled| {
                PendingBridgeCommand::SeekPreview {
                    time_sec,
                    scene,
                    select_actor,
                    reply,
                    canceled,
                }
            })
        },
    }
}

fn check_write_preconditions(shared: &SharedBridgeState) -> Option<BridgeResponse> {
    if shared.is_recovery_pending() {
        return Some(BridgeResponse::err(
            "STUDIO_RECOVERY_PENDING",
            "Studio has a pending crash-recovery dialog; resolve it before editing",
            None,
        ));
    }
    if shared.is_modal_busy() {
        return Some(BridgeResponse::err(
            "STUDIO_BUSY_MODAL",
            "Studio is currently blocked by a modal or native file dialog",
            None,
        ));
    }
    None
}

fn send_to_ui_thread<F>(
    shared: &SharedBridgeState,
    write_tx: &Sender<PendingBridgeCommand>,
    build: F,
) -> BridgeResponse
where
    F: FnOnce(Sender<BridgeResponse>, Arc<AtomicBool>) -> PendingBridgeCommand,
{
    let (reply_tx, reply_rx) = crossbeam_channel::bounded(1);
    let canceled = Arc::new(AtomicBool::new(false));
    let before_hb = shared.heartbeat_seq();
    match write_tx.try_send(build(reply_tx, Arc::clone(&canceled))) {
        Ok(()) => {},
        Err(crossbeam_channel::TrySendError::Full(_)) => {
            return BridgeResponse::err(
                "STUDIO_BUSY",
                "Studio UI bridge queue is full; retry shortly",
                None,
            );
        },
        Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
            return BridgeResponse::err("INTERNAL", "Studio UI bridge queue is closed", None);
        },
    }
    shared.request_repaint();

    match reply_rx.recv_timeout(UI_COMMIT_TIMEOUT) {
        Ok(resp) => resp,
        Err(_) => {
            canceled.store(true, Ordering::Release);
            let after_hb = shared.heartbeat_seq();
            let detail = if after_hb == before_hb {
                "Studio UI frame loop is suspended (window may be minimized or occluded); restore Studio window or use `--headless`"
            } else {
                "Studio UI thread did not complete the bridge request within 1.5s"
            };
            BridgeResponse::err("STUDIO_WINDOW_SUSPENDED", detail, None)
        },
    }
}
