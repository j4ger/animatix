//! Identifier occurrences derived from the parser and lossless token stream.
//!
//! The parser records `(byte_span, name, kind, scope)` entries as it consumes
//! identifiers; GUI and LSP convert those entries into semantic-token roles.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use crate::ast::ByteSpan;

/// The syntactic role of an identifier occurrence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OccurrenceKind {
    /// Actor or variable label.
    Label,
    /// Type name.
    Type,
    /// Property name.
    Property,
    /// Component or action parameter name.
    Parameter,
    /// Function or method name.
    Function,
    /// Scene name.
    Scene,
    /// Component definition name.
    Component,
    /// Type alias name.
    TypeAlias,
    /// Import alias.
    ImportAlias,
    /// Match wildcard `_`.
    Wildcard,
    /// Named modifier key.
    Modifier,
    /// Built-in easing or transition in its grammar position.
    EnumMember,
    /// Any other identifier reference.
    Variable,
}

/// A single identifier occurrence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    /// Byte range of the identifier.
    pub span: ByteSpan,
    /// Source text of the identifier.
    pub name: String,
    /// Syntactic role.
    pub kind: OccurrenceKind,
    /// Lexical scope identifier, populated by the parser while recording.
    pub scope_id: Option<u32>,
    /// Parent scope of `scope_id`, used to resolve shadowed bindings.
    pub parent_scope_id: Option<u32>,
    /// Whether the identifier is a declaration rather than a reference.
    pub declaration: bool,
}

impl OccurrenceKind {
    /// Higher-ranked roles win when one token has multiple interpretations.
    pub fn specificity(self) -> u8 {
        match self {
            Self::Modifier | Self::EnumMember => 101,
            Self::Label => 100,
            Self::Type => 96,
            Self::Function => 94,
            Self::Parameter => 92,
            Self::Variable => 90,
            Self::Property => 70,
            Self::Scene => 65,
            Self::Component => 55,
            Self::TypeAlias => 50,
            Self::ImportAlias => 45,
            Self::Wildcard => 40,
        }
    }

    /// Convert an occurrence into one of the shared semantic-token roles.
    ///
    /// This intentionally reuses the existing GUI/LSP role vocabulary so both
    /// consumers can stay on a small conversion layer.
    pub fn token_role(self) -> &'static str {
        match self {
            OccurrenceKind::Label | OccurrenceKind::Scene => "label",
            OccurrenceKind::Type | OccurrenceKind::Component | OccurrenceKind::TypeAlias => "type",
            OccurrenceKind::Property => "property",
            OccurrenceKind::Parameter => "parameter",
            OccurrenceKind::Function => "function",
            OccurrenceKind::ImportAlias => "importalias",
            OccurrenceKind::Wildcard => "wildcard",
            OccurrenceKind::Modifier => "modifier",
            OccurrenceKind::EnumMember => "enumMember",
            OccurrenceKind::Variable => "variable",
        }
    }
}

#[derive(Clone, Copy)]
struct ScopeFrame {
    id: u32,
    parent: Option<u32>,
    is_export_boundary: bool,
}

struct ParserState {
    occurrences: Vec<Occurrence>,
    headers: Vec<crate::highlight::Header>,
    scope_stack: Vec<ScopeFrame>,
    next_scope: u32,
}

thread_local! {
    static PARSER_STATE: RefCell<Vec<ParserState>> = const { RefCell::new(Vec::new()) };
    static RECORDING: Cell<bool> = const { Cell::new(false) };
}

#[inline]
pub(crate) fn is_recording() -> bool {
    RECORDING.with(Cell::get)
}

struct RecordingGuard {
    prev_recording: bool,
    active: bool,
}

impl Drop for RecordingGuard {
    fn drop(&mut self) {
        if self.active {
            RECORDING.with(|flag| flag.set(self.prev_recording));
            PARSER_STATE.with(|stack| {
                let _ = stack.borrow_mut().pop();
            });
        }
    }
}

