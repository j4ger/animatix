//! LSP lifecycle and request dispatch. This is the sole `LanguageServer` impl.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use animatix_analyzer::{
    Analyzer, ExtensionManifest, Workspace, discover_manifest_sources, fingerprint_sources,
};
use animatix_syntax::token::LineIndex;
use tokio::sync::Mutex;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use crate::handlers::{actions, formatting, navigation, rename, symbols};
use crate::paths::{has_amx_extension, is_manifest_file_name, uri_to_path};

pub(crate) const SEMANTIC_TOKEN_TYPES: &[&str] = &[
    "keyword",
    "type",
    "string",
    "number",
    "comment",
    "operator",
    "variable",
    "property",
    "parameter",
    "function",
    "action",
    "label",
    "boolean",
    "punctuation",
    "wildcard",
    "importalias",
    "modifier",
    "enumMember",
    "keyframe",
    "keyframe.local",
    "keyframe.part",
    "cue",
];

/// The LSP server backend.
pub(crate) struct Backend {
    pub(crate) client: Client,
    /// Query per-document analyzers under the lock; they are not `Clone`.
    pub(crate) analyzers: Mutex<HashMap<String, Analyzer>>,
    /// Cached workspace for cross-file analysis.
    /// Rebuilt when files are opened, changed, or closed.
    pub(crate) cached_workspace: Mutex<Option<Arc<Workspace>>>,
    /// Analyzer-only extension manifests loaded from the document workspace.
    manifests: Mutex<Vec<ExtensionManifest>>,
    /// Directory cache: keystrokes never rescan plugin manifests.
    manifest_cache: Mutex<HashMap<PathBuf, ManifestCacheEntry>>,
}

/// Cached manifest discovery for one directory, keyed by content fingerprint.
struct ManifestCacheEntry {
    fingerprint: u64,
    manifests: Vec<ExtensionManifest>,
}

impl Backend {
    pub(crate) fn new(client: Client) -> Self {
        Self {
            client,
            analyzers: Mutex::new(HashMap::new()),
            cached_workspace: Mutex::new(None),
            manifests: Mutex::new(Vec::new()),
            manifest_cache: Mutex::new(HashMap::new()),
        }
    }

    /// Fingerprint `*.amx-plugin.toml` contents to reuse parsed manifests.
    /// The fingerprint still reads disk: call on open/save/watch, not edits.
    async fn refresh_manifests(&self, path: Option<&Path>) {
        let Some(dir) = path.and_then(Path::parent) else {
            *self.manifests.lock().await = Vec::new();
            return;
        };
        let dir = dir.to_path_buf();

        let sources = discover_manifest_sources(Some(&dir), None, &[]);
        let fingerprint = fingerprint_sources(&sources);

        let mut cache = self.manifest_cache.lock().await;
        if cache.get(&dir).is_some_and(|entry| entry.fingerprint == fingerprint) {
            let cached = cache[&dir].manifests.clone();
            drop(cache);
            *self.manifests.lock().await = cached;
            return;
        }
        let manifests: Vec<ExtensionManifest> =
            sources.into_iter().map(|source| source.manifest).collect();
        cache.insert(
            dir,
            ManifestCacheEntry {
                fingerprint,
                manifests: manifests.clone(),
            },
        );
        drop(cache);
        *self.manifests.lock().await = manifests;
    }

    /// Update an analyzer and its workspace without refreshing manifests.
    /// Use [`Backend::reload_manifests`] on events where disk content may change.
    async fn update_analyzer(&self, uri: String, text: String) {
        let path = uri_to_path(&uri);
        let manifest = ExtensionManifest::merge(&self.manifests.lock().await);
        let is_new;
        {
            let mut analyzers = self.analyzers.lock().await;
            is_new = !analyzers.contains_key(&uri);
            if let Some(analyzer) = analyzers.get_mut(&uri) {
                // Apply both changes in one symbol-table rebuild.
                analyzer.update_with_manifest(&text, manifest);
            } else {
                let mut analyzer =
                    Analyzer::new_with_path_and_manifest(&text, path.clone(), manifest);
                // Seed imported symbols for diagnostics; edits reuse the cache.
                analyzer.merge_import_symbols();
                analyzers.insert(uri.clone(), analyzer);
            }
        }

        if is_new {
            self.rebuild_workspace().await;
        } else {
            self.update_workspace_file(&uri, &text).await;
        }
    }

