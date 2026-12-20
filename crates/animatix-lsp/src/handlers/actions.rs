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
        let range = diagnostic_range(&index, diagnostic);
        if diagnostic.code.as_deref() == Some("bracket-list-literal") {
            if range.end < requested.start || requested.end < range.start {
                continue;
            }
            if let Some(action) =
                replace_bracket_list_action(analyzer.source(), &url, diagnostic, &index)
            {
                actions.push(action.into());
            }
            continue;
        }
        if diagnostic.code.as_deref() == Some("array-slice-syntax") {
            if range.end < requested.start || requested.end < range.start {
                continue;
            }
            if let Some(action) =
                replace_array_slice_action(analyzer.source(), &url, diagnostic, &index)
            {
                actions.push(action.into());
            }
            continue;
        }
        if range.start < requested.start || requested.end < range.end {
            continue;
        }
        let Some(name) = diagnostic.subject.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };

        const UNDEFINED_LABEL: &str =
            animatix_syntax::diagnostics::DiagnosticCode::UndefinedLabel.as_str();
        const UNUSED_LABEL: &str =
            animatix_syntax::diagnostics::DiagnosticCode::UnusedLabel.as_str();
        const UNKNOWN_CALLABLE: &str =
            animatix_analyzer::AnalyzerDiagnosticCode::UnknownCallable.as_str();

        match diagnostic.code.as_deref() {
            Some(code @ (UNDEFINED_LABEL | UNKNOWN_CALLABLE)) => {
                let candidates = if code == UNDEFINED_LABEL {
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
                if code == UNDEFINED_LABEL {
                    actions.push(declare_actor_action(analyzer.source(), &url, name).into());
                }
            },
            Some(UNUSED_LABEL) => {
                if let Some(action) = remove_declaration_action(analyzer, &url, name, &index) {
                    actions.push(action.into());
                }
            },
            _ => {},
        }
    }

    let edits = unused_removal_edits(analyzer, &index, &diagnostics);
    if !edits.is_empty() {
        let workspace_action = remove_all_unused_workspace_action(&analyzers, &url, &edits);
        let title = format!("Remove all {} unused declarations", edits.len());
        actions.push(source_action(title, single_file_edit(&url, edits)).into());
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

fn replace_bracket_list_action(
    source: &str,
    url: &Url,
    diagnostic: &animatix_analyzer::Diagnostic,
    index: &LineIndex<'_>,
) -> Option<CodeAction> {
    let start_byte = index.line_col_to_byte(diagnostic.line, diagnostic.col);
    let end_byte = index.line_col_to_byte(diagnostic.end_line, diagnostic.end_col);
    let bytes = source.as_bytes();
    if end_byte < start_byte + 2
        || bytes.get(start_byte) != Some(&b'[')
        || bytes.get(end_byte - 1) != Some(&b']')
    {
        return None;
    }
    let edits = vec![
        TextEdit::new(byte_range(index, end_byte - 1, end_byte), "}".to_string()),
        TextEdit::new(byte_range(index, start_byte, start_byte + 1), "{".to_string()),
    ];
    Some(CodeAction {
        title: "Replace '[...]' with '{...}'".to_string(),
        kind: Some(CodeActionKind::QUICKFIX),
        edit: Some(single_file_edit(url, edits)),
        is_preferred: Some(true),
        ..CodeAction::default()
    })
}

fn replace_array_slice_action(
    source: &str,
    url: &Url,
    diagnostic: &animatix_analyzer::Diagnostic,
    index: &LineIndex<'_>,
) -> Option<CodeAction> {
    let start_byte = index.line_col_to_byte(diagnostic.line, diagnostic.col);
    let end_byte = index.line_col_to_byte(diagnostic.end_line, diagnostic.end_col);
    let bytes = source.as_bytes();
    if end_byte <= start_byte || end_byte > bytes.len() {
        return None;
    }
    // The diagnostic covers `start:end` / `start..end`; rewrite its separator
    // to the inclusive range operator `..=`.
    let (separator_start, separator_len) = (start_byte..end_byte).find_map(|position| {
        if bytes.get(position) == Some(&b':') {
            Some((position, 1))
        } else if bytes.get(position) == Some(&b'.')
            && position + 1 < end_byte
            && bytes.get(position + 1) == Some(&b'.')
        {
            Some((position, 2))
        } else {
            None
        }
    })?;
    let edit = TextEdit::new(
        byte_range(index, separator_start, separator_start + separator_len),
        "..=".to_string(),
    );
    Some(CodeAction {
        title: "Use inclusive range syntax '..='".to_string(),
        kind: Some(CodeActionKind::QUICKFIX),
        edit: Some(single_file_edit(url, vec![edit])),
        is_preferred: Some(true),
        ..CodeAction::default()
    })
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

/// Remove only an unused private binding with a complete parsed statement.
fn remove_declaration_action(
    analyzer: &animatix_analyzer::Analyzer,
    url: &Url,
    name: &str,
    index: &LineIndex<'_>,
) -> Option<CodeAction> {
    let (start_byte, end_byte) = analyzer.unused_binding_removal(name, index)?;
    let edit = TextEdit::new(byte_range(index, start_byte, end_byte), String::new());
    Some(quick_fix(format!("Remove unused '{name}'"), url, edit, None))
}

/// Removal edits for one document's unused top-level declarations.
///
/// Empty when the document has fewer than two removable declarations.
fn unused_removal_edits(
    analyzer: &animatix_analyzer::Analyzer,
    index: &LineIndex<'_>,
    diagnostics: &[animatix_analyzer::Diagnostic],
) -> Vec<TextEdit> {
    let mut ranges: Vec<_> = diagnostics
        .iter()
        .filter(|d| {
            d.code.as_deref()
                == Some(animatix_syntax::diagnostics::DiagnosticCode::UnusedLabel.as_str())
        })
        .filter_map(|d| analyzer.unused_binding_removal(d.subject.as_deref()?, index))
        .collect();
    ranges.sort_unstable();
    ranges.dedup();
    if ranges.len() < 2 {
        return Vec::new();
    }

    // Apply the sorted ranges from the end so earlier offsets stay valid.
    ranges
        .into_iter()
        .rev()
        .map(|(start, end)| TextEdit::new(byte_range(index, start, end), String::new()))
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
    for (uri, analyzer) in analyzers {
        if uri == current_url.as_str() {
            continue;
        }
        let index = LineIndex::new(analyzer.source());
        let edits = unused_removal_edits(analyzer, &index, &analyzer.diagnostics());
        if !edits.is_empty()
            && let Ok(url) = Url::parse(uri)
        {
            changes.insert(url, edits);
        }
    }
    if changes.is_empty() {
        return None;
    }
    changes.insert(current_url.clone(), current_edits.to_vec());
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

#[cfg(test)]
mod tests;
