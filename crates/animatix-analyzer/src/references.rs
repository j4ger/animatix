//! Find-references provider.

use animatix_syntax::occurrence::Occurrence;
use animatix_syntax::token::LineIndex;

use crate::positions::utf16_range_from_index;

/// Find all references to the first declaration of `symbol_name`.
///
/// Callers that know the cursor position should prefer [`find_references_at`]
/// so shadowed bindings resolve to the declaration the user is actually on.
pub fn find_references(
    occurrences: &[Occurrence],
    source: &str,
    symbol_name: &str,
) -> Vec<(usize, usize, usize, usize)> {
    let target = occurrences
        .iter()
        .find(|o| o.declaration && o.name == symbol_name)
        .or_else(|| occurrences.iter().find(|o| o.name == symbol_name));
    let Some(target) = target else {
        return Vec::new();
    };
    references_for(occurrences, &LineIndex::new(source), target)
}

/// Find all references to the binding at `(line, col)`, resolving through
/// lexical parent scopes when the occurrence is not itself a declaration.
pub fn find_references_at(
    occurrences: &[Occurrence],
    source: &str,
    line: usize,
    col: usize,
) -> Vec<(usize, usize, usize, usize)> {
    // LSP positions count UTF-16 code units, not Unicode scalar values.
    let index = LineIndex::new(source);
    let byte = index.line_col_to_byte_utf16(line, col);
    let Some(target) = occurrences.iter().find(|o| byte >= o.span.start && byte < o.span.end)
    else {
        return Vec::new();
    };
    references_for(occurrences, &index, target)
}

fn references_for(
    occurrences: &[Occurrence],
    index: &LineIndex<'_>,
    target: &Occurrence,
) -> Vec<(usize, usize, usize, usize)> {
    let binding_scope = resolve_scope(occurrences, target);
    occurrences
        .iter()
        .filter(|o| o.name == target.name && resolve_scope(occurrences, o) == binding_scope)
        .map(|occurrence| utf16_range_from_index(index, occurrence.span))
        .collect()
}

/// Find the scope that declares `target.name`, walking outward through the
/// parser-recorded scope chain.
///
/// Shared with unresolved-name analysis so find-references and the
/// `unresolved-variable` warning cannot disagree about which binding an
/// occurrence belongs to.
pub(crate) fn resolve_scope(occurrences: &[Occurrence], target: &Occurrence) -> Option<u32> {
    let mut scope = target.scope_id;
    let mut parent = target.parent_scope_id;
    while let Some(current) = scope {
        if occurrences
            .iter()
            .any(|o| o.declaration && o.scope_id == Some(current) && o.name == target.name)
        {
            return Some(current);
        }
        scope = parent;
        parent = occurrences.iter().find(|o| o.scope_id == scope).and_then(|o| o.parent_scope_id);
    }
    None
}
