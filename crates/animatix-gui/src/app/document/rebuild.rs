//! Rebuilds source snapshots off-thread; the UI decides whether to accept each result.

use std::path::PathBuf;
use std::thread;
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender};

use super::DocumentSession;
use crate::app::document::rebuild_output::{RebuildFailure, RebuildOutput};
use crate::app::document::version::{
    CancellationSource, CancellationToken, SourceEpoch, SourceHash,
};

/// Token identifying a specific rebuild request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RebuildToken(pub u64);

/// A request sent to the rebuild worker.
pub struct RebuildRequest {
    pub token: RebuildToken,
    pub source_epoch: SourceEpoch,
    pub source_hash: SourceHash,
    pub file_path: PathBuf,
    pub source_text: String,
    /// Asset cache carried from the previous successful build. `None` on the
    /// first build or when the previous build had no renderable timeline.
    pub asset_cache: Option<std::sync::Arc<animatix::timeline::assets::AssetCache>>,
    /// Scene-independent modifier IR from the last accepted rebuild.
    pub modifier_ir_caches: Vec<super::session_rebuild::ModifierIrCache>,
    pub draft_cues: Vec<animatix::narration::DraftCueTime>,
    /// Shared document extension context; the worker never reloads plugins.
    pub extension_context: std::sync::Arc<animatix::extension_context::ExtensionContext>,
    /// Analyzer manifest for the shared extension context.
    pub extension_manifest: animatix_analyzer::ExtensionManifest,
    /// Workspace root used for relative asset URL resolution.
    pub workspace_root: Option<PathBuf>,
    /// Plugin context generation; stale responses are discarded by the UI.
    pub plugin_epoch: u64,
    pub cancellation: CancellationToken,
}

/// A response from the rebuild worker.
pub struct RebuildResponse {
    pub token: RebuildToken,
    pub source_epoch: SourceEpoch,
    pub source_hash: SourceHash,
    pub plugin_epoch: u64,
    pub result: Result<RebuildOutput, RebuildFailure>,
    pub(crate) build_sources: Option<animatix_syntax::module::DiskSources>,
    pub elapsed_ms: f32,
}

/// The rebuild worker runs on a dedicated thread.
pub struct RebuildWorker {
    request_tx: Option<Sender<RebuildRequest>>,
    response_rx: Receiver<RebuildResponse>,
    cancel_source: CancellationSource,
    next_token: u64,
    handle: Option<thread::JoinHandle<()>>,
}

impl RebuildWorker {
    /// Start a new rebuild worker on a background thread.
    pub fn start() -> Self {
        let (req_tx, req_rx) = crossbeam_channel::unbounded::<RebuildRequest>();
        let (res_tx, res_rx) = crossbeam_channel::bounded::<RebuildResponse>(4);

        let handle = thread::Builder::new().name("animatix-rebuild".into()).spawn(move || {
            Self::worker_loop(req_rx, res_tx);
        });

        match handle {
            Ok(handle) => Self {
                request_tx: Some(req_tx),
                response_rx: res_rx,
                cancel_source: CancellationSource::new(),
                next_token: 0,
                handle: Some(handle),
            },
            Err(err) => {
                tracing::error!("Failed to spawn rebuild worker thread: {err}");
                Self {
                    request_tx: None,
                    response_rx: res_rx,
                    cancel_source: CancellationSource::new(),
                    next_token: 0,
                    handle: None,
                }
            },
        }
    }

    /// Restart the worker after a panic, spawn failure, or channel loss.
    /// Returns whether a request channel is available; retry submission if not.
    fn ensure_worker(&mut self) -> bool {
        let request_channel_lost = self.request_tx.is_none();
        let thread_finished = self.handle.as_ref().is_some_and(|handle| handle.is_finished());
        if !request_channel_lost && !thread_finished {
            return true;
        }

        // Do not join: the old worker may still be draining and would block the UI.
        self.handle.take();

        let (req_tx, req_rx) = crossbeam_channel::unbounded::<RebuildRequest>();
        let (res_tx, res_rx) = crossbeam_channel::bounded::<RebuildResponse>(4);
        match thread::Builder::new().name("animatix-rebuild".into()).spawn(move || {
            Self::worker_loop(req_rx, res_tx);
        }) {
            Ok(handle) => {
                self.request_tx = Some(req_tx);
                self.response_rx = res_rx;
                self.handle = Some(handle);
                true
            },
            Err(err) => {
                tracing::error!("Failed to restart rebuild worker thread: {err}");
                self.request_tx = None;
                self.response_rx = res_rx;
                self.handle = None;
                false
            },
        }
    }

    /// Submit a rebuild request. Previous requests with lower tokens are
    /// automatically cancelled.
    pub fn submit(
        &mut self,
        source: &crate::app::stores::SourceStore,
    ) -> Result<RebuildToken, String> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        source.text().hash(&mut hasher);
        let hash = hasher.finish();

