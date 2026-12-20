//! Code-action inputs: spelling suggestions for likely typos, plus the source
//! ranges the structural fixes need.
//!
//! The two most common diagnostics in real content are `undefined-label` (a
//! reference to a name nothing declares) and `unused-label` (a declaration
//! nothing references). They are usually two views of the same typo, so the
//! useful fixes are "did you mean X?" over the names that *do* exist in the
//! same role, "remove the unused declaration", and "declare the missing
//! actor". This module produces the candidates and computes the ranges; the
//! LSP turns them into edits.

use std::collections::HashSet;

use animatix_syntax::ast::{Span, Stmt};
use animatix_syntax::occurrence::{Occurrence, OccurrenceKind};
use animatix_syntax::symbol_table::{LabelKind, SymbolTable};
use animatix_syntax::token::LineIndex;

/// A suggested replacement for a misspelled name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellingCandidate {
    /// The existing name the author probably meant.
    pub name: String,
    /// Edit distance from the misspelling.
    pub distance: usize,
}

/// Maximum edit distance considered a plausible typo.
///
/// Scaled by name length: short names need an exact-ish match (one edit on a
/// three-letter name is usually coincidence), longer names tolerate two.
fn max_distance_for(len: usize) -> usize {
    match len {
        0..=3 => 1,
        4..=8 => 2,
        _ => 3,
    }
}

