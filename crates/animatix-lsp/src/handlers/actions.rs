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

    if let Some(action) = remove_all_unused_action(analyzer, &diagnostics, &url) {
        actions.push(CodeActionOrCommand::CodeAction(action));
    }
    if let Some(action) = remove_all_unused_workspace_action(&analyzers, &diagnostics) {
        actions.push(CodeActionOrCommand::CodeAction(action));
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
    let decl_byte = animatix_analyzer::first_declaration_byte(analyzer.occurrences(), name)?;
    // Only top-level declarations are safe to remove: an inline child (an
    // effect stage inside a Filter, an actor inside a Row) renders as part of
    // its parent even when its label is never referenced, so deleting it
    // would silently change the output.
    if !animatix_analyzer::is_top_level_position(analyzer.source(), decl_byte) {
        return None;
    }
    let (start_byte, end_byte) =
        animatix_analyzer::statement_removal_range(analyzer.source(), decl_byte)?;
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
    let mut ranges =
        animatix_analyzer::batch_removal_ranges(analyzer.occurrences(), analyzer.source(), &names);
    if ranges.len() < 2 {
        return Vec::new();
    }
    // Reverse order: each edit's range stays valid as earlier ones are applied.
    ranges.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));

    let source = analyzer.source();
    let index = LineIndex::new(source);
    ranges
        .into_iter()
        .map(|(start, end)| TextEdit::new(byte_range(&index, start, end), String::new()))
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
    current_diagnostics: &[animatix_analyzer::Diagnostic],
) -> Option<CodeAction> {
    // The action only exists when the cleanup spans documents, so the current
    // document has to qualify first. Checking that before touching any other
    // file keeps the common case (nothing to clean here) at the cost of one
    // document instead of the whole session — diagnostics are ~0.4ms per
    // file, which is ~11ms across 30 open documents.
    if unused_label_count(current_diagnostics) < 2 {
        return None;
    }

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