/// Run `f` while recording parser-side occurrences.
pub(crate) fn with_occurrences<T>(
    f: impl FnOnce() -> T,
) -> (T, Vec<Occurrence>, Vec<crate::highlight::Header>) {
    let prev_recording = RECORDING.with(|flag| flag.replace(true));
    PARSER_STATE.with(|stack| {
        stack.borrow_mut().push(ParserState {
            occurrences: Vec::new(),
            headers: Vec::new(),
            scope_stack: vec![ScopeFrame {
                id: 1,
                parent: None,
                is_export_boundary: false,
            }],
            next_scope: 2,
        });
    });
    let mut guard = RecordingGuard {
        prev_recording,
        active: true,
    };
    let result = f();
    guard.active = false;
    RECORDING.with(|flag| flag.set(prev_recording));
    let (mut occurrences, mut headers) = PARSER_STATE.with(|stack| {
        let state = stack.borrow_mut().pop().expect("active parser state");
        (state.occurrences, state.headers)
    });
    headers.sort_by_key(|h| (h.span.start, h.span.end));
    headers.dedup();

    // Parser alternatives can record the same token more than once. Keep one
    // occurrence per byte range, preferring declaration and more specific
    // roles, then restore source order for span lookups.
    occurrences.sort_by_key(|o| (o.span.start, o.span.end));
    let mut index_by_span: HashMap<(usize, usize), usize> = HashMap::new();
    let mut unique = Vec::with_capacity(occurrences.len());
    for occurrence in occurrences {
        let key = (occurrence.span.start, occurrence.span.end);
        match index_by_span.get(&key).copied() {
            Some(idx) if !is_better_occurrence(&occurrence, &unique[idx]) => {},
            Some(idx) => unique[idx] = occurrence,
            None => {
                index_by_span.insert(key, unique.len());
                unique.push(occurrence);
            },
        }
    }
    (result, unique, headers)
}

pub(crate) fn record_header(span: ByteSpan, kind: crate::highlight::HeaderKind) {
    if !is_recording() {
        return;
    }
    PARSER_STATE.with(|stack| {
        if let Some(state) = stack.borrow_mut().last_mut() {
            state.headers.push(crate::highlight::Header { span, kind });
        }
    });
}

fn is_builtin_enum_ident(prop_name: &str, ident: &str) -> bool {
    let actor_match = animatix_core::property::descriptor(prop_name).is_some_and(|desc| {
        if let Some(variants) = desc.authored_type.enum_variants() {
            variants.contains(&ident)
        } else if matches!(desc.authored_type, animatix_core::property::AuthoredTypeHint::Role) {
            animatix_core::roles::Role::from_name(ident).is_some()
        } else {
            false
        }
    });
    actor_match
        || crate::schema::effect_specs().iter().any(|spec| {
            spec.params.iter().any(|param| {
                param.name.as_ref() == prop_name
                    && param.enum_variants.is_some_and(|variants| variants.contains(&ident))
            })
        })
}

/// Returns true when `value` contains bare identifier leaf(s) matching a declared
/// `AuthoredTypeHint::Enum`, `AuthoredTypeHint::Role`, or effect enum choice on `prop_name`.
pub(crate) fn is_builtin_enum_property_value(prop_name: &str, value: &crate::ast::Expr) -> bool {
    use crate::ast::Expr;
    match value {
        Expr::Ident(ident) => is_builtin_enum_ident(prop_name, ident),
        Expr::Conditional(_, then_expr, else_expr) => {
            is_builtin_enum_property_value(prop_name, then_expr)
                || is_builtin_enum_property_value(prop_name, else_expr)
        },
        Expr::LetChain(_, tail) => is_builtin_enum_property_value(prop_name, tail),
        Expr::Match(_, arms) => {
            arms.iter().any(|(_, arm)| is_builtin_enum_property_value(prop_name, arm))
        },
        _ => false,
    }
}

pub(crate) fn mark_enum_value(value: &crate::ast::Expr, span: ByteSpan) {
    if !is_recording() {
        return;
    }
    use crate::ast::Expr;
    let name = match value {
        Expr::Ident(name) => name,
        Expr::Call(callee, _) => match callee.as_ref() {
            Expr::Ident(name) => name,
            _ => return,
        },
        Expr::Conditional(_, then_expr, else_expr) => {
            mark_enum_value(then_expr, span);
            mark_enum_value(else_expr, span);
            return;
        },
        Expr::LetChain(_, tail) => {
            mark_enum_value(tail, span);
            return;
        },
        Expr::Match(_, arms) => {
            for (_, arm) in arms {
                mark_enum_value(arm, span);
            }
            return;
        },
        _ => return,
    };
    PARSER_STATE.with(|stack| {
        if let Some(state) = stack.borrow_mut().last_mut() {
            // The name may be parenthesized. Use the first recorded occurrence
            // inside this value, retaining its exact token span.
            if let Some(item) = state
                .occurrences
                .iter_mut()
                .rev()
                .take_while(|item| item.span.start >= span.start)
                .filter(|item| item.name == *name && item.span.end <= span.end)
                .min_by_key(|item| item.span.start)
            {
                item.kind = OccurrenceKind::EnumMember;
            } else if matches!(value, Expr::Ident(_)) {
                // Keyword-spelled enum values (e.g. `in`) have no prior
                // identifier occurrence; record one so highlighting overrides
                // the keyword role.
                let (scope_id, parent_scope_id) = state
                    .scope_stack
                    .last()
                    .map(|frame| (Some(frame.id), frame.parent))
                    .unwrap_or((None, None));
                state.occurrences.push(Occurrence {
                    span,
                    name: name.clone(),
                    kind: OccurrenceKind::EnumMember,
                    scope_id,
                    parent_scope_id,
                    declaration: false,
                });
            }
        }
    });
}