    /// Refresh disk manifests for all documents on open/save/watch, not edits.
    async fn reload_manifests(&self, path: Option<&Path>) {
        let before = self.manifests.lock().await.clone();
        self.refresh_manifests(path).await;
        let after = self.manifests.lock().await.clone();
        if before == after {
            return;
        }
        let merged = ExtensionManifest::merge(&after);
        let mut analyzers = self.analyzers.lock().await;
        for analyzer in analyzers.values_mut() {
            analyzer.set_extension_manifest(merged.clone());
        }
    }

    /// Remove an analyzer for a closed document.
    async fn remove_analyzer(&self, uri: &str) {
        {
            let mut analyzers = self.analyzers.lock().await;
            analyzers.remove(uri);
        }
        self.rebuild_workspace().await;
    }

    /// Rebuild the workspace when a document opens or closes.
    async fn rebuild_workspace(&self) {
        let workspace = {
            let analyzers = self.analyzers.lock().await;
            if analyzers.len() <= 1 {
                None
            } else {
                let mut workspace = Workspace::new();
                for analyzer in analyzers.values() {
                    if let Some(path) = analyzer.path() {
                        workspace.add_file(path.to_path_buf(), analyzer.source());
                    }
                }
                Some(Arc::new(workspace))
            }
        };
        let mut cached = self.cached_workspace.lock().await;
        *cached = workspace;
    }

    /// Update one cached workspace file on the keystroke path.
    async fn update_workspace_file(&self, uri: &str, source: &str) {
        let cached = self.cached_workspace.lock().await;
        if let Some(workspace) = cached.as_ref() {
            let mut workspace = Workspace::clone(workspace);
            drop(cached);

            if let Some(path) = uri_to_path(uri) {
                workspace.add_file(path, source);
                let mut cached = self.cached_workspace.lock().await;
                *cached = Some(Arc::new(workspace));
            }
        }
    }

    /// Republish after save/watch because importers may gain new diagnostics.
    async fn republish_all_diagnostics(&self) {
        let uris: Vec<String> = self.analyzers.lock().await.keys().cloned().collect();
        for open_uri in uris {
            self.publish_diagnostics(&open_uri).await;
        }
    }

