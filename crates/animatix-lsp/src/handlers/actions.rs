//! Code actions: diagnostic quick fixes and source-wide unused-declaration
//! cleanups.

use std::collections::HashMap;

use animatix_syntax::token::LineIndex;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use crate::positions::{byte_range, diagnostic_range};
use crate::server::Backend;

pub(crate) async fn code_action(
    backend: &Backend,
    params: CodeActionParams,
) -> Result<Option<CodeActionResponse>> {
    let url = params.text_document.uri;
    let requested = params.range;

    let analyzers = backend.analyzers.lock().await;
    let Some(analyzer) = analyzers.get(url.as_str()) else {
        return Ok(None);
    };

    let mut actions: Vec<CodeActionOrCommand> = Vec::new();
    let index = LineIndex::new(analyzer.source());

    let diagnostics = analyzer.diagnostics();
    for diagnostic in &diagnostics {
        let Some(name) = diagnostic.subject.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        let range = diagnostic_range(&index, diagnostic);
        if range.start < requested.start || requested.end < range.end {
            continue;
        }

        match diagnostic.code.as_deref() {
            Some(code @ ("undefined-label" | "unknown-callable")) => {
                let candidates = if code == "undefined-label" {
                    animatix_analyzer::suggest_label_names(analyzer.symbols(), name, 3)
                } else {
                    animatix_analyzer::suggest_callable_names(analyzer.symbols(), name, 3)
                };
                let preferred = (candidates.len() == 1).then_some(true);
                for candidate in candidates {
                    let title = format!("Replace with '{}'", candidate.name);
                    let edit = TextEdit::new(range, candidate.name);
                    actions.push(quick_fix(title, &url, edit, preferred).into());
                }
                if code == "undefined-label" {
                    actions.push(declare_actor_action(analyzer.source(), &url, name).into());
                }
            },
            Some("unused-label") => {
                if let Some(action) = remove_declaration_action(analyzer, &url, name, &index) {
                    actions.push(action.into());
                }
            },
            _ => {},
        }
    }

    // Workspace cleanup is available from a document with two unused-label hints,
    // even if only other documents have removable top-level declarations.
    if unused_label_count(&diagnostics) >= 2 {
        let edits = unused_removal_edits(analyzer, &diagnostics);
        let workspace_action = remove_all_unused_workspace_action(&analyzers, &url, &edits);
        if !edits.is_empty() {
            let title = format!("Remove all {} unused declarations", edits.len());
            actions.push(source_action(title, single_file_edit(&url, edits)).into());
        }
        if let Some(action) = workspace_action {
            actions.push(action.into());
        }
    }

    if actions.is_empty() {
        Ok(None)
    } else {
        Ok(Some(actions))
    }
}

fn quick_fix(title: String, url: &Url, edit: TextEdit, preferred: Option<bool>) -> CodeAction {
    CodeAction {
        title,
        kind: Some(CodeActionKind::QUICKFIX),
        edit: Some(single_file_edit(url, vec![edit])),
        is_preferred: preferred,
        ..CodeAction::default()
    }
}

fn declare_actor_action(source: &str, url: &Url, name: &str) -> CodeAction {
    let line = animatix_analyzer::declaration_insertion_line(source);
    let position = Position::new(line as u32, 0);
    let edit = TextEdit::new(
        Range::new(position, position),
        animatix_analyzer::missing_actor_statement(name),
    );
    quick_fix(format!("Declare actor '{name}'"), url, edit, None)
}

/// Remove the whole brace-matched actor or `let` statement. Keep unused
/// components and other declarations that may be intentional scaffolding.
fn remove_declaration_action(
    analyzer: &animatix_analyzer::Analyzer,
    url: &Url,
    name: &str,
    index: &LineIndex<'_>,
) -> Option<CodeAction> {
    let (start_byte, end_byte) = animatix_analyzer::declaration_removal_range(
        analyzer.occurrences(),
        analyzer.source(),
        name,
    )?;
    let edit = TextEdit::new(byte_range(index, start_byte, end_byte), String::new());
    Some(quick_fix(format!("Remove unused '{name}'"), url, edit, None))
}

fn unused_label_count(diagnostics: &[animatix_analyzer::Diagnostic]) -> usize {
    diagnostics.iter().filter(|d| d.code.as_deref() == Some("unused-label")).count()
}

/// Removal edits for one document's unused top-level declarations.
///
/// Empty when the document has fewer than two removable declarations.
fn unused_removal_edits(
    analyzer: &animatix_analyzer::Analyzer,
    diagnostics: &[animatix_analyzer::Diagnostic],
) -> Vec<TextEdit> {
    let names: Vec<String> = diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("unused-label"))
        .filter_map(|d| d.subject.as_deref().map(str::to_owned))
        .collect();
    if names.len() < 2 {
        return Vec::new();
    }
    let ranges =
        animatix_analyzer::batch_removal_ranges(analyzer.occurrences(), analyzer.source(), &names);
    if ranges.len() < 2 {
        return Vec::new();
    }

    let source = analyzer.source();
    let index = LineIndex::new(source);
    // Apply the sorted ranges from the end so earlier offsets stay valid.
    ranges
        .into_iter()
        .rev()
        .map(|(start, end)| TextEdit::new(byte_range(&index, start, end), String::new()))
        .collect()
}

fn remove_all_unused_workspace_action(
    analyzers: &HashMap<String, animatix_analyzer::Analyzer>,
    current_url: &Url,
    current_edits: &[TextEdit],
) -> Option<CodeAction> {
    if analyzers.len() < 2 {
        return None;
    }
    let mut changes = HashMap::new();
    if !current_edits.is_empty() {
        changes.insert(current_url.clone(), current_edits.to_vec());
    }
    for (uri, analyzer) in analyzers {
        if uri == current_url.as_str() {
            continue;
        }
        let edits = unused_removal_edits(analyzer, &analyzer.diagnostics());
        if !edits.is_empty()
            && let Ok(url) = Url::parse(uri)
        {
            changes.insert(url, edits);
        }
    }
    if changes.len() < 2 {
        return None;
    }
    let total: usize = changes.values().map(Vec::len).sum();
    Some(source_action(
        format!("Remove all {total} unused declarations in {} files", changes.len()),
        WorkspaceEdit {
            changes: Some(changes),
            document_changes: None,
            change_annotations: None,
        },
    ))
}

fn source_action(title: String, edit: WorkspaceEdit) -> CodeAction {
    CodeAction {
        title,
        kind: Some(CodeActionKind::SOURCE),
        edit: Some(edit),
        ..CodeAction::default()
    }
}

fn single_file_edit(url: &Url, edits: Vec<TextEdit>) -> WorkspaceEdit {
    WorkspaceEdit {
        changes: Some(HashMap::from([(url.clone(), edits)])),
        ..WorkspaceEdit::default()
    }
}
