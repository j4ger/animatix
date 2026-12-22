//! Go-to-definition provider.

use std::path::Path;

use animatix_syntax::occurrence::Occurrence;
use animatix_syntax::token::{Token, TokenKind};

use crate::Workspace;
use crate::positions::{LineStartsRef, token_at_byte};
use crate::symbol_table::SymbolTable;
use crate::types::Location;

/// Find the definition location of a symbol at a cursor position using precomputed line starts.
#[allow(clippy::too_many_arguments)]
pub(crate) fn definition_at_with_line_starts(
    symbols: &SymbolTable,
    tokens: &[Token],
    occurrences: &[Occurrence],
    line_index: LineStartsRef<'_>,
    workspace: Option<&Workspace>,
    path: Option<&Path>,
    line: usize,
    col: usize,
) -> Option<Location> {
    // LSP positions count UTF-16 code units, not Unicode scalar values.
    let byte = line_index.line_col_to_byte_utf16(line, col);
    let token = token_at_byte(tokens, byte)?;
    let text = match &token.kind {
        TokenKind::Ident(name) => name,
        _ => return None,
    };

    if let Some(target) = occurrences
        .iter()
        .filter(|o| byte >= o.span.start && byte < o.span.end)
        .max_by_key(|o| o.kind.specificity())
    {
        let scopes = crate::references::ScopeIndex::new(occurrences);
        if let Some(decl_scope) = scopes.resolve(target)
            && let Some(decl) = occurrences
                .iter()
                .find(|o| o.declaration && o.name == target.name && o.scope_id == Some(decl_scope))
        {
            let (decl_line, decl_col) = line_index.byte_to_line_col_utf16(decl.span.start);
            return Some(Location {
                file: None,
                line: decl_line,
                col: decl_col,
            });
        }
    }

    if let Some(location) = symbol_location(symbols, text, None) {
        return Some(location);
    }

    if let Some(workspace) = workspace
        && let Some(path) = path
    {
        for import in &symbols.imports {
            let import_path = Workspace::resolve_import_path(path, &import.path);
            if let Some(imported) = workspace.file_symbols(&import_path)
                && let Some(location) =
                    imported_symbol_location(workspace, &imported, text, &import_path)
            {
                return Some(location);
            }
        }
    }

    None
}

fn symbol_location(symbols: &SymbolTable, name: &str, file: Option<&Path>) -> Option<Location> {
    let (line, col) = if let Some(info) = symbols.labels.get(name) {
        (info.line, info.col)
    } else if let Some(info) = symbols.components.get(name) {
        (info.line, info.col)
    } else {
        let info = symbols.scenes.get(name)?;
        (info.line, info.col)
    };
    // Imported symbols merged into the local table carry unset (0, 0) positions;
    // skip them during local lookup so cross-file resolution locates the source file.
    if file.is_none() && line == 0 {
        return None;
    }
    // AST spans are one-based. Analyzer locations are zero-based.
    Some(Location {
        file: file.map(|path| path.display().to_string()),
        line: line.saturating_sub(1),
        col: col.saturating_sub(1),
    })
}

fn imported_symbol_location(
    workspace: &Workspace,
    imported: &SymbolTable,
    name: &str,
    import_path: &Path,
) -> Option<Location> {
    let mut loc = symbol_location(imported, name, Some(import_path))?;
    if loc.line == 0
        && loc.col == 0
        && let Some(source) = workspace.source(import_path)
    {
        let (_, _, occurrences) = animatix_syntax::parser::parse_source_with_occurrences(&source);
        if let Some(decl) = occurrences.iter().find(|o| o.declaration && o.name == name) {
            let line_starts = animatix_syntax::token::LineIndex::compute_line_starts(&source);
            let line_index = LineStartsRef::new(&source, &line_starts);
            let (decl_line, decl_col) = line_index.byte_to_line_col_utf16(decl.span.start);
            loc.line = decl_line;
            loc.col = decl_col;
        }
    }
    Some(loc)
}