/// Levenshtein distance, capped at `cap` for early exit.
fn edit_distance(a: &str, b: &str, cap: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > cap {
        return cap + 1;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

fn suggest<'a>(
    names: impl Iterator<Item = &'a str>,
    misspelled: &str,
    limit: usize,
) -> Vec<SpellingCandidate> {
    let cap = max_distance_for(misspelled.chars().count());
    let mut candidates: Vec<SpellingCandidate> = names
        .filter(|name| *name != misspelled)
        .filter_map(|name| {
            let distance = edit_distance(misspelled, name, cap);
            (distance <= cap).then(|| SpellingCandidate {
                name: name.to_string(),
                distance,
            })
        })
        .collect();
    candidates.sort_by(|a, b| a.distance.cmp(&b.distance).then_with(|| a.name.cmp(&b.name)));
    candidates.truncate(limit);
    candidates
}

/// Suggest declared label names close to `misspelled`.
///
/// Only names present in the symbol table are considered, so every suggestion
/// is a name that actually exists in this file (or its imports). Results are
/// sorted by distance then name, and capped at `limit`.
pub fn suggest_label_names(
    symbols: &SymbolTable,
    misspelled: &str,
    limit: usize,
) -> Vec<SpellingCandidate> {
    suggest(symbols.labels.keys().map(String::as_str), misspelled, limit)
}

/// Suggest callable names close to `misspelled`.
///
/// If `misspelled` (or its leaf segment after `::`) exactly matches a built-in
/// domain-namespaced callable (e.g. `damp` -> `phys::damp`, `stats::damp` ->
/// `phys::damp`), those qualified names are prioritized first.
pub fn suggest_callable_names(
    symbols: &SymbolTable,
    misspelled: &str,
    limit: usize,
) -> Vec<SpellingCandidate> {
    if limit == 0 || misspelled.is_empty() {
        return Vec::new();
    }
    let leaf = misspelled.rsplit("::").next().unwrap_or(misspelled);
    let mut exact_domain: Vec<SpellingCandidate> = animatix_core::builtins::callable::callables()
        .iter()
        .filter(|callable| callable.namespace != "std" && callable.name == leaf)
        .map(|callable| callable.qualified_name())
        .filter(|qualified| qualified != misspelled)
        .map(|name| SpellingCandidate { name, distance: 0 })
        .collect();
    exact_domain.sort_by(|a, b| a.name.cmp(&b.name));
    exact_domain.dedup_by(|a, b| a.name == b.name);
    if exact_domain.len() >= limit {
        exact_domain.truncate(limit);
        return exact_domain;
    }

    let mut functions: std::collections::HashSet<&str> = symbols.all_functions().collect();
    let include_std_prefix = misspelled.starts_with("std::");
    let extra_qualified: Vec<String> = animatix_core::builtins::callable::callables()
        .iter()
        .filter(|callable| callable.namespace != "std" || include_std_prefix)
        .map(|callable| callable.qualified_name())
        .collect();
    for callable in animatix_core::builtins::callable::callables() {
        if callable.namespace == "std" {
            functions.insert(callable.name.as_str());
        }
    }
    for qualified in &extra_qualified {
        functions.insert(qualified.as_str());
    }
    for hit in &exact_domain {
        functions.remove(hit.name.as_str());
    }
    let remaining = limit - exact_domain.len();
    exact_domain.extend(suggest(functions.into_iter(), misspelled, remaining));
    exact_domain
}

/// Check the brace/paren nesting at a byte position. This does not establish
/// whether a declaration is unused or safe to delete.
pub fn is_top_level_position(source: &str, byte: usize) -> bool {
    let mut brace_depth: i64 = 0;
    let mut paren_depth: i64 = 0;
    let mut in_string = false;
    for token in source.bytes().take(byte) {
        match token {
            b'"' => in_string = !in_string,
            b'\n' => in_string = false,
            _ if in_string => {},
            b'{' => brace_depth += 1,
            b'}' => brace_depth -= 1,
            b'(' => paren_depth += 1,
            b')' => paren_depth -= 1,
            _ => {},
        }
    }
    brace_depth <= 0 && paren_depth <= 0
}

/// Byte offset of the first declaration of `name`, if one was recorded.
pub fn first_declaration_byte(occurrences: &[Occurrence], name: &str) -> Option<usize> {
    occurrences
        .iter()
        .find(|o| o.declaration && o.name == name && matches!(o.kind, OccurrenceKind::Label))
        .map(|o| o.span.start)
}

/// Full parsed extent of a top-level declaration. The caller decides whether
/// removal is semantically appropriate. Shared-line neighbors and comments
/// outside the declaration are preserved.
pub fn statement_removal_range(source: &str, decl_byte: usize) -> Option<(usize, usize)> {
    let (stmts, errors) = animatix_syntax::parser::parse_source(source);
    if !errors.is_empty() {
        return None;
    }
    let index = LineIndex::new(source);
    stmts?.iter().find_map(|stmt| {
        let (Stmt::LetDecl {
            span: Some(span), ..
        }
        | Stmt::ActorDecl {
            span: Some(span), ..
        }) = stmt
        else {
            return None;
        };
        let range = deletion_range(source, &index, *span);
        (range.0 <= decl_byte && decl_byte < range.1).then_some(range)
    })
}

fn deletion_range(source: &str, index: &LineIndex<'_>, span: Span) -> (usize, usize) {
    let start = index.line_col_to_byte(span.start_line - 1, span.start_col - 1);
    let end = index.line_col_to_byte(span.end_line - 1, span.end_col - 1);
    let line_start = index.line_col_to_byte(span.start_line - 1, 0);
    let line_end = source[end..].find('\n').map_or(source.len(), |i| end + i + 1);
    if source[line_start..start].trim().is_empty() && source[end..line_end].trim().is_empty() {
        (line_start, line_end)
    } else {
        (start, end)
    }
}

impl crate::Analyzer {
    /// Locate the complete statement for a private, unreferenced top-level
    /// binding. Actors can render or have implicit effects without references.
    pub fn unused_binding_removal(
        &self,
        name: &str,
        index: &LineIndex<'_>,
    ) -> Option<(usize, usize)> {
        let info = self.symbols.labels.get(name)?;
        if info.kind != LabelKind::Let
            || info.is_pub
            || !self.parse_errors.is_empty()
            || !self.token_issues.is_empty()
            || self.symbols.referenced_labels.contains(name)
        {
            return None;
        }
        // Reject ambiguous names and references in roles beyond the lint pass.
        let mut instances = self.occurrences.iter().filter(|occurrence| occurrence.name == name);
        let declaration = instances.next()?;
        if !declaration.declaration
            || declaration.kind != OccurrenceKind::Variable
            || instances.next().is_some()
        {
            return None;
        }
        self.ast()?.iter().find_map(|stmt| match stmt {
            Stmt::LetDecl {
                is_pub: false,
                name: binding,
                span: Some(span),
                ..
            } if binding == name => Some(deletion_range(self.source(), index, *span)),
            _ => None,
        })
    }
}

/// Removal range for one unused private top-level binding.
pub fn declaration_removal_range(
    occurrences: &[Occurrence],
    source: &str,
    name: &str,
) -> Option<(usize, usize)> {
    if !occurrences
        .iter()
        .any(|occurrence| occurrence.declaration && occurrence.name == name)
    {
        return None;
    }
    crate::Analyzer::new(source).unused_binding_removal(name, &LineIndex::new(source))
}

/// The line index a new top-level declaration should be inserted before.
///
/// Declarations must precede their uses, and uses live in keyframes
/// (`#0s …`) and `always` blocks — so insert before the first top-level
/// keyframe marker or narration paragraph, else before the first top-level `always`, else at the end
/// of the file. Returns `source.lines().count()` for the append case.
pub fn declaration_insertion_line(source: &str) -> usize {
    let mut brace_depth: i64 = 0;
    let mut paren_depth: i64 = 0;
    let mut in_string = false;
    let mut escape = false;
    let first_narration_line = animatix_syntax::narration::paragraphs(source)
        .first()
        .map(|p| source[..p.span.start].bytes().filter(|byte| *byte == b'\n').count());
    let mut first_always: Option<usize> = None;

    for (index, line) in source.lines().enumerate() {
        let trimmed = line.trim_start();
        if brace_depth == 0 && paren_depth == 0 {
            if first_narration_line == Some(index) || is_keyframe_marker(trimmed) {
                return index;
            }
            if first_always.is_none() && trimmed.starts_with("always") {
                first_always = Some(index);
            }
        }
        // Track nesting so a `#…` inside a block or string is not mistaken
        // for a top-level keyframe marker.
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if in_string {
                match c {
                    '\\' => escape = true,
                    '"' if !escape => in_string = false,
                    _ => escape = false,
                }
                continue;
            }
            match c {
                '"' => in_string = true,
                '/' if chars.peek() == Some(&'/') => break,
                '{' => brace_depth += 1,
                '}' => brace_depth -= 1,
                '(' => paren_depth += 1,
                ')' => paren_depth -= 1,
                _ => {},
            }
        }
    }

    first_always.unwrap_or(source.lines().count())
}

