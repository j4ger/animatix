//! Code actions: diagnostic quick fixes and source-wide unused-declaration
//! cleanups.

use std::collections::HashMap;

use animatix_syntax::token::LineIndex;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use crate::server::Backend;

pub(crate) async fn code_action(
    backend: &Backend,
    params: CodeActionParams,
) -> Result<Option<CodeActionResponse>> {
    let uri = params.text_document.uri.to_string();
    let requested = params.range;

    let analyzers = backend.analyzers.lock().await;
    let Some(analyzer) = analyzers.get(&uri) else {
        return Ok(None);
    };

    let mut actions: Vec<CodeActionOrCommand> = Vec::new();
    let url = match Url::parse(&uri) {
        Ok(url) => url,
        Err(_) => return Ok(None),
    };
    let index = LineIndex::new(analyzer.source());

    // Share one full diagnostic re-check with the cleanup actions (~0.4ms
    // on a large file).
    let diagnostics = analyzer.diagnostics();

    for diagnostic in diagnostics.iter() {
        // Do not offer edits for diagnostics outside the requested range.
        if !range_contains(requested, diagnostic, &index) {
            continue;
        }
        let Some(code) = diagnostic.code.as_deref() else {
            continue;
        };

        match code {
            "undefined-label" => {
                if let Some(misspelled) = diagnostic.subject.clone().filter(|s| !s.is_empty()) {
                    let candidates =
                        animatix_analyzer::suggest_label_names(analyzer.symbols(), &misspelled, 3);
                    // Prefer only an unambiguous correction.
                    let unambiguous = candidates.len() == 1;
                    for candidate in candidates {
                        actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                            title: format!("Replace with '{}'", candidate.name),
                            kind: Some(CodeActionKind::QUICKFIX),
                            diagnostics: None,
                            edit: Some(replace_range_edit(
                                &url,
                                diagnostic,
                                &candidate.name,
                                &index,
                            )),
                            command: None,
                            is_preferred: unambiguous.then_some(true),
                            disabled: None,
                            data: None,
                        }));
                    }
                }
                if let Some(name) = diagnostic.subject.clone().filter(|s| !s.is_empty())
                    && let Some(action) = declare_actor_action(analyzer.source(), &url, &name)
                {
                    actions.push(CodeActionOrCommand::CodeAction(action));
                }
            },
            "unknown-callable" => {
                if let Some(misspelled) = diagnostic.subject.clone().filter(|s| !s.is_empty()) {
                    let candidates = animatix_analyzer::suggest_callable_names(
                        analyzer.symbols(),
                        &misspelled,
                        3,
                    );
                    let unambiguous = candidates.len() == 1;
                    for candidate in candidates {
                        actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                            title: format!("Replace with '{}'", candidate.name),
                            kind: Some(CodeActionKind::QUICKFIX),
                            diagnostics: None,
                            edit: Some(replace_range_edit(
                                &url,
                                diagnostic,
                                &candidate.name,
                                &index,
                            )),
                            command: None,
                            is_preferred: unambiguous.then_some(true),
                            disabled: None,
                            data: None,
                        }));
                    }
                }
            },
            "unused-label" => {
                if let Some(name) = diagnostic.subject.clone().filter(|s| !s.is_empty())
                    && let Some(action) = remove_declaration_action(analyzer, &url, &name, &index)
                {
                    actions.push(CodeActionOrCommand::CodeAction(action));
                }
            },
            // Other codes have no quick fix to offer yet.
            _ => {},
        }
    }

    // Offer a bulk cleanup once several unused top-level declarations remain.
    if let Some(action) = remove_all_unused_action(analyzer, &diagnostics, &url) {
        actions.push(CodeActionOrCommand::CodeAction(action));
        // Only offer workspace cleanup from a document that actually qualifies.
        if let Some(action) = remove_all_unused_workspace_action(&analyzers) {
            actions.push(CodeActionOrCommand::CodeAction(action));
        }
    }

    if actions.is_empty() {
        Ok(None)
    } else {
        Ok(Some(actions))
    }
}