        self.next_token += 1;
        self.cancel_source.cancel(self.next_token);

        let request = RebuildRequest {
            token: RebuildToken(self.next_token),
            source_epoch: source.epoch(),
            source_hash: SourceHash(hash),
            file_path: source.file_path().to_path_buf(),
            source_text: source.text().to_string(),
            asset_cache: if source.media_changed {
                None
            } else {
                source.document.asset_cache()
            },
            modifier_ir_caches: source.document.modifier_ir_caches(),
            draft_cues: source.editor.draft_narration_cues().to_vec(),
            extension_context: source.document.extension_context.clone(),
            extension_manifest: source.document.extension_manifest.clone(),
            workspace_root: source.document.workspace_root.clone(),
            plugin_epoch: source.document.plugin_epoch,
            cancellation: self.cancel_source.token(),
        };

        if !self.ensure_worker() {
            return Err("rebuild worker is not running".to_string());
        }

        let Some(tx) = self.request_tx.as_ref() else {
            return Err("rebuild worker is not running".to_string());
        };

        tx.send(request)
            .map_err(|err| format!("Failed to submit rebuild request: {err}"))?;
        Ok(RebuildToken(self.next_token))
    }

    /// Poll for completed rebuild responses. Returns all available responses.
    pub fn poll(&mut self) -> Vec<RebuildResponse> {
        let mut responses = Vec::new();
        while let Ok(response) = self.response_rx.try_recv() {
            responses.push(response);
        }
        responses
    }

    #[cfg(test)]
    pub(crate) fn wait_for_response(&self) -> RebuildResponse {
        self.response_rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("rebuild worker response")
    }

    fn worker_loop(req_rx: Receiver<RebuildRequest>, res_tx: Sender<RebuildResponse>) {
        while let Ok(request) = req_rx.recv() {
            let start = Instant::now();

            if request.cancellation.is_cancelled() {
                let _ = res_tx.send(cancelled_response(request, start));
                continue;
            }

            let mut session = match DocumentSession::from_source_with_extension(
                request.file_path.clone(),
                request.source_text.clone(),
                request.extension_context.clone(),
                request.extension_manifest.clone(),
                request.workspace_root.clone(),
            ) {
                Ok(s) => s,
                Err(_) => {
                    let _ = res_tx.send(RebuildResponse {
                        token: request.token,
                        source_epoch: request.source_epoch,
                        source_hash: request.source_hash,
                        plugin_epoch: request.plugin_epoch,
                        build_sources: None,
                        result: Err(RebuildFailure {
                            error: "failed to create document session".into(),
                            diagnostics: Vec::new(),
                            partial_source_index: None,
                            transcript_paths: Default::default(),
                        }),
                        elapsed_ms: start.elapsed().as_secs_f32() * 1000.0,
                    });
                    continue;
                },
            };

            if request.cancellation.is_cancelled() {
                let _ = res_tx.send(cancelled_response(request, start));
                continue;
            }

            let asset_cache = request.asset_cache.clone();
            let rebuild_result = session.rebuild_with_caches(
                asset_cache,
                &request.modifier_ir_caches,
                &request.draft_cues,
            );

            if request.cancellation.is_cancelled() {
                let _ = res_tx.send(cancelled_response(request, start));
                continue;
            }

            let elapsed_ms = start.elapsed().as_secs_f32() * 1000.0;

            let result = match rebuild_result {
                Ok(()) => {
                    let duration_s = session.duration_s;
                    let scene_dimensions = session.scene_dimensions;

                    Ok(RebuildOutput {
                        raw_statements: session.raw_statements.unwrap_or_default(),
                        expanded_statements: session.expanded_statements.unwrap_or_default(),
                        namespaces: session.namespaces,
                        components: session.components,
                        module_fns: session.module_fns,
                        source_index: session.source_index.unwrap_or_default(),
                        timeline: session.timeline,
                        composition: session.composition,
                        diagnostics: session.diagnostics,
                        source_timing: session.source_timing,
                        duration_s,
                        scene_dimensions,
                    })
                },
                Err(e) => Err(RebuildFailure {
                    error: e.to_string(),
                    diagnostics: session.diagnostics,
                    partial_source_index: session.source_index,
                    transcript_paths: session.failed_transcript_paths,
                }),
            };

            let _ = res_tx.send(RebuildResponse {
                token: request.token,
                source_epoch: request.source_epoch,
                source_hash: request.source_hash,
                plugin_epoch: request.plugin_epoch,
                build_sources: Some(session.build_sources),
                result,
                elapsed_ms,
            });
        }
    }
}

fn cancelled_response(request: RebuildRequest, start: Instant) -> RebuildResponse {
    RebuildResponse {
        token: request.token,
        source_epoch: request.source_epoch,
        source_hash: request.source_hash,
        plugin_epoch: request.plugin_epoch,
        build_sources: None,
        result: Err(RebuildFailure {
            error: "rebuild cancelled".to_string(),
            diagnostics: Vec::new(),
            partial_source_index: None,
            transcript_paths: Default::default(),
        }),
        elapsed_ms: start.elapsed().as_secs_f32() * 1000.0,
    }
}

