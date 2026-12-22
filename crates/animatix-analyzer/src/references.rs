//! Find-references provider.

use std::collections::{HashMap, HashSet};

use animatix_syntax::occurrence::{Occurrence, OccurrenceKind};

fn is_bare_assignment_target(occurrence: &Occurrence, source: &str) -> bool {
    if occurrence.kind != OccurrenceKind::Property || occurrence.declaration {
        return false;
    }
    let Some(before) = source.get(..occurrence.span.start) else {
        return false;
    };
    if before.trim_end().ends_with('.') {
        return false;
    }
    let Some(after) = source.get(occurrence.span.end..) else {
        return false;
    };
    let after = after.trim_start();
    !after.starts_with("==")
        && ["+=", "-=", "*=", "/=", ":=", "="].iter().any(|op| after.starts_with(op))
}

fn is_binding_occurrence(occurrence: &Occurrence, source: &str) -> bool {
    match occurrence.kind {
        OccurrenceKind::Property => is_bare_assignment_target(occurrence, source),
        OccurrenceKind::Modifier | OccurrenceKind::EnumMember | OccurrenceKind::Wildcard => false,
        _ => true,
    }
}

use crate::positions::LineStartsRef;

/// Pre-indexed lexical scope table built in $O(N)$ so scope resolution across
/// all occurrences stays linear instead of scanning `occurrences` quadratically.
pub(crate) struct ScopeIndex<'a> {
    declarations: HashSet<(u32, &'a str)>,
    parents: HashMap<u32, Option<u32>>,
}

impl<'a> ScopeIndex<'a> {
    pub(crate) fn new(occurrences: &'a [Occurrence]) -> Self {
        let mut declarations = HashSet::new();
        let mut parents = HashMap::new();
        for occurrence in occurrences {
            if let Some(scope_id) = occurrence.scope_id {
                parents.entry(scope_id).or_insert(occurrence.parent_scope_id);
                if occurrence.declaration {
                    declarations.insert((scope_id, occurrence.name.as_str()));
                }
            }
        }
        Self {
            declarations,
            parents,
        }
    }

    /// Find the scope that declares `target.name`, walking outward through the
    /// parser-recorded scope chain.
    pub(crate) fn resolve(&self, target: &Occurrence) -> Option<u32> {
        let mut scope = target.scope_id;
        let mut parent = target.parent_scope_id;
        while let Some(current) = scope {
            if self.declarations.contains(&(current, target.name.as_str())) {
                return Some(current);
            }
            scope = parent;
            parent = scope.and_then(|id| self.parents.get(&id).copied().flatten());
        }
        None
    }
}

/// Find all references to the first declaration of `symbol_name` using
/// precomputed line starts.
pub(crate) fn find_references_with_line_starts(
    occurrences: &[Occurrence],
    index: LineStartsRef<'_>,
    symbol_name: &str,
) -> Vec<(usize, usize, usize, usize)> {
    let source = index.source();
    let target = occurrences
        .iter()
        .find(|o| o.declaration && o.name == symbol_name && is_binding_occurrence(o, source))
        .or_else(|| {
            occurrences
                .iter()
                .find(|o| o.name == symbol_name && is_binding_occurrence(o, source))
        });
    let Some(target) = target else {
        return Vec::new();
    };
    references_for(occurrences, index, target)
}

/// Find all references to the binding at `(line, col)`, resolving through
/// lexical parent scopes when the occurrence is not itself a declaration.
pub fn find_references_at(
    occurrences: &[Occurrence],
    source: &str,
    line: usize,
    col: usize,
) -> Vec<(usize, usize, usize, usize)> {
    let line_starts = animatix_syntax::token::LineIndex::compute_line_starts(source);
    find_references_at_with_line_starts(
        occurrences,
        LineStartsRef::new(source, &line_starts),
        line,
        col,
    )
}

/// Find all references to the binding at `(line, col)` using precomputed line
/// starts, resolving through lexical parent scopes when the occurrence is not
/// itself a declaration.
pub(crate) fn find_references_at_with_line_starts(
    occurrences: &[Occurrence],
    index: LineStartsRef<'_>,
    line: usize,
    col: usize,
) -> Vec<(usize, usize, usize, usize)> {
    let byte = index.line_col_to_byte_utf16(line, col);
    let Some(target) = occurrences
        .iter()
        .filter(|o| byte >= o.span.start && byte < o.span.end)
        .max_by_key(|o| o.kind.specificity())
    else {
        return Vec::new();
    };
    references_for(occurrences, index, target)
}

fn references_for(
    occurrences: &[Occurrence],
    index: LineStartsRef<'_>,
    target: &Occurrence,
) -> Vec<(usize, usize, usize, usize)> {
    let source = index.source();
    if !is_binding_occurrence(target, source) {
        return Vec::new();
    }
    let scopes = ScopeIndex::new(occurrences);
    let binding_scope = scopes.resolve(target);
    occurrences
        .iter()
        .filter(|o| {
            o.name == target.name
                && is_binding_occurrence(o, source)
                && scopes.resolve(o) == binding_scope
        })
        .map(|occurrence| index.utf16_range(occurrence.span))
        .collect()
}

/// Find the scope that declares `target.name`, walking outward through the
/// parser-recorded scope chain.
///
/// Shared with rename analysis so single-occurrence resolution stays consistent
/// with [`ScopeIndex::resolve`].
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
