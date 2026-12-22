//! Rename support: decide whether a symbol can be renamed and where.
//!
//! Rename safety rests on three things the analyzer already has:
//! scope-aware reference resolution ([`crate::references::find_references_at`]),
//! the parser-recorded occurrence role of the token under the cursor, and the
//! symbol table's visibility flags. This module combines them into one
//! decision so the LSP (and any other consumer) does not re-derive the rules.

use animatix_syntax::occurrence::{Occurrence, OccurrenceKind};
use animatix_syntax::token::{LineIndex, line_col_to_byte_utf16};

use crate::positions::utf16_range_from_index;
use crate::symbol_table::SymbolTable;

/// A rename request resolved to concrete source ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameTarget {
    /// The current name.
    pub name: String,
    /// The range of the identifier under the cursor: `(line, col, end_line,
    /// end_col)`, 0-based.
    pub range: (usize, usize, usize, usize),
    /// Every occurrence to rewrite, including the declaration, as 0-based
    /// `(line, col, end_line, end_col)` ranges.
    pub references: Vec<(usize, usize, usize, usize)>,
    /// Whether the symbol is exported (`pub`), so a cross-file rename may be
    /// needed and a single-file edit could leave importers broken.
    pub is_public: bool,
}

/// Why a symbol cannot be renamed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameRejection {
    /// The cursor is not on an identifier.
    NotAnIdentifier,
    /// The cursor is on a kind whose name is language vocabulary, not a
    /// user-chosen binding.
    NotRenameable {
        /// The role that made it non-renameable, for the message.
        role: &'static str,
    },
}

impl RenameRejection {
    /// A short human-readable reason.
    pub fn message(&self) -> String {
        match self {
            RenameRejection::NotAnIdentifier => "No symbol under the cursor".to_string(),
            RenameRejection::NotRenameable { role } => {
                format!("Cannot rename {role}: it is language vocabulary, not a declared name")
            },
        }
    }
}

/// Check whether `new_name` is usable as a rename target.
///
/// The DSL's identifier shape is a leading letter followed by letters, digits,
/// or `_`, which is what this enforces.
pub fn validate_new_name(new_name: &str) -> Result<(), String> {
    if new_name.is_empty() {
        return Err("New name must not be empty".to_string());
    }
    if new_name == "_" {
        return Err("New name must not be the `_` wildcard".to_string());
    }
    let mut chars = new_name.chars();
    let first = chars.next().expect("non-empty checked above");
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err(format!("New name must start with an ASCII letter or `_`, got `{first}`"));
    }
    if let Some(bad) = chars.find(|c| !(c.is_ascii_alphanumeric() || *c == '_')) {
        return Err(format!("New name must not contain `{bad}`"));
    }
    if new_name.eq_ignore_ascii_case("true")
        || new_name.eq_ignore_ascii_case("false")
        || new_name.eq_ignore_ascii_case("null")
        || animatix_syntax::builtins::KEYWORDS.contains(&new_name)
        || animatix_syntax::builtins::RESERVED_KEYWORDS.contains(&new_name)
    {
        return Err(format!("New name `{new_name}` is a reserved keyword"));
    }
    Ok(())
}

/// Map an occurrence role to a rejection reason when it is not renameable.
fn non_renameable_role(kind: OccurrenceKind) -> Option<&'static str> {
    match kind {
        OccurrenceKind::Label
        | OccurrenceKind::Variable
        | OccurrenceKind::Component
        | OccurrenceKind::Parameter
        | OccurrenceKind::ImportAlias
        | OccurrenceKind::TypeAlias => None,
        OccurrenceKind::Type => Some("a type name"),
        OccurrenceKind::Property => Some("a property name"),
        OccurrenceKind::Function => Some("a function name"),
        OccurrenceKind::Scene => Some("a scene name"),
        OccurrenceKind::Modifier | OccurrenceKind::EnumMember => Some("a built-in modifier"),
        OccurrenceKind::Wildcard => Some("a wildcard"),
    }
}