/// Limit edits to diagnostics in the client's requested range.
fn range_contains(
    range: Range,
    diagnostic: &animatix_analyzer::Diagnostic,
    index: &LineIndex<'_>,
) -> bool {
    let (start_line, start_col) = diagnostic_start(index, diagnostic);
    let (end_line, end_col) = diagnostic_end(index, diagnostic);
    let start = Position::new(start_line as u32, start_col as u32);
    let end = Position::new(end_line as u32, end_col as u32);
    position_le(range.start, start) && position_le(end, range.end)
}

/// Convert a diagnostic's character-column start to an LSP UTF-16 position.
fn diagnostic_start(
    index: &LineIndex<'_>,
    diagnostic: &animatix_analyzer::Diagnostic,
) -> (usize, usize) {
    let byte = index.line_col_to_byte(diagnostic.line, diagnostic.col);
    index.byte_to_line_col_utf16(byte)
}

/// Convert a diagnostic's character-column end to an LSP UTF-16 position.
fn diagnostic_end(
    index: &LineIndex<'_>,
    diagnostic: &animatix_analyzer::Diagnostic,
) -> (usize, usize) {
    let byte = index.line_col_to_byte(diagnostic.end_line, diagnostic.end_col);
    index.byte_to_line_col_utf16(byte)
}

fn position_le(a: Position, b: Position) -> bool {
    (a.line, a.character) <= (b.line, b.character)
}

/// A single-range replace edit wrapped in a `WorkspaceEdit`.
fn replace_range_edit(
    url: &Url,
    diagnostic: &animatix_analyzer::Diagnostic,
    new_text: &str,
    index: &LineIndex<'_>,
) -> WorkspaceEdit {
    let (start_line, start_col) = diagnostic_start(index, diagnostic);
    let (end_line, end_col) = diagnostic_end(index, diagnostic);
    let edit = TextEdit {
        range: Range::new(
            Position::new(start_line as u32, start_col as u32),
            Position::new(end_line as u32, end_col as u32),
        ),
        new_text: new_text.to_string(),
    };
    let mut changes = HashMap::new();
    changes.insert(url.clone(), vec![edit]);
    WorkspaceEdit {
        changes: Some(changes),
        document_changes: None,
        change_annotations: None,
    }
}

// Spelling and cleanup actions read the diagnostic's `subject` field, which
// the analyzer fills from the emitting check; the English message text is
// display-only and is never parsed.

/// Insert a missing actor before the first keyframe or `always`, or at EOF.
fn declare_actor_action(source: &str, url: &Url, name: &str) -> Option<CodeAction> {
    let line = animatix_analyzer::declaration_insertion_line(source);
    let edit = TextEdit {
        range: Range::new(Position::new(line as u32, 0), Position::new(line as u32, 0)),
        new_text: animatix_analyzer::missing_actor_statement(name),
    };
    let mut changes = HashMap::new();
    changes.insert(url.clone(), vec![edit]);
    Some(CodeAction {
        title: format!("Declare actor '{name}'"),
        kind: Some(CodeActionKind::QUICKFIX),
        diagnostics: None,
        edit: Some(WorkspaceEdit {
            changes: Some(changes),
            document_changes: None,
            change_annotations: None,
        }),
        command: None,
        is_preferred: None,
        disabled: None,
        data: None,
    })
}

/// Remove only an unused private binding with a complete parsed statement.
fn remove_declaration_action(
    analyzer: &animatix_analyzer::Analyzer,
    url: &Url,
    name: &str,
    index: &LineIndex<'_>,
) -> Option<CodeAction> {
    let (start_byte, end_byte) = analyzer.unused_binding_removal(name, index)?;
    let (start_line, start_col) = index.byte_to_line_col_utf16(start_byte);
    let (end_line, end_col) = index.byte_to_line_col_utf16(end_byte);
    let edit = TextEdit {
        range: Range::new(
            Position::new(start_line as u32, start_col as u32),
            Position::new(end_line as u32, end_col as u32),
        ),
        new_text: String::new(),
    };
    let mut changes = HashMap::new();
    changes.insert(url.clone(), vec![edit]);
    Some(CodeAction {
        title: format!("Remove unused '{name}'"),
        kind: Some(CodeActionKind::QUICKFIX),
        diagnostics: None,
        edit: Some(WorkspaceEdit {
            changes: Some(changes),
            document_changes: None,
            change_annotations: None,
        }),
        command: None,
        is_preferred: None,
        disabled: None,
        data: None,
    })
}

