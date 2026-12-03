//! Go-to-definition provider.

use std::path::Path;

use animatix_syntax::token::{Token, TokenKind, line_col_to_byte_utf16, token_at_byte};

use crate::Workspace;
use crate::symbol_table::SymbolTable;
use crate::types::Location;

/// Find the definition location of a symbol at a cursor position.
pub fn definition_at(
    symbols: &SymbolTable,
    tokens: &[Token],
    source: &str,
    workspace: Option<&Workspace>,
    path: Option<&Path>,
    line: usize,
    col: usize,
) -> Option<Location> {
    // LSP positions count UTF-16 code units, not Unicode scalar values.
    let byte = line_col_to_byte_utf16(source, line, col);
    let token = token_at_byte(tokens, byte)?;
    let text = match &token.kind {
        TokenKind::Ident(name) => name,
        _ => return None,
    };

    if let Some(location) = symbol_location(symbols, text, None) {
        return Some(location);
    }

    if let Some(workspace) = workspace
        && let Some(path) = path
    {
        for import in &symbols.imports {
            let import_path = Workspace::resolve_import_path(path, &import.path);
            if let Some(imported) = workspace.file_symbols(&import_path)
                && let Some(location) = symbol_location(&imported, text, Some(&import_path))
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
    // AST spans are one-based. Analyzer locations are zero-based.
    Some(Location {
        file: file.map(|path| path.display().to_string()),
        line: line.saturating_sub(1),
        col: col.saturating_sub(1),
    })
}