/// Whether a property-role occurrence is really a bare variable assignment
/// target (`phase += pi`).
///
/// The parser cannot tell a scene variable from an actor's direct-assignment
/// target when it records the single unindexed segment, so it marks both as
/// [`OccurrenceKind::Property`]. A bare target is preceded by no dot and
/// followed by an assignment operator; when its name resolves through the
/// parser scope chain to a declared binding, renaming the binding must include
/// this occurrence. A property segment (`box.size = ...`, `size: value`) fails
/// the dot/operator check and stays rejected.
fn bare_assignment_target_is_renameable(
    occurrence: &Occurrence,
    occurrences: &[Occurrence],
    source: &str,
) -> bool {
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
    let is_assignment = !after.starts_with("==")
        && ["+=", "-=", "*=", "/=", ":=", "="].iter().any(|op| after.starts_with(op));
    if !is_assignment {
        return false;
    }
    let Some(scope) = crate::references::resolve_scope(occurrences, occurrence) else {
        return false;
    };
    occurrences.iter().any(|candidate| {
        candidate.declaration
            && candidate.scope_id == Some(scope)
            && candidate.name == occurrence.name
            && non_renameable_role(candidate.kind).is_none()
    })
}

/// Resolve a rename at `(line, col)`.
///
/// Returns the ranges to rewrite, or a rejection explaining why the symbol
/// cannot be renamed.
pub fn rename_at(
    occurrences: &[Occurrence],
    symbols: &SymbolTable,
    source: &str,
    line: usize,
    col: usize,
) -> Result<RenameTarget, RenameRejection> {
    // LSP positions count UTF-16 code units, not Unicode scalar values.
    let byte = line_col_to_byte_utf16(source, line, col);
    let Some(occurrence) = occurrences
        .iter()
        .filter(|o| byte >= o.span.start && byte < o.span.end)
        .max_by_key(|occurrence| occurrence.kind.specificity())
    else {
        return Err(RenameRejection::NotAnIdentifier);
    };

    if let Some(role) = non_renameable_role(occurrence.kind)
        && !bare_assignment_target_is_renameable(occurrence, occurrences, source)
    {
        return Err(RenameRejection::NotRenameable { role });
    }
    let name = occurrence.name.clone();
    if symbols.has_function(&name) && !symbols.labels.contains_key(&name) {
        return Err(RenameRejection::NotRenameable {
            role: "a function name",
        });
    }
    let references = crate::references::find_references_at(occurrences, source, line, col);
    if references.is_empty() {
        return Err(RenameRejection::NotAnIdentifier);
    }
    let index = LineIndex::new(source);
    let is_public = symbols.labels.get(&name).is_some_and(|info| info.is_pub)
        || symbols.components.get(&name).is_some_and(|info| info.is_pub);

    Ok(RenameTarget {
        name,
        range: utf16_range_from_index(&index, occurrence.span),
        references,
        is_public,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Analyzer;

    fn rename(source: &str, line: usize, col: usize) -> Result<RenameTarget, RenameRejection> {
        let analyzer = Analyzer::new(source);
        rename_at(analyzer.occurrences(), analyzer.symbols(), source, line, col)
    }

    #[test]
    fn renames_only_the_binding_under_the_cursor() {
        // Three separate `x` bindings; renaming one must not touch the others.
        let source = r#"let x = 1
let mapper = (x) => x + 1
outer = x
"#;
        // Cursor on the closure parameter (line 1, col 14).
        let target = rename(source, 1, 14).expect("closure param is renameable");
        assert_eq!(target.name, "x");
        assert_eq!(target.references.len(), 2, "param + its body reference");

        // Cursor on the top-level `let x` (line 0, col 4).
        let top = rename(source, 0, 4).expect("top-level let is renameable");
        assert_eq!(top.references.len(), 2, "declaration + the `outer = x` read");
    }

    #[test]
    fn rejects_language_vocabulary() {
        let source = "title: Text, text: \"hi\"\n";
        // On the type name `Text` (line 0, col 7).
        let err = rename(source, 0, 7).expect_err("type names are not renameable");
        assert!(
            matches!(err, RenameRejection::NotRenameable { role } if role.contains("type")),
            "unexpected rejection: {err:?}"
        );
        // On the property name `text` (line 0, col 13).
        let err = rename(source, 0, 13).expect_err("property names are not renameable");
        assert!(matches!(err, RenameRejection::NotRenameable { .. }), "{err:?}");
    }

    #[test]
    fn rejects_non_identifiers() {
        let source = "title: Text, text: \"hi\"\n";
        // On whitespace.
        let err = rename(source, 0, 6).expect_err("whitespace is not a symbol");
        assert_eq!(err, RenameRejection::NotAnIdentifier);
    }

    #[test]
    fn reports_public_symbols() {
        let source = "pub let accent = rgb(1, 0, 0)\nbox = accent\n";
        let target = rename(source, 0, 8).expect("pub let is renameable");
        assert!(target.is_public, "pub binding is flagged as exported");
    }

    #[test]
    fn callable_names_are_not_renameable() {
        let source = "box: Rect, size: (10, 10)\n#0s\nfade_in(target: box, duration: 1s)\n";
        let err = rename(source, 2, 1).expect_err("callable names are not renameable");
        assert!(
            matches!(err, RenameRejection::NotRenameable { role } if role.contains("function")),
            "unexpected rejection: {err:?}"
        );
    }

    #[test]
    fn renames_scene_variable_from_bare_assignment_and_declaration() {
        let source = r#"let phase = 0
always {
    out = phase
}
#1s
phase += pi [2s]
"#;
        // From the `let` declaration: declaration + assignment LHS + `always` read.
        let from_decl = rename(source, 0, 4).expect("let binding is renameable");
        assert_eq!(from_decl.name, "phase");
        assert_eq!(
            from_decl.references.len(),
            3,
            "declaration, `phase += pi` target and the `always` read: {:?}",
            from_decl.references
        );

        // The same rename must work from the bare assignment target.
        let from_assign = rename(source, 5, 0).expect("bare assignment target is renameable");
        assert_eq!(from_assign.references, from_decl.references);
    }

    #[test]
    fn property_names_are_still_not_renameable() {
        let source = "box: Rect, size: (10, 10)\n#0s\nbox.size = (20, 20)\n";
        // On `size` inside the actor declaration (line 0, col 11).
        let err = rename(source, 0, 11).expect_err("property names are not renameable");
        assert!(matches!(err, RenameRejection::NotRenameable { .. }), "{err:?}");
        // On `size` in the dotted assignment target (line 2, col 4).
        let err = rename(source, 2, 4).expect_err("dotted property segments are not renameable");
        assert!(matches!(err, RenameRejection::NotRenameable { .. }), "{err:?}");
    }

    #[test]
    fn new_name_validation() {
        assert!(validate_new_name("card_title").is_ok());
        assert!(validate_new_name("fade_in").is_ok(), "snake_case names are legal");
        assert!(validate_new_name("fade-in").is_err(), "hyphens are no longer legal");
        assert!(validate_new_name("").is_err());
        assert!(validate_new_name("1abc").is_err(), "must not start with a digit");
        assert!(validate_new_name("a b").is_err(), "spaces are not allowed");
        assert!(validate_new_name("a.b").is_err(), "dots are not allowed");
        assert!(validate_new_name("_").is_err(), "lone underscore is the match wildcard");
        assert!(validate_new_name("_tmp").is_ok(), "leading underscore identifier is legal");
        assert!(
            validate_new_name("标题").is_err(),
            "non-ASCII identifiers are rejected by lexer"
        );
        assert!(validate_new_name("let").is_err(), "DSL keywords are not legal rename targets");
        assert!(
            validate_new_name("loop").is_err(),
            "reserved keywords are not legal rename targets"
        );
        assert!(
            validate_new_name("true").is_err(),
            "boolean literals are not legal rename targets"
        );
        assert!(
            validate_new_name("Null").is_err(),
            "null literal is case-insensitively reserved"
        );
    }

    #[test]
    fn renaming_local_variable_does_not_rewrite_matching_property_keys_or_members() {
        let source = "let color = #ff0000\nball: Circle, color: color\n#0s\nball.color = color\n";
        let target = rename(source, 0, 4).expect("let color is renameable");
        assert_eq!(target.name, "color");
        assert_eq!(
            target.references.len(),
            3,
            "only declaration and two value reads, not `color:` or `ball.color`: {:?}",
            target.references
        );
    }
}
