//! LSP lifecycle and request dispatch. This is the sole `LanguageServer` impl.

use std::collections::HashMap;
use std::path::PathBuf;

use animatix_analyzer::{Analyzer, Workspace};
use animatix_syntax::token::LineIndex;
use tokio::sync::Mutex;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use crate::handlers::{actions, formatting, navigation, rename, symbols};
use crate::paths::{has_amx_extension, uri_to_path};
use crate::positions::diagnostic_range;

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
    /// Mutated in place on edits; rebuilt when files are opened or closed.
    pub(crate) cached_workspace: Mutex<Option<Workspace>>,
}

impl Backend {
    pub(crate) fn new(client: Client) -> Self {
        Self {
            client,
            analyzers: Mutex::new(HashMap::new()),
            cached_workspace: Mutex::new(None),
        }
    }

    /// Update an analyzer and its workspace, refreshing any other open files
    /// that transitively import the edited buffer so unsaved edits propagate live.
    async fn update_analyzer(&self, uri: String, text: String) -> Vec<String> {
        let path = uri_to_path(&uri);
        let is_new;
        {
            let mut analyzers = self.analyzers.lock().await;
            is_new = !analyzers.contains_key(&uri);
            if analyzers.contains_key(&uri) {
                let overrides: Vec<(PathBuf, String)> = analyzers
                    .iter()
                    .filter(|(other_uri, _)| other_uri.as_str() != uri.as_str())
                    .filter_map(|(_, a)| {
                        a.path().map(|p| (p.to_path_buf(), a.source().to_string()))
                    })
                    .collect();
                if let Some(analyzer) = analyzers.get_mut(&uri) {
                    let prev_imports: Vec<(String, Option<String>)> = analyzer
                        .symbols()
                        .imports
                        .iter()
                        .map(|imp| (imp.path.clone(), imp.alias.clone()))
                        .collect();
                    analyzer.update(&text);
                    let next_imports: Vec<(String, Option<String>)> = analyzer
                        .symbols()
                        .imports
                        .iter()
                        .map(|imp| (imp.path.clone(), imp.alias.clone()))
                        .collect();
                    if next_imports != prev_imports {
                        analyzer.merge_import_symbols_with_overrides(&overrides);
                    }
                }
            } else {
                let overrides: Vec<(PathBuf, String)> = analyzers
                    .values()
                    .filter_map(|a| a.path().map(|p| (p.to_path_buf(), a.source().to_string())))
                    .collect();
                let mut analyzer = Analyzer::new_with_path(&text, path.clone());
                // Seed imported symbols using open buffers + disk fallback.
                analyzer.merge_import_symbols_with_overrides(&overrides);
                analyzer.refresh_custom_themes_from_path();
                analyzers.insert(uri.clone(), analyzer);
            }
        }

        if is_new {
            self.rebuild_workspace().await;
        } else {
            self.update_workspace_file(&uri, &text).await;
        }

        self.refresh_open_dependents(&uri, path.as_deref()).await
    }

    /// Re-merge imports for open documents that transitively import `changed_path`,
    /// returning their URIs so callers can republish fresh diagnostics.
    async fn refresh_open_dependents(
        &self,
        changed_uri: &str,
        changed_path: Option<&std::path::Path>,
    ) -> Vec<String> {
        let Some(changed_path) = changed_path else {
            return Vec::new();
        };
        let mut analyzers = self.analyzers.lock().await;
        let workspace_guard = self.cached_workspace.lock().await;
        let Some(workspace) = workspace_guard.as_ref() else {
            return Vec::new();
        };

        let dependent_uris: Vec<String> = analyzers
            .iter()
            .filter(|(other_uri, other_analyzer)| {
                other_uri.as_str() != changed_uri
                    && other_analyzer
                        .path()
                        .is_some_and(|p| workspace.imports_transitively(p, changed_path))
            })
            .map(|(other_uri, _)| other_uri.clone())
            .collect();
        drop(workspace_guard);

        if dependent_uris.is_empty() {
            return Vec::new();
        }

        let overrides: Vec<(PathBuf, String)> = analyzers
            .values()
            .filter_map(|a| a.path().map(|p| (p.to_path_buf(), a.source().to_string())))
            .collect();
        for dep_uri in &dependent_uris {
            if let Some(dep_analyzer) = analyzers.get_mut(dep_uri) {
                dep_analyzer.merge_import_symbols_with_overrides(&overrides);
            }
        }
        dependent_uris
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
                Some(workspace)
            }
        };
        let mut cached = self.cached_workspace.lock().await;
        *cached = workspace;
    }

    /// Update one cached workspace file in place on the keystroke path.
    async fn update_workspace_file(&self, uri: &str, source: &str) {
        let Some(path) = uri_to_path(uri) else {
            return;
        };
        let mut cached = self.cached_workspace.lock().await;
        if let Some(workspace) = cached.as_mut() {
            workspace.add_file(path, source);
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
                Diagnostic {
                    range: diagnostic_range(&index, &d),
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
                document_formatting_provider: Some(OneOf::Left(true)),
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
                // Refresh dependents even when the changed import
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
            server_info: Some(ServerInfo {
                name: "animatix-lsp".to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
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
        let dependents = self.update_analyzer(uri.clone(), text).await;
        self.publish_diagnostics(&uri).await;
        for dep_uri in dependents {
            self.publish_diagnostics(&dep_uri).await;
        }
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri.to_string();
        if let Some(change) = params.content_changes.into_iter().next() {
            // Parse the editor buffer without reading disk.
            let dependents = self.update_analyzer(uri.clone(), change.text).await;
            self.publish_diagnostics(&uri).await;
            for dep_uri in dependents {
                self.publish_diagnostics(&dep_uri).await;
            }
        }
    }

    async fn did_save(&self, _: DidSaveTextDocumentParams) {
        // Save refreshes cached imported symbols while preserving open unsaved buffers.
        {
            let mut analyzers = self.analyzers.lock().await;
            let overrides: Vec<(PathBuf, String)> = analyzers
                .values()
                .filter_map(|a| a.path().map(|p| (p.to_path_buf(), a.source().to_string())))
                .collect();
            for analyzer in analyzers.values_mut() {
                analyzer.merge_import_symbols_with_overrides(&overrides);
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
        if !changed.iter().any(|path| has_amx_extension(path)) {
            return;
        }

        {
            let mut analyzers = self.analyzers.lock().await;
            let overrides: Vec<(PathBuf, String)> = analyzers
                .values()
                .filter_map(|a| a.path().map(|p| (p.to_path_buf(), a.source().to_string())))
                .collect();
            for analyzer in analyzers.values_mut() {
                analyzer.merge_import_symbols_with_overrides(&overrides);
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