/// Enter a new lexical scope while parsing.
pub(crate) fn push_scope() {
    push_scope_with(false);
}

/// Enter a lexical scope that acts as an export boundary (e.g. `evolve`),
/// so declarations recorded with [`record_exported_declaration`] bind in the
/// enclosing scope while private declarations stay local.
pub(crate) fn push_export_boundary_scope() {
    push_scope_with(true);
}

fn push_scope_with(is_export_boundary: bool) {
    if !is_recording() {
        return;
    }
    PARSER_STATE.with(|stack| {
        let mut stack = stack.borrow_mut();
        let Some(state) = stack.last_mut() else {
            return;
        };
        let id = state.next_scope;
        state.next_scope += 1;
        let parent = state.scope_stack.last().map(|frame| frame.id);
        state.scope_stack.push(ScopeFrame {
            id,
            parent,
            is_export_boundary,
        });
    });
}

/// Leave the current lexical scope after its parser body succeeds.
pub(crate) fn pop_scope() {
    if !is_recording() {
        return;
    }
    PARSER_STATE.with(|stack| {
        let mut stack = stack.borrow_mut();
        let Some(state) = stack.last_mut() else {
            return;
        };
        if state.scope_stack.len() > 1 {
            state.scope_stack.pop();
        }
    });
}

/// Record a parser-side identifier reference occurrence.
pub(crate) fn record(kind: OccurrenceKind, name: String, span: ByteSpan) {
    record_with(kind, name, span, false, false);
}

/// Record a parser-side identifier declaration occurrence.
pub(crate) fn record_declaration(kind: OccurrenceKind, name: String, span: ByteSpan) {
    record_with(kind, name, span, true, false);
}

/// Record a declaration exported across the nearest export-boundary scope
/// (such as `pub state` inside an `evolve` block) into its enclosing scope.
pub(crate) fn record_exported_declaration(kind: OccurrenceKind, name: String, span: ByteSpan) {
    record_with(kind, name, span, true, true);
}

/// Reclassify the callee token immediately preceding an opening call paren.
/// Its original occurrence was emitted while parsing the access chain; using
/// the token occurrence keeps whitespace and chained field spans exact.
pub(crate) fn mark_call_callee(name: &str, expr_start: usize, call_start: usize) {
    if !is_recording() {
        return;
    }
    PARSER_STATE.with(|stack| {
        let mut stack = stack.borrow_mut();
        let Some(state) = stack.last_mut() else {
            return;
        };
        let mut best: Option<(usize, usize)> = None;
        for (index, occurrence) in state.occurrences.iter().enumerate().rev() {
            if occurrence.span.end < expr_start {
                break;
            }
            if occurrence.name == name
                && !occurrence.declaration
                && occurrence.span.end <= call_start
                && best.is_none_or(|(_, best_end)| occurrence.span.end > best_end)
            {
                best = Some((index, occurrence.span.end));
            }
        }
        if let Some((index, _)) = best {
            state.occurrences[index].kind = OccurrenceKind::Function;
        }
    });
}

fn is_better_occurrence(new: &Occurrence, old: &Occurrence) -> bool {
    if new.declaration != old.declaration {
        return new.declaration;
    }
    new.kind.specificity() > old.kind.specificity()
}

