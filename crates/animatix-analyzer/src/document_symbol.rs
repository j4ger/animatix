//! Document symbols (outline view) provider.

use std::collections::HashSet;

use crate::symbol_table::{LabelKind, SymbolTable};
use crate::types::{DocumentSymbol, SymbolKind};

/// Get all document symbols for outline view.
///
/// Positions are 0-based (LSP-compatible), normalized from the symbol
/// table's 1-based span positions.
pub(crate) fn document_symbols_excluding_imported(
    symbols: &SymbolTable,
    skip_unpositioned_imports: bool,
) -> Vec<DocumentSymbol> {
    let mut result = Vec::new();

    for (name, info) in &symbols.labels {
        if skip_unpositioned_imports && info.line == 0 {
            continue;
        }
        let kind = match info.kind {
            LabelKind::Actor => SymbolKind::Actor,
            LabelKind::Let => SymbolKind::Variable,
            LabelKind::For => SymbolKind::Variable,
            LabelKind::Always => SymbolKind::Block,
            LabelKind::Component => SymbolKind::Component,
            LabelKind::State => SymbolKind::Variable,
        };
        let detail = match info.kind {
            LabelKind::State => info
                .inferred_type
                .as_ref()
                .map(|ty| format!("pub state: {ty}"))
                .or_else(|| Some("pub state".to_string())),
            _ => info.ty.clone(),
        };
        result.push(DocumentSymbol {
            name: name.clone(),
            kind,
            line: info.line.saturating_sub(1),
            col: info.col.saturating_sub(1),
            detail,
        });
    }

    let mut seen: HashSet<String> = result.iter().map(|s| s.name.clone()).collect();
    for (name, info) in &symbols.components {
        if (skip_unpositioned_imports && info.line == 0) || !seen.insert(name.clone()) {
            continue;
        }
        result.push(DocumentSymbol {
            name: name.clone(),
            kind: SymbolKind::Component,
            line: info.line.saturating_sub(1),
            col: info.col.saturating_sub(1),
            detail: Some(format!("({} params)", info.params.len())),
        });
    }

    result.sort_by_key(|symbol| symbol.line);
    result
}