/// Removal edits for one document's unused top-level declarations.
///
/// Empty when the document has fewer than two removable declarations.
fn unused_removal_edits(
    analyzer: &animatix_analyzer::Analyzer,
    diagnostics: &[animatix_analyzer::Diagnostic],
) -> Vec<TextEdit> {
    let index = LineIndex::new(analyzer.source());
    let mut ranges: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("unused-label"))
        .filter_map(|d| analyzer.unused_binding_removal(d.subject.as_deref()?, &index))
        .collect();
    // Reverse order: each edit's range stays valid as earlier ones are applied.
    ranges.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
    ranges.dedup();
    if ranges.len() < 2 {
        return Vec::new();
    }

    ranges
        .into_iter()
        .map(|(start, end)| {
            let (start_line, start_col) = index.byte_to_line_col_utf16(start);
            let (end_line, end_col) = index.byte_to_line_col_utf16(end);
            TextEdit {
                range: Range::new(
                    Position::new(start_line as u32, start_col as u32),
                    Position::new(end_line as u32, end_col as u32),
                ),
                new_text: String::new(),
            }
        })
        .collect()
}

/// Build the "remove all unused declarations" action for one document.
fn remove_all_unused_action(
    analyzer: &animatix_analyzer::Analyzer,
    diagnostics: &[animatix_analyzer::Diagnostic],
    url: &Url,
) -> Option<CodeAction> {
    let edits = unused_removal_edits(analyzer, diagnostics);
    if edits.is_empty() {
        return None;
    }
    let count = edits.len();
    Some(source_action(
        format!("Remove all {count} unused declarations"),
        single_file_edit(url, edits),
    ))
}

/// Build the workspace-wide "remove all unused declarations" action.
///
/// Offered only when the cleanup spans more than one document, so it does not
/// duplicate the per-file action in the common single-file case.
fn remove_all_unused_workspace_action(
    analyzers: &HashMap<String, animatix_analyzer::Analyzer>,
) -> Option<CodeAction> {
    let mut changes: HashMap<Url, Vec<TextEdit>> = HashMap::new();
    let mut total = 0usize;
    for (uri, analyzer) in analyzers {
        let document_diagnostics = analyzer.diagnostics();
        let edits = unused_removal_edits(analyzer, &document_diagnostics);
        if edits.is_empty() {
            continue;
        }
        let Ok(url) = Url::parse(uri) else {
            continue;
        };
        total += edits.len();
        changes.insert(url, edits);
    }
    if changes.len() < 2 {
        return None;
    }
    Some(source_action(
        format!("Remove all {total} unused declarations in {} files", changes.len()),
        WorkspaceEdit {
            changes: Some(changes),
            document_changes: None,
            change_annotations: None,
        },
    ))
}

/// Wrap an edit in a `source`-kind code action.
fn source_action(title: String, edit: WorkspaceEdit) -> CodeAction {
    CodeAction {
        title,
        // A source action so it is reachable from the file-level menu rather
        // than only from a diagnostic's lightbulb.
        kind: Some(CodeActionKind::SOURCE),
        diagnostics: None,
        edit: Some(edit),
        command: None,
        is_preferred: None,
        disabled: None,
        data: None,
    }
}

/// A `WorkspaceEdit` touching one document.
fn single_file_edit(url: &Url, edits: Vec<TextEdit>) -> WorkspaceEdit {
    let mut changes = HashMap::new();
    changes.insert(url.clone(), edits);
    WorkspaceEdit {
        changes: Some(changes),
        document_changes: None,
        change_annotations: None,
    }
}

#[cfg(test)]
mod tests;