impl Drop for RebuildWorker {
    fn drop(&mut self) {
        // Cancel without joining; a long non-cancellable rebuild must not block shutdown.
        self.cancel_source.cancel(self.next_token + 1);
        self.request_tx.take();
        self.handle.take();
    }
}

#[cfg(test)]
mod tests {
    use super::DocumentSession;
    use super::*;
    use crate::app::stores::SourceStore;
    use crate::editor::EditorBuffer;

    #[test]
    fn test_submit_returns_token() {
        let mut worker = RebuildWorker::start();

        let doc =
            DocumentSession::from_source(std::path::PathBuf::from("test.amx"), "#0s\n".to_string())
                .expect("create session");
        let editor = EditorBuffer::new(&doc.file_path, doc.source_text.clone());
        let source = SourceStore::new(doc, editor);

        let token = worker.submit(&source).expect("submit should succeed");
        assert!(token.0 > 0, "submit should return a token with positive value");
    }

    #[test]
    fn submit_restarts_worker_when_channel_is_missing() {
        let mut worker = RebuildWorker::start();
        worker.request_tx = None;

        let doc =
            DocumentSession::from_source(std::path::PathBuf::from("test.amx"), "#0s\n".to_string())
                .expect("create session");
        let editor = EditorBuffer::new(&doc.file_path, doc.source_text.clone());
        let source = SourceStore::new(doc, editor);

        let token = worker.submit(&source).expect("submit should restart worker");
        assert!(token.0 > 0, "submit should return a token after restart");
    }

    #[test]
    fn cancelled_request_receives_cancelled_response() {
        let (req_tx, req_rx) = crossbeam_channel::unbounded::<RebuildRequest>();
        let (res_tx, res_rx) = crossbeam_channel::bounded::<RebuildResponse>(4);
        let handle = std::thread::spawn(move || RebuildWorker::worker_loop(req_rx, res_tx));

        let cancel_source = CancellationSource::new();
        let token = cancel_source.token();
        cancel_source.cancel(1);
        req_tx
            .send(RebuildRequest {
                token: RebuildToken(7),
                source_epoch: SourceEpoch(2),
                source_hash: SourceHash(99),
                file_path: std::path::PathBuf::from("test.amx"),
                source_text: "#0s\n".to_string(),
                asset_cache: None,
                modifier_ir_caches: Vec::new(),
                draft_cues: Vec::new(),
                extension_context: std::sync::Arc::new(
                    animatix::extension_context::ExtensionContext::new(),
                ),
                extension_manifest: animatix_analyzer::ExtensionManifest::default(),
                workspace_root: None,
                plugin_epoch: 3,
                cancellation: token,
            })
            .expect("send request");

        let response = res_rx.recv().expect("cancelled request should produce a response");
        assert_eq!(response.token, RebuildToken(7));
        match response.result {
            Err(failure) => {
                assert_eq!(failure.error, "rebuild cancelled");
            },
            Ok(_) => panic!("cancelled request should report cancellation"),
        }

        drop(req_tx);
        handle.join().expect("worker loop should exit");
    }

    #[test]
    fn test_worker_drop_does_not_hang() {
        let mut worker = RebuildWorker::start();

        let doc =
            DocumentSession::from_source(std::path::PathBuf::from("test.amx"), "#0s\n".to_string())
                .expect("create session");
        let editor = EditorBuffer::new(&doc.file_path, doc.source_text.clone());
        let source = SourceStore::new(doc, editor);

        let _token = worker.submit(&source).expect("submit should succeed");

        // Drop the worker — this should not deadlock
        drop(worker);
    }

    #[test]
    fn background_rebuild_reuses_unchanged_modifier_ir() {
        let source = "#0s\nmarker: Rect\nalways { marker.rotation = sin(t) }\n";
        let mut doc = DocumentSession::from_source(PathBuf::from("test.amx"), source.into())
            .expect("create session");
        doc.rebuild().expect("initial build");
        let cached = doc.timeline.as_ref().unwrap().modifier_ir_cache().unwrap();
        doc.source_text = format!("// shifted source coordinates\n{source}");

        let editor = EditorBuffer::new(&doc.file_path, doc.source_text.clone());
        let source = SourceStore::new(doc, editor);
        let mut worker = RebuildWorker::start();
        let token = worker.submit(&source).expect("submit edited source");
        let response = worker.wait_for_response();
        assert_eq!(response.token, token);
        let output = response.result.unwrap_or_else(|failure| panic!("{}", failure.error));
        let rebuilt = output.timeline.unwrap().modifier_ir_cache().unwrap();
        assert!(std::sync::Arc::ptr_eq(&cached, &rebuilt));
    }
}