    /// Publish diagnostics for a document to the LSP client.
    async fn publish_diagnostics(&self, uri: &str) {
        let (source, diagnostics) = {
            let analyzers = self.analyzers.lock().await;
            let Some(analyzer) = analyzers.get(uri) else {
                return;
            };
            (analyzer.source().to_string(), analyzer.diagnostics())
        };
        // Analyzer diagnostics carry character columns; LSP positions count
        // UTF-16 code units.
        let index = LineIndex::new(&source);

        let lsp_diagnostics: Vec<Diagnostic> = diagnostics
            .into_iter()
            .map(|d| {
                let severity = match d.severity {
                    animatix_analyzer::DiagnosticSeverity::Error => DiagnosticSeverity::ERROR,
                    animatix_analyzer::DiagnosticSeverity::Warning => DiagnosticSeverity::WARNING,
                    animatix_analyzer::DiagnosticSeverity::Info => DiagnosticSeverity::INFORMATION,
                    animatix_analyzer::DiagnosticSeverity::Hint => DiagnosticSeverity::HINT,
                };
                let start_byte = index.line_col_to_byte(d.line, d.col);
                let end_byte = index.line_col_to_byte(d.end_line, d.end_col);
                let (line, col) = index.byte_to_line_col_utf16(start_byte);
                let (end_line, end_col) = index.byte_to_line_col_utf16(end_byte);

                Diagnostic {
                    range: Range {
                        start: Position::new(line as u32, col as u32),
                        end: Position::new(end_line as u32, end_col as u32),
                    },
                    severity: Some(severity),
                    code: d.code.map(|c| NumberOrString::String(c.to_string())),
                    source: Some("animatix".to_string()),
                    message: d.message,
                    related_information: None,
                    tags: None,
                    code_description: None,
                    data: None,
                }
            })
            .collect();

        if let Ok(url) = Url::parse(uri) {
            self.client.publish_diagnostics(url, lsp_diagnostics, None).await;
        }
    }
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, _: InitializeParams) -> Result<InitializeResult> {
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Options(
                    TextDocumentSyncOptions {
                        open_close: Some(true),
                        change: Some(TextDocumentSyncKind::FULL),
                        // Save can discover imports changed since open.
                        save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
                            include_text: Some(true),
                        })),
                        ..Default::default()
                    },
                )),
                completion_provider: Some(CompletionOptions {
                    resolve_provider: Some(false),
                    trigger_characters: Some(vec![
                        ":".to_string(),
                        ".".to_string(),
                        " ".to_string(),
                    ]),
                    ..Default::default()
                }),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                workspace_symbol_provider: Some(OneOf::Left(true)),
                references_provider: Some(OneOf::Left(true)),
                code_action_provider: Some(CodeActionProviderCapability::Options(
                    CodeActionOptions {
                        // Advertise the kinds so clients can group actions.
                        code_action_kinds: Some(vec![
                            CodeActionKind::QUICKFIX,
                            CodeActionKind::SOURCE,
                        ]),
                        resolve_provider: Some(false),
                        ..Default::default()
                    },
                )),
                rename_provider: Some(OneOf::Right(RenameOptions {
                    prepare_provider: Some(true),
                    work_done_progress_options: Default::default(),
                })),
                // Refresh dependents even when the changed import/manifest
                // is not open in the editor.
                workspace: Some(WorkspaceServerCapabilities {
                    workspace_folders: None,
                    file_operations: None,
                }),
                semantic_tokens_provider: Some(
                    SemanticTokensServerCapabilities::SemanticTokensOptions(
                        SemanticTokensOptions {
                            legend: SemanticTokensLegend {
                                token_types: SEMANTIC_TOKEN_TYPES
                                    .iter()
                                    .map(|s| SemanticTokenType::from(*s))
                                    .collect(),
                                token_modifiers: vec![],
                            },
                            full: Some(SemanticTokensFullOptions::Bool(true)),
                            ..Default::default()
                        },
                    ),
                ),
                ..Default::default()
            },
            ..Default::default()
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "Animatix LSP server initialized")
            .await;
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let uri = params.text_document.uri.to_string();
        let text = params.text_document.text;
        self.reload_manifests(uri_to_path(&uri).as_deref()).await;
        self.update_analyzer(uri.clone(), text).await;
        self.publish_diagnostics(&uri).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri.to_string();
        if let Some(change) = params.content_changes.into_iter().next() {
            // Parse the editor buffer without reading disk.
            self.update_analyzer(uri.clone(), change.text).await;
            self.publish_diagnostics(&uri).await;
        }
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let saved_uri = params.text_document.uri;
        // Save refreshes both manifests and cached imported symbols from disk.
        self.reload_manifests(uri_to_path(saved_uri.as_ref()).as_deref()).await;
        {
            let mut analyzers = self.analyzers.lock().await;
            for analyzer in analyzers.values_mut() {
                analyzer.merge_import_symbols();
            }
        }
        self.republish_all_diagnostics().await;
    }

    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        // An external import change can affect multiple open documents.
        let changed: Vec<PathBuf> = params
            .changes
            .iter()
            .filter_map(|change| uri_to_path(change.uri.as_ref()))
            .collect();
        if changed.is_empty() {
            return;
        }
        let manifest_changed = changed
            .iter()
            .any(|path| is_manifest_file_name(path) || !has_amx_extension(path));

        // A watched manifest (or a directory-level change) must refresh the
        // cached manifests before the analyzers are rebuilt.
        if manifest_changed {
            for path in &changed {
                self.reload_manifests(Some(path.as_path())).await;
            }
        }
        // A manifest-only change republishes extension diagnostics without
        // re-resolving imports.
        if changed.iter().any(|path| has_amx_extension(path)) {
            let mut analyzers = self.analyzers.lock().await;
            for analyzer in analyzers.values_mut() {
                analyzer.merge_import_symbols();
            }
        }
        self.republish_all_diagnostics().await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri.to_string();
        self.remove_analyzer(&uri).await;
    }

    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        symbols::semantic_tokens_full(self, params).await
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        navigation::completion(self, params).await
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        navigation::hover(self, params).await
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        navigation::goto_definition(self, params).await
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        symbols::document_symbol(self, params).await
    }

    async fn symbol(
        &self,
        params: WorkspaceSymbolParams,
    ) -> Result<Option<Vec<SymbolInformation>>> {
        symbols::symbol(self, params).await
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        navigation::references(self, params).await
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        actions::code_action(self, params).await
    }

    async fn prepare_rename(
        &self,
        params: TextDocumentPositionParams,
    ) -> Result<Option<PrepareRenameResponse>> {
        rename::prepare_rename(self, params).await
    }

    async fn rename(&self, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
        rename::rename(self, params).await
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        formatting::formatting(self, params).await
    }
}