fn record_with(
    kind: OccurrenceKind,
    name: String,
    span: ByteSpan,
    declaration: bool,
    exported: bool,
) {
    if !is_recording() {
        return;
    }
    PARSER_STATE.with(|stack| {
        let mut stack = stack.borrow_mut();
        let Some(state) = stack.last_mut() else {
            return;
        };
        let target_frame = if exported
            && state.scope_stack.len() >= 2
            && state.scope_stack.last().is_some_and(|frame| frame.is_export_boundary)
        {
            state.scope_stack.get(state.scope_stack.len() - 2)
        } else {
            state.scope_stack.last()
        };
        let (scope_id, parent_scope_id) =
            target_frame.map(|frame| (Some(frame.id), frame.parent)).unwrap_or((None, None));
        state.occurrences.push(Occurrence {
            span,
            name,
            kind,
            scope_id,
            parent_scope_id,
            declaration,
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_records_declaration_occurrences() {
        let (ast, _errors, occurrences) = crate::parser::parse_source_with_occurrences(
            "title: Text, size: (100, 100)\nlet x = 1\n",
        );
        assert!(ast.is_some());
        let kinds: Vec<(String, OccurrenceKind)> =
            occurrences.iter().map(|o| (o.name.clone(), o.kind)).collect();
        assert!(kinds.iter().any(|(n, k)| n == "title" && *k == OccurrenceKind::Label));
        assert!(kinds.iter().any(|(n, k)| n == "Text" && *k == OccurrenceKind::Type));
        assert!(kinds.iter().any(|(n, k)| n == "x" && *k == OccurrenceKind::Variable));
    }

    #[test]
    fn parser_records_expression_target_and_closure_occurrences() {
        let source = r#"
let f = (x) => x
let result = mix(a, b)
let mapped = graph.map(mx, my)
let widget = Widget { size: (10, 20) }
always {
    ball.color = color
    ball.visible := flag
}
"#;
        let (ast, errors, occurrences) = crate::parser::parse_source_with_occurrences(source);
        assert!(ast.is_some(), "expected source to parse");
        assert!(errors.is_empty(), "unexpected parse errors: {errors:?}");

        let kind = |name: &str, k: OccurrenceKind| {
            occurrences.iter().any(|o| o.name == name && o.kind == k)
        };
        assert!(kind("x", OccurrenceKind::Parameter), "closure parameter should be recorded");
        assert!(kind("mix", OccurrenceKind::Function), "call name should be a function");
        assert!(kind("graph", OccurrenceKind::Variable), "method receiver should be a variable");
        assert!(kind("map", OccurrenceKind::Function), "method name should be a function");
        assert!(kind("Widget", OccurrenceKind::Type), "constructor should be a type");
        assert!(
            kind("size", OccurrenceKind::Property),
            "constructor property should be recorded"
        );
        assert!(kind("ball", OccurrenceKind::Label), "assignment target should be a label");
        assert!(
            kind("color", OccurrenceKind::Property),
            "assignment property should be recorded"
        );
        assert!(
            kind("visible", OccurrenceKind::Property),
            "reactive property should be recorded"
        );
        assert!(
            kind("flag", OccurrenceKind::Variable),
            "reactive value identifier should be recorded"
        );

        let closure_param = occurrences
            .iter()
            .find(|o| o.name == "x" && o.kind == OccurrenceKind::Parameter)
            .expect("closure parameter");
        let closure_body_ref = occurrences
            .iter()
            .find(|o| o.name == "x" && o.kind == OccurrenceKind::Variable)
            .expect("closure body reference");
        assert_eq!(closure_param.scope_id, closure_body_ref.scope_id);
        assert!(closure_param.declaration);
        assert!(!closure_body_ref.declaration);
    }

    #[test]
    fn parser_assigns_distinct_scopes_to_shadowed_block_variables() {
        let source =
            "let value = 1\nalways {\n    let value = 2\n    result = value\n}\nother = value\n";
        let (ast, errors, occurrences) = crate::parser::parse_source_with_occurrences(source);
        assert!(ast.is_some(), "expected source to parse");
        assert!(errors.is_empty(), "unexpected parse errors: {errors:?}");

        let always_at = source.find("always").unwrap();
        let inner_decl = occurrences
            .iter()
            .find(|o| o.name == "value" && o.declaration && o.span.start > always_at)
            .expect("inner declaration");
        let inner_ref = occurrences
            .iter()
            .find(|o| o.name == "value" && !o.declaration && o.span.start > always_at)
            .expect("inner reference");
        let outer_decl = occurrences
            .iter()
            .find(|o| o.name == "value" && o.declaration && o.span.start < always_at)
            .expect("outer declaration");
        let block_end = source.find('}').unwrap();
        let outer_ref = occurrences
            .iter()
            .find(|o| o.name == "value" && !o.declaration && o.span.start > block_end)
            .expect("outer reference");

        assert_eq!(inner_decl.scope_id, inner_ref.scope_id);
        assert_eq!(outer_decl.scope_id, outer_ref.scope_id);
        assert_ne!(inner_decl.scope_id, outer_decl.scope_id);
        assert!(inner_decl.scope_id.is_some());
        assert!(outer_decl.scope_id.is_some());
    }

    #[test]
    fn with_occurrences_restores_recording_state_on_panic() {
        assert!(!is_recording());
        let stack_len_before = PARSER_STATE.with(|s| s.borrow().len());
        let res = std::panic::catch_unwind(|| {
            with_occurrences(|| -> () {
                assert!(is_recording());
                panic!("boom inside with_occurrences");
            })
        });
        assert!(res.is_err());
        assert!(!is_recording(), "RECORDING must be restored after panic");
        let stack_len_after = PARSER_STATE.with(|s| s.borrow().len());
        assert_eq!(stack_len_after, stack_len_before, "PARSER_STATE must be popped after panic");
    }
}
