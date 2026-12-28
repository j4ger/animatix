//! Live Studio Bridge server embedded in `animatix-gui`.
//!
//! Exposes a zero-UI-wait read channel (`Arc<RwLock<PublishedStudioState>>`)
//! and a Compile-Before-Commit write channel (`crossbeam-channel` drained at
//! the top of `GuiShell::prepare_frame()`) over a private local UDS/TCP socket.

mod snapshot;
pub(crate) use self::snapshot::acquire_global_modal_guard;
#[cfg(test)]
mod tests;
mod transport;
mod write_path;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crossbeam_channel::{Receiver, Sender};

use crate::app::GuiShell;
use crate::app::stores::{DocumentStore, PreviewStore, UiStore, WorkspaceStore};

use snapshot::SharedBridgeState;
use transport::ListenerHandle;
use write_path::{PendingBridgeCommand, apply_pending_command};

/// RAII guard marking that a blocking native `rfd::FileDialog` is open.
pub(crate) struct ModalBusyGuard {
    shared: Arc<SharedBridgeState>,
}

impl Drop for ModalBusyGuard {
    fn drop(&mut self) {
        self.shared.native_modal_count.fetch_sub(1, Ordering::Release);
    }
}

/// Live Studio Bridge owned by `GuiShell`.
pub(crate) struct StudioBridge {
    shared: Arc<SharedBridgeState>,
    write_tx: Sender<PendingBridgeCommand>,
    write_rx: Receiver<PendingBridgeCommand>,
    listener: Option<ListenerHandle>,
    bridge_dir_override: Option<PathBuf>,
    last_workspace_root: PathBuf,
    last_active_file: PathBuf,
}

impl StudioBridge {
    pub(crate) fn new(
        document_store: &DocumentStore,
        workspace_store: &WorkspaceStore,
        preview_store: &PreviewStore,
        ui_store: &UiStore,
        start_enabled: bool,
    ) -> Self {
        let shared = Arc::new(SharedBridgeState::new(
            document_store,
            workspace_store,
            preview_store,
            ui_store,
        ));
        let (write_tx, write_rx) = crossbeam_channel::bounded(8);
        let workspace_root = workspace_store.workspace_root.clone();
        let active_file = document_store.source.file_path().to_path_buf();

        let listener = if start_enabled {
            match transport::start_listener(
                Arc::clone(&shared),
                write_tx.clone(),
                &workspace_root,
                &active_file,
                None,
            ) {
                Ok(handle) => Some(handle),
                Err(err) => {
                    tracing::warn!("Failed to start Live Studio MCP bridge: {err}");
                    None
                },
            }
        } else {
            None
        };

        Self {
            shared,
            write_tx,
            write_rx,
            listener,
            bridge_dir_override: None,
            last_workspace_root: workspace_root,
            last_active_file: active_file,
        }
    }

    pub(crate) fn set_repaint<F: Fn() + Send + Sync + 'static>(&self, cb: F) {
        self.shared.set_repaint(cb);
    }

    pub(crate) fn is_running(&self) -> bool {
        self.listener.is_some()
    }

    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        if enabled && self.listener.is_none() {
            match transport::start_listener(
                Arc::clone(&self.shared),
                self.write_tx.clone(),
                &self.last_workspace_root,
                &self.last_active_file,
                self.bridge_dir_override.as_deref(),
            ) {
                Ok(handle) => self.listener = Some(handle),
                Err(err) => tracing::warn!("Failed to start Live Studio MCP bridge: {err}"),
            }
        } else if !enabled && let Some(handle) = self.listener.take() {
            handle.stop();
        }
    }

    /// Acquire an RAII guard before opening a blocking `rfd::FileDialog`.
    pub(crate) fn modal_guard(&self) -> ModalBusyGuard {
        self.shared.native_modal_count.fetch_add(1, Ordering::AcqRel);
        ModalBusyGuard {
            shared: Arc::clone(&self.shared),
        }
    }

    pub(crate) fn shutdown(&mut self) {
        if let Some(handle) = self.listener.take() {
            handle.stop();
        }
    }

    #[cfg(test)]
    pub(crate) fn set_bridge_dir_override(&mut self, dir: PathBuf) {
        self.bridge_dir_override = Some(dir);
    }

    #[cfg(test)]
    pub(crate) fn endpoint_and_token(
        &self,
    ) -> Option<(animatix_mcp::BridgeTransport, String, String, u64)> {
        self.listener
            .as_ref()
            .map(|h| (h.transport, h.endpoint.clone(), h.token.clone(), h.started_at_ms))
    }
}

impl GuiShell {
    /// Acquire a modal-busy guard around blocking native `rfd::FileDialog` calls.
    pub(crate) fn mcp_bridge_modal_guard(&self) -> ModalBusyGuard {
        self.mcp_bridge.modal_guard()
    }

    /// Reconcile the Settings toggle, refresh heartbeat & published state, and
    /// drain any queued MCP write commands at the top of `prepare_frame()`.
    pub(crate) fn poll_mcp_bridge(&mut self) {
        let want_enabled = self.ui_store.view.mcp_bridge_enabled;
        if want_enabled != self.mcp_bridge.is_running() {
            self.mcp_bridge.set_enabled(want_enabled);
        }

        if !self.mcp_bridge.is_running() {
            while self.mcp_bridge.write_rx.try_recv().is_ok() {}
            return;
        }

        self.mcp_bridge.shared.touch_heartbeat();
        self.mcp_bridge.shared.sync_from_shell(self);

        let mut drained = Vec::new();
        while let Ok(cmd) = self.mcp_bridge.write_rx.try_recv() {
            if !cmd.is_caller_gone() {
                drained.push(cmd);
            }
        }
        let had_writes = !drained.is_empty();
        for cmd in drained {
            apply_pending_command(self, cmd);
        }
        if had_writes {
            self.mcp_bridge.shared.sync_from_shell(self);
        }

        let ws = self.workspace_store.workspace_root.clone();
        let active = self.document_store.source.file_path().to_path_buf();
        if ws != self.mcp_bridge.last_workspace_root || active != self.mcp_bridge.last_active_file {
            self.mcp_bridge.last_workspace_root = ws.clone();
            self.mcp_bridge.last_active_file = active.clone();
            if let Some(listener) = &self.mcp_bridge.listener {
                listener.update_discovery(&ws, &active);
            }
        }
    }
}