/// True when a trimmed line starts a keyframe and therefore changes timing.
fn is_keyframe_marker(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix('#') else {
        return false;
    };
    let rest = rest.strip_prefix('+').unwrap_or(rest);
    let rest = rest.trim_start();
    if rest.starts_with(|c: char| c.is_ascii_digit() || c == '(') {
        return true;
    }
    let after_label = rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
    after_label.len() < rest.len() && after_label.trim_start().starts_with(['@', '['])
}

/// The statement text to insert when declaring a missing actor named `name`.
///
/// `Rect` with an explicit size renders visibly and accepts every common
/// timeline callable as a target, which is what the author was trying to reference.
pub fn missing_actor_statement(name: &str) -> String {
    let rect_info = animatix_core::builtins::catalog_lookup("Rect");
    let type_name = rect_info.map(|info| info.type_name.as_ref()).unwrap_or("Rect");
    let stub = rect_info.and_then(|info| info.default_stub).unwrap_or("size: (100, 100)");
    format!("{name}: {type_name}, {stub}\n")
}

/// Removal ranges for unused private top-level bindings among the given names.
///
/// Returns one `(start_byte, end_byte)` per name that resolves to a removable
/// top-level statement, de-duplicated and sorted by position. Names that are
/// not declared, are declared inline (removal-unsafe), or whose statement
/// extent cannot be determined are skipped — so callers can offer a batched
/// cleanup without risking a wrong edit.
pub fn batch_removal_ranges(
    occurrences: &[Occurrence],
    source: &str,
    names: &[String],
) -> Vec<(usize, usize)> {
    if names.is_empty() {
        return Vec::new();
    }
    let analyzer = crate::Analyzer::new(source);
    let index = LineIndex::new(source);
    let mut pending: HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut ranges: Vec<_> = occurrences
        .iter()
        .filter(|occurrence| occurrence.declaration && pending.remove(occurrence.name.as_str()))
        .filter_map(|occurrence| analyzer.unused_binding_removal(&occurrence.name, &index))
        .collect();
    ranges.sort_unstable();
    ranges.dedup();
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Analyzer;

    fn symbol_table(source: &str) -> SymbolTable {
        Analyzer::new(source).symbols().clone()
    }

    #[test]
    fn suggests_close_label_names() {
        let symbols = symbol_table("header: Text, text: \"h\"\nbody: Text, text: \"b\"\n");
        let picks = suggest_label_names(&symbols, "haeder", 3);
        assert_eq!(picks.first().map(|c| c.name.as_str()), Some("header"));
    }

    #[test]
    fn ignores_unrelated_names() {
        let symbols = symbol_table("header: Text, text: \"h\"\n");
        assert!(
            suggest_label_names(&symbols, "zzzzzzzz", 3).is_empty(),
            "a name nothing resembles must yield no suggestion"
        );
    }

    #[test]
    fn short_names_need_a_near_match() {
        let symbols = symbol_table("ab: Text, text: \"x\"\n");
        // One edit from a two-letter name is still plausible (`abc` -> `ab`).
        let picks = suggest_label_names(&symbols, "abc", 3);
        assert_eq!(picks.first().map(|c| c.name.as_str()), Some("ab"));
    }

    #[test]
    fn suggests_close_callable_names() {
        let symbols = symbol_table("box: Rect, size: (1, 1)\n");
        let picks = suggest_callable_names(&symbols, "fadein", 3);
        assert!(
            picks.iter().any(|c| c.name == "fade_in"),
            "snake_case callable is suggested for its typo: {picks:?}"
        );
    }

    #[test]
    fn results_are_ranked_and_capped() {
        let symbols = symbol_table(
            "card: Text, text: \"a\"\ncard2: Text, text: \"b\"\ncart: Text, text: \"c\"\n",
        );
        let picks = suggest_label_names(&symbols, "card", 2);
        assert!(picks.len() <= 2, "limit respected");
        // Sorted ascending by distance.
        for pair in picks.windows(2) {
            assert!(pair[0].distance <= pair[1].distance);
        }
    }
    #[test]
    fn removal_range_covers_single_line_statement() {
        let source = "box: Rect, size: (100, 100)\nkeep: Text, text: \"k\"\n";
        let decl = source.find("box").unwrap();
        let (start, end) = statement_removal_range(source, decl).unwrap();
        assert_eq!(&source[start..end], "box: Rect, size: (100, 100)\n");
    }

    #[test]
    fn removal_range_covers_braced_statement() {
        let source = "panel: Filter, size: (1, 2) {\n  pix: Blur, radius: 4\n}\nkeep: Text\n";
        let decl = source.find("panel").unwrap();
        let (start, end) = statement_removal_range(source, decl).unwrap();
        assert_eq!(
            &source[start..end],
            "panel: Filter, size: (1, 2) {\n  pix: Blur, radius: 4\n}\n"
        );
    }

    #[test]
    fn removal_range_ignores_braces_in_strings_and_comments() {
        let source = "t: Text, text: \"a}b\" // } not a close\nkeep: Text\n";
        let decl = source.find("t:").unwrap();
        let (start, end) = statement_removal_range(source, decl).unwrap();
        assert_eq!(&source[end..], " // } not a close\nkeep: Text\n");
        assert!(source[start..end].contains("a}b"));
    }

    #[test]
    fn removal_range_ignores_math_blocks() {
        let source = "eq: $$ x { y } $$\nkeep: Text\n";
        let decl = source.find("eq:").unwrap();
        let (start, end) = statement_removal_range(source, decl).unwrap();
        assert_eq!(&source[start..end], "eq: $$ x { y } $$\n");
    }

    #[test]
    fn insertion_line_lands_before_first_keyframe() {
        let source = "a: Text, text: \"x\"\n#0s\nfade_in(target: a, duration: 1s)\n";
        assert_eq!(declaration_insertion_line(source), 1);
    }

    #[test]
    fn insertion_line_lands_before_first_narration_paragraph() {
        let source = "# Intro\n/// Spoken text.\nfade_in(target: missing)\n";
        assert_eq!(declaration_insertion_line(source), 1);
        let source = "# Intro\n#narration@first\n/// Spoken text.\nfade_in(target: missing)\n";
        assert_eq!(declaration_insertion_line(source), 1);
    }

    #[test]
    fn insertion_line_handles_spaced_keyframes_and_always() {
        assert_eq!(declaration_insertion_line("# 0s\n"), 0, "spaced marker");
        assert_eq!(declaration_insertion_line("#+1s\n"), 0, "relative marker");
        assert_eq!(declaration_insertion_line("# Intro\n"), 1, "scene marker is not a keyframe");
        assert_eq!(declaration_insertion_line("always {\n  x = 1\n}\n"), 0);
        assert_eq!(declaration_insertion_line(""), 0, "empty file appends at 0");
    }

    #[test]
    fn insertion_skips_keyframe_markers_inside_blocks() {
        // The `#` here sits inside a string inside a block: not a top-level
        // keyframe, so insertion falls back to the end.
        let source = "t: Text, text: \"#0s\"\n";
        assert_eq!(declaration_insertion_line(source), 1);
    }

    #[test]
    fn missing_actor_statement_is_parseable() {
        let statement = missing_actor_statement("ghost");
        assert_eq!(statement, "ghost: Rect, size: (100, 100)\n");
    }
    #[test]
    fn batch_ranges_skip_inline_and_unknown_names() {
        let source = "let orphan = (1, 1)\ncallout: Filter, size: (2, 2) {\n  stage: Blur, radius: 3\n}\nstage: Rect\n";
        let analyzer = Analyzer::new(source);
        let names = vec![
            "orphan".to_string(),  // top-level: removable
            "stage".to_string(),   // first declaration is inline, even with a later top-level match
            "missing".to_string(), // never declared: skipped
        ];
        let ranges = batch_removal_ranges(analyzer.occurrences(), source, &names);
        assert_eq!(ranges.len(), 1, "only the top-level declaration is removable: {ranges:?}");
        assert_eq!(&source[ranges[0].0..ranges[0].1], "let orphan = (1, 1)\n");
        assert_eq!(
            declaration_removal_range(analyzer.occurrences(), source, "orphan"),
            Some(ranges[0])
        );
        assert_eq!(declaration_removal_range(analyzer.occurrences(), source, "stage"), None);
        assert_eq!(declaration_removal_range(analyzer.occurrences(), source, "missing"), None);
    }

    #[test]
    fn batch_ranges_are_sorted_and_deduped() {
        let source = "let a1 = (1, 1)\nlet b2 = (2, 2)\n";
        let analyzer = Analyzer::new(source);
        // Same name twice must not produce two overlapping edits.
        let names = vec!["b2".to_string(), "a1".to_string(), "b2".to_string()];
        let ranges = batch_removal_ranges(analyzer.occurrences(), source, &names);
        assert_eq!(ranges.len(), 2, "one range per distinct declaration: {ranges:?}");
        assert!(ranges[0].0 < ranges[1].0, "sorted by position");
    }

    #[test]
    fn cleanup_preserves_ambiguous_and_externally_referenced_names() {
        let source = r#"
config { runtime_inputs: {"remote"} }
pub let exported = 8
let remote = 1
let count = 2
let value = 3
let timeout = 0.2s
let duplicate = 1
let duplicate = 2
#0s
  for i in range(0, count) {
    point[i]: Ellipse, at: (value, 0)
  }
  fade_in(target: point[0], duration: timeout)
"#;
        let analyzer = Analyzer::new(source);
        let index = LineIndex::new(source);
        assert!(analyzer.parse_errors().is_empty());
        for name in [
            "exported",
            "remote",
            "count",
            "value",
            "timeout",
            "duplicate",
            "point",
        ] {
            assert_eq!(analyzer.unused_binding_removal(name, &index), None, "{name}");
        }
        let broken = "let spare = 2\n#0s\nactor: Rect, at: (spare,";
        let analyzer = Analyzer::new(broken);
        assert!(analyzer.unused_binding_removal("spare", &LineIndex::new(broken)).is_none());
    }

    #[test]
    fn batch_ranges_handle_multiline_statements() {
        let source = "keep: Rect\nlet big = {1,\n  2\n}\ntail: Rect\n";
        let analyzer = Analyzer::new(source);
        let ranges = batch_removal_ranges(analyzer.occurrences(), source, &["big".to_string()]);
        assert_eq!(ranges.len(), 1);
        let removed = &source[ranges[0].0..ranges[0].1];
        assert!(removed.starts_with("let big ="), "{removed:?}");
        assert!(removed.ends_with("}\n"), "whole braced statement: {removed:?}");
    }

    #[test]
    fn suggests_domain_qualified_callable_for_bare_or_wrong_namespace() {
        let symbols = SymbolTable::build_from_ast(&[]);
        let bare = suggest_callable_names(&symbols, "damp", 3);
        assert_eq!(bare.first().map(|c| c.name.as_str()), Some("phys::damp"));
        assert!(!bare.iter().any(|c| c.name == "damp"));

        let wrong_ns = suggest_callable_names(&symbols, "stats::damp", 3);
        assert_eq!(wrong_ns.first().map(|c| c.name.as_str()), Some("phys::damp"));

        let curve = suggest_callable_names(&symbols, "bezier3", 3);
        assert_eq!(curve.first().map(|c| c.name.as_str()), Some("curve::bezier3"));

        let stats = suggest_callable_names(&symbols, "trapz", 3);
        assert_eq!(stats.first().map(|c| c.name.as_str()), Some("stats::trapz"));
    }
}
