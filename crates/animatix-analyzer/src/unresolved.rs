//! Unresolved-reference detection: bare identifiers that bind to no
//! declaration, and imports that resolve to no file.
//!
//! A bare identifier read as a value (`accent = undefined_color`) that binds
//! to no lexical declaration is almost certainly a typo, and before this
//! check it was silently evaluated to a default at runtime. Import paths that
//! resolve to nothing were equally silent in the editor while the CLI build
//! failed. Both checks are deliberately conservative: names bound by imports
//! (merged into the symbol table), plot runtime parameters, and builtins
//! never flag.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use animatix_syntax::ast::Stmt;
use animatix_syntax::module::Namespace;
use animatix_syntax::occurrence::{Occurrence, OccurrenceKind};
use animatix_syntax::token::{Token, TokenKind};
use animatix_syntax::{builtins, easing};

use crate::diagnostics::{Diagnostic, DiagnosticSeverity};
use crate::positions::{LineStartsRef, token_index_at_start};
use crate::references::ScopeIndex;
use crate::symbol_table::SymbolTable;

/// Collect errors for imports that resolve to no file.
///
/// The check needs the document path (imports resolve relative to it) and
/// only fires on imports whose string span was recorded, so callers that
/// never call `merge_import_symbols`/position enrichment see no diagnostics
/// rather than wrong ones.
pub fn collect_unresolved_imports(symbols: &SymbolTable, path: Option<&Path>) -> Vec<Diagnostic> {
    let Some(path) = path else {
        return Vec::new();
    };
    let mut diagnostics = Vec::new();
    for import in &symbols.imports {
        let Some(span) = import.span else {
            continue;
        };
        let resolved = crate::Workspace::resolve_import_path(path, &import.path);
        if animatix_syntax::module::std_modules::is_std_virtual_path(&resolved) || resolved.exists()
        {
            continue;
        }
        diagnostics.push(Diagnostic {
            severity: DiagnosticSeverity::Error,
            line: span.start_line.saturating_sub(1),
            col: span.start_col.saturating_sub(1),
            end_line: span.end_line.saturating_sub(1),
            end_col: span.end_col.saturating_sub(1),
            message: format!(
                "Imported file '{}' not found (resolved to {})",
                import.path,
                resolved.display()
            ),
            code: Some(crate::diagnostics::AnalyzerDiagnosticCode::UnresolvedImport.into()),
            subject: Some(import.path.clone().into()),
        });
    }
    diagnostics
}

/// Collect warnings for `Variable`-kind references that bind to no
/// declaration in their lexical scope chain.
#[cfg(test)]
pub fn collect_unresolved_variables(
    stmts: &[Stmt],
    occurrences: &[Occurrence],
    symbols: &SymbolTable,
    tokens: &[Token],
    source: &str,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
) -> Vec<Diagnostic> {
    let line_starts = animatix_syntax::token::LineIndex::compute_line_starts(source);
    collect_unresolved_variables_with_line_starts(
        stmts,
        occurrences,
        symbols,
        tokens,
        LineStartsRef::new(source, &line_starts),
        imported_namespaces,
    )
}

/// Collect warnings for `Variable`-kind references using precomputed line starts.
pub(crate) fn collect_unresolved_variables_with_line_starts(
    stmts: &[Stmt],
    occurrences: &[Occurrence],
    symbols: &SymbolTable,
    tokens: &[Token],
    line_index: LineStartsRef<'_>,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
) -> Vec<Diagnostic> {
    if !occurrences.iter().any(|o| o.kind == OccurrenceKind::Variable && !o.declaration) {
        return Vec::new();
    }

    let plot_exempt = collect_plot_param_names(stmts);
    let assignment_targets = collect_assignment_target_names(stmts);
    let evolve_scopes = collect_evolve_scopes(stmts);
    let scopes = ScopeIndex::new(occurrences);
    let mut diagnostics = Vec::new();

    for occurrence in occurrences {
        if occurrence.kind != OccurrenceKind::Variable || occurrence.declaration {
            continue;
        }
        let name = occurrence.name.as_str();
        if STATIC_EXEMPT.contains(name) || symbols.has_type(name) || plot_exempt.contains(name) {
            continue;
        }
        let (start_line, start_col) = line_index.byte_to_line_col(occurrence.span.start);
        if evolve_scopes.is_bound(name, start_line + 1, start_col + 1) {
            continue;
        }
        // A declaration of this name in the occurrence's own scope chain
        // (let/for/closure/parameter, any kind) binds the reference.
        if scopes.resolve(occurrence).is_some() {
            continue;
        }
        let token_idx = token_index_at_start(tokens, occurrence.span.start);
        if let Some(index) = token_idx {
            if is_known_callable_namespace_qualifier(tokens, index, symbols) {
                continue;
            }
            if is_resolved_qualified_value(tokens, index, name, symbols, imported_namespaces) {
                continue;
            }
        }
        // Last resort: the name exists anywhere in this file or its merged
        // imports (actors, lets, components, scenes), or is bound by a bare
        // assignment target (`name = value` acts as a let). File-global, so
        // it can mask a same-named typo in an unrelated scope, but never
        // flags correct code.
        if symbols.labels.contains_key(name)
            || symbols.components.contains_key(name)
            || symbols.scenes.contains_key(name)
            || assignment_targets.contains(name)
        {
            continue;
        }
        // A bare identifier immediately after `name:` is a keyword-argument
        // value (`ease: ease_in_out`, `place: bottom`), and a bare identifier
        // immediately before `:` is a keyword-argument name (`[intensity:
        // 1.05]`) — modifier/enum vocabulary, not variable reads.
        if token_idx.is_some_and(|index| {
            is_keyword_argument_token(tokens, index, name)
                || crate::unresolved_enums::is_typed_enum_literal(
                    tokens,
                    index,
                    name,
                    symbols,
                    imported_namespaces,
                )
        }) {
            continue;
        }

        let (start_line, start_col, end_line, end_col) =
            line_index.byte_range_to_line_col(occurrence.span);
        diagnostics.push(Diagnostic {
            severity: DiagnosticSeverity::Warning,
            line: start_line,
            col: start_col,
            end_line,
            end_col,
            message: format!(
                "Unresolved name '{}' — no binding in scope; references like this evaluate to a \
                 default at runtime",
                occurrence.name
            ),
            code: Some(crate::diagnostics::AnalyzerDiagnosticCode::UnresolvedVariable.into()),
            subject: Some(occurrence.name.clone().into()),
        });
    }

    diagnostics
}

/// The document-independent half of the exemption set: standard callable
/// names, colors, time variables, easing curves, transition ids used bare in
/// modifier lists, and anchor/alignment enums.
///
/// Built once per process on purpose. This pass re-runs on every keystroke, and
/// the whole set is vocabulary the language declares — nothing in it can depend
/// on the file being edited, so building it per update allocated ~200 `String`s
/// to answer a constant question.
static STATIC_EXEMPT: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let mut exempt: HashSet<String> =
        builtins::COLOR_NAMES.iter().copied().map(String::from).collect();
    for callable in animatix_core::builtins::callable::callables() {
        if callable.namespace == "std" {
            exempt.insert(callable.name.clone());
        }
        exempt.insert(callable.qualified_name());
    }
    for ns in animatix_core::builtins::callable::BUILTIN_NAMESPACES {
        exempt.insert((*ns).to_string());
    }
    for name in animatix_core::builtins::constants::MathConst::ALL_NAMES {
        exempt.insert((*name).to_string());
    }
    for name in [
        "t",
        "self",
        "scene",
        // The scene dimensions, readable from `always` and reactive expressions.
        "scene_width",
        "scene_height",
        "w",
        "h",
        "theme",
        // The scene camera — a reserved assignment target, not a declared actor.
        "camera",
        "auto",
        "step",
        // Bare `yoyo` round-trip modifier (`[0.4s, yoyo]`) and scoped motion keywords (`[semantic]`, `[none]`).
        "yoyo",
        "semantic",
        "none",
        // Anchor / alignment enum values.
        "center",
        "top",
        "bottom",
        "left",
        "right",
        // Layout fill mode and blend-mode enum values.
        "fill",
        "normal",
        "difference",
        "multiply",
        "screen",
        "overlay",
    ] {
        exempt.insert(name.to_string());
    }
    // Canonical easing identifiers are snake_case, plus the P0 short aliases.
    for (key, _) in easing::EASING_REGISTRY {
        exempt.insert(key.to_string());
    }
    for alias in ["linear", "in", "out", "in_out"] {
        exempt.insert(alias.to_string());
    }
    // Transition ids used bare inside modifier lists (`[fade, 300ms]`).
    exempt.extend(animatix_syntax::transition_registry::all_ids().iter().map(|s| (*s).to_string()));
    exempt
});

/// Plot-family runtime parameters injected by `func` closures in *this* document.
fn collect_plot_param_names(stmts: &[Stmt]) -> HashSet<String> {
    let mut exempt = HashSet::new();
    collect_plot_params(stmts, &mut exempt);
    exempt
}

/// True when the occurrence's identifier sits in a keyword-argument position:
/// immediately preceded by `identifier:` (the value, `ease: ease_in_out`) or
/// immediately followed by `:` (the name, `[intensity: 1.05]`).
fn is_keyword_argument_token(tokens: &[Token], index: usize, occurrence_name: &str) -> bool {
    let preceded_by_name_colon = index >= 2
        && matches!(tokens[index - 1].kind, TokenKind::Colon)
        && (matches!(tokens[index - 2].kind, TokenKind::Ident(_))
            || (matches!(&tokens[index - 2].kind, TokenKind::Keyword(kw) if kw == "type")
                && animatix_syntax::work_inputs::WorkInputType::from_name(occurrence_name)
                    .is_some()));
    let followed_by_colon =
        tokens.get(index + 1).is_some_and(|next| matches!(next.kind, TokenKind::Colon));
    preceded_by_name_colon || followed_by_colon
}

/// A qualified imported value is represented by a variable occurrence for its
/// final segment (`palette::primary`). Resolve the whole path against imported
/// namespaces before treating that segment as an unbound bare variable.
fn is_resolved_qualified_value(
    tokens: &[Token],
    index: usize,
    occurrence_name: &str,
    symbols: &SymbolTable,
    imported_namespaces: Option<&HashMap<String, Namespace>>,
) -> bool {
    let mut start = index;
    while start >= 2
        && matches!(&tokens[start - 1].kind, TokenKind::ColonColon)
        && matches!(&tokens[start - 2].kind, TokenKind::Ident(_))
    {
        start -= 2;
    }
    if start == index {
        return false;
    }
    if index == start + 2 {
        if matches!(&tokens[start].kind, TokenKind::Ident(name) if name == "roles")
            && animatix_core::roles::Role::from_name(occurrence_name).is_some()
        {
            return true;
        }
        // `icons::<ident>` members are validated with closest-name suggestions by `motion_lints`
        // unless shadowed by an explicit `import "..." as icons`.
        if matches!(&tokens[start].kind, TokenKind::Ident(name) if name == "icons")
            && !imported_namespaces.is_some_and(|ns| ns.contains_key("icons"))
            && symbols.resolve_namespaced_label(&format!("icons::{occurrence_name}")).is_none()
        {
            return true;
        }
    }

    let path = tokens[start..=index]
        .iter()
        .filter_map(|token| match &token.kind {
            TokenKind::Ident(name) => Some(name.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("::");
    symbols.resolve_namespaced_label(&path).is_some()
        || imported_namespaces.is_some_and(|namespaces| namespace_exports_value(namespaces, &path))
}

/// A known callable namespace segment is not a variable read when it begins
/// an explicitly qualified path (`std::floor(...)`, `demo::throb(...)`). Keep
/// this tied to registered callable namespaces so unknown prefixes still
/// receive unresolved-name diagnostics.
fn is_known_callable_namespace_qualifier(
    tokens: &[Token],
    index: usize,
    symbols: &SymbolTable,
) -> bool {
    let mut start = index;
    while start >= 2
        && matches!(&tokens[start - 1].kind, TokenKind::ColonColon)
        && matches!(&tokens[start - 2].kind, TokenKind::Ident(_))
    {
        start -= 2;
    }

    let mut segment_index = start;
    let mut segments = Vec::new();
    let mut occurrence_segment = None;
    while let Some(Token {
        kind: TokenKind::Ident(name),
        ..
    }) = tokens.get(segment_index)
    {
        if segment_index == index {
            occurrence_segment = Some(segments.len());
        }
        segments.push(name.as_str());
        if !matches!(
            tokens.get(segment_index + 1).map(|token| &token.kind),
            Some(TokenKind::ColonColon)
        ) {
            break;
        }
        segment_index += 2;
    }

    let Some(occurrence_segment) = occurrence_segment else {
        return false;
    };
    if occurrence_segment + 1 >= segments.len() {
        return false;
    }
    if occurrence_segment == 0 && matches!(segments[0], "roles" | "icons") {
        return true;
    }
    let namespace = segments[..=occurrence_segment].join("::");
    let namespace_prefix = format!("{namespace}::");
    symbols.has_function_with_prefix(&namespace_prefix)
}

fn namespace_exports_value(namespaces: &HashMap<String, Namespace>, path: &str) -> bool {
    let mut parts = path.split("::");
    let Some(first) = parts.next() else {
        return false;
    };
    let Some(mut namespace) = namespaces.get(first) else {
        return false;
    };
    let Some(mut next) = parts.next() else {
        return false;
    };
    loop {
        if let Some(segment) = parts.next() {
            let Some(nested) = namespace.namespaces.get(next) else {
                return false;
            };
            namespace = nested;
            next = segment;
        } else {
            return namespace.exports.contains_key(next);
        }
    }
}

/// Walk all actor declarations, collecting plot runtime-parameter names.
fn collect_plot_params(stmts: &[Stmt], exempt: &mut HashSet<String>) {
    let collect_actor = |ty: &str,
                         positional_args: &[animatix_syntax::ast::PositionalArg],
                         props: &[animatix_syntax::ast::Property],
                         exempt: &mut HashSet<String>| {
        if positional_args.is_empty() {
            for param in animatix_syntax::semantic_diagnostics::plot_runtime_params(ty, props) {
                exempt.insert(param);
            }
        } else {
            let (resolved, _) = animatix_syntax::positional::resolve_actor_positional_args(
                ty,
                positional_args,
                props,
                None,
                "",
                None,
                animatix_syntax::diagnostics::DiagnosticPhase::Build,
            );
            for param in animatix_syntax::semantic_diagnostics::plot_runtime_params(ty, &resolved) {
                exempt.insert(param);
            }
        }
    };
    animatix_syntax::walk::walk_stmts(stmts, &mut |stmt| {
        if let Stmt::ActorDecl {
            ty,
            positional_args,
            props,
            children,
            ..
        } = stmt
        {
            collect_actor(ty, positional_args, props, exempt);
            animatix_syntax::walk::walk_inline_items(children, &mut |item| match item {
                animatix_syntax::ast::InlineItem::Anonymous {
                    ty,
                    positional_args,
                    props,
                    ..
                }
                | animatix_syntax::ast::InlineItem::Labeled {
                    ty,
                    positional_args,
                    props,
                    ..
                } => collect_actor(ty, positional_args, props, exempt),
                _ => {},
            });
        }
    });
}

/// Names bound by bare assignments (`name = value`): the DSL treats these as
/// local bindings, but the parser stores the binding name in `property` with
/// an empty target rather than as a declaration, so collect them here.
fn collect_assignment_target_names(stmts: &[Stmt]) -> HashSet<&str> {
    use animatix_syntax::visit::AstVisitor;

    struct AssignTargetCollector<'a, 'ast> {
        bound: &'a mut HashSet<&'ast str>,
    }
    impl<'ast> AstVisitor<'ast> for AssignTargetCollector<'_, 'ast> {
        fn visit_stmt(&mut self, stmt: &'ast Stmt) {
            if let Stmt::Assignment {
                target,
                property,
                op,
                ..
            } = stmt
                && target.is_empty()
                && *op == animatix_syntax::ast::AssignOp::Set
            {
                self.bound.insert(property.as_str());
            }
            animatix_syntax::visit::walk_stmt(self, stmt);
        }
    }

    let mut bound = HashSet::new();
    let mut collector = AssignTargetCollector { bound: &mut bound };
    for stmt in stmts {
        collector.visit_stmt(stmt);
    }
    bound
}

use animatix_core::builtins::EVOLVE_IMPLICIT_LOCALS;

struct EvolveBlockScope<'ast> {
    span: animatix_syntax::ast::Span,
    states: HashSet<&'ast str>,
}

struct EvolveScopeInfo<'ast> {
    blocks: Vec<EvolveBlockScope<'ast>>,
    scene_pub_states: Vec<(animatix_syntax::ast::Span, HashSet<&'ast str>)>,
    top_level_pub_states: HashSet<&'ast str>,
}

impl EvolveScopeInfo<'_> {
    fn is_bound(&self, name: &str, line_1: usize, col_1: usize) -> bool {
        if self.blocks.iter().any(|block| {
            span_contains_pos(block.span, line_1, col_1)
                && (EVOLVE_IMPLICIT_LOCALS.contains(&name) || block.states.contains(name))
        }) {
            return true;
        }
        if self.top_level_pub_states.contains(name) {
            return true;
        }
        self.scene_pub_states.iter().any(|(scene_span, names)| {
            span_contains_pos(*scene_span, line_1, col_1) && names.contains(name)
        })
    }
}

fn span_contains_pos(span: animatix_syntax::ast::Span, line_1: usize, col_1: usize) -> bool {
    (line_1, col_1) >= (span.start_line, span.start_col)
        && (line_1, col_1) <= (span.end_line, span.end_col)
}

/// Collect `evolve` block scopes (`dt`, `t`, `elapsed`, `prev`, and `state` /
/// `pub state` declarations) and `pub state` exports into their enclosing scene
/// or top-level scope.
fn collect_evolve_scopes(stmts: &[Stmt]) -> EvolveScopeInfo<'_> {
    use animatix_syntax::visit::AstVisitor;

    struct EvolveScopeCollector<'ast> {
        current_scene: Option<animatix_syntax::ast::Span>,
        info: EvolveScopeInfo<'ast>,
    }

    impl<'ast> AstVisitor<'ast> for EvolveScopeCollector<'ast> {
        fn visit_stmt(&mut self, stmt: &'ast Stmt) {
            match stmt {
                Stmt::Scene { body, span, .. } => {
                    let prev_scene = self.current_scene;
                    self.current_scene = *span;
                    for inner in body {
                        self.visit_stmt(inner);
                    }
                    self.current_scene = prev_scene;
                },
                Stmt::Evolve { body, span, .. } => {
                    let mut states = HashSet::new();
                    let mut pub_states = Vec::new();
                    for inner in body {
                        if let Stmt::StateDecl { is_pub, name, .. } = inner {
                            states.insert(name.as_str());
                            if *is_pub {
                                pub_states.push(name.as_str());
                            }
                        }
                    }
                    if !pub_states.is_empty() {
                        if let Some(scene_span) = self.current_scene {
                            if let Some((_, existing)) = self
                                .info
                                .scene_pub_states
                                .iter_mut()
                                .find(|(s, _)| *s == scene_span)
                            {
                                existing.extend(pub_states);
                            } else {
                                self.info
                                    .scene_pub_states
                                    .push((scene_span, pub_states.into_iter().collect()));
                            }
                        } else {
                            self.info.top_level_pub_states.extend(pub_states);
                        }
                    }
                    if let Some(evolve_span) = *span {
                        self.info.blocks.push(EvolveBlockScope {
                            span: evolve_span,
                            states,
                        });
                    }
                    animatix_syntax::visit::walk_stmt(self, stmt);
                },
                _ => animatix_syntax::visit::walk_stmt(self, stmt),
            }
        }
    }

    let mut collector = EvolveScopeCollector {
        current_scene: None,
        info: EvolveScopeInfo {
            blocks: Vec::new(),
            scene_pub_states: Vec::new(),
            top_level_pub_states: HashSet::new(),
        },
    };
    for stmt in stmts {
        collector.visit_stmt(stmt);
    }
    collector.info
}

#[cfg(test)]
mod tests {
    use super::collect_unresolved_variables;
    use crate::Analyzer;
    use crate::symbol_table::SymbolTable;

    fn unresolved(source: &str) -> Vec<String> {
        Analyzer::new(source)
            .diagnostics()
            .into_iter()
            .filter(|d| d.code.as_deref() == Some("unresolved-variable"))
            .map(|d| d.message)
            .collect()
    }

    #[test]
    fn undefined_ident_in_always_flagged() {
        let source = "always {\n  accent = undefined_color\n}\n";
        let diags = unresolved(source);
        assert_eq!(diags.len(), 1, "typo'd name must flag: {diags:?}");
        assert!(diags[0].contains("undefined_color"), "{diags:?}");
    }

    #[test]
    fn bound_and_builtin_names_do_not_flag() {
        let source = r#"let accent = rgb(1, 0, 0)
box: Rect, size: (10, 10)
#0s
fade_in(target: box, duration: 1s)
always {
  half = accent + t
  clamped = clamp(half, 0, 1)
  white_mix = lerp(0, 1, 0.5)
  named = RED
}
"#;
        assert!(
            unresolved(source).is_empty(),
            "bound/builtin names must not flag: {diags:?}",
            diags = unresolved(source)
        );
    }

    #[test]
    fn explicit_std_namespace_does_not_flag_as_an_unresolved_variable() {
        let source = "let rounded = std::floor(1.5)\n";
        let diagnostics = unresolved(source);
        assert!(diagnostics.is_empty(), "qualified standard callable flagged: {diagnostics:?}");
    }

    #[test]
    fn registered_extension_namespace_resolves_but_unknown_prefix_still_warns() {
        fn unresolved_with_function(source: &str, function: &str) -> Vec<String> {
            let parsed = animatix_syntax::parser::parse_source_complete(source);
            let statements = parsed.ast.expect("source parses");
            let mut symbols = SymbolTable::default();
            symbols.insert_function(function.to_string());
            collect_unresolved_variables(
                &statements,
                &parsed.occurrences,
                &symbols,
                &parsed.tokens,
                source,
                None,
            )
            .into_iter()
            .map(|diagnostic| diagnostic.message)
            .collect()
        }

        assert!(
            unresolved_with_function("let value = demo::scale(2)\n", "demo::scale").is_empty(),
            "a registered callable namespace is not an unresolved variable"
        );
        let unknown = unresolved_with_function("let value = ghost::scale(2)\n", "demo::scale");
        assert_eq!(unknown.len(), 1, "unknown namespace must stay visible: {unknown:?}");
        assert!(unknown[0].contains("ghost"), "{unknown:?}");
    }

    #[test]
    fn component_params_and_plot_runtime_params_do_not_flag() {
        let source = r#"pub component ColorCard(color: Color) {
  frame: Rect, color: color
}
curve: PlotCurve, func: (x) => sin(freq * x), freq: 2
"#;
        assert!(
            unresolved(source).is_empty(),
            "component params and plot runtime params must not flag"
        );
    }

    #[test]
    fn for_and_closure_bindings_do_not_flag() {
        let source = r#"for item in {1, 2, 3} {
  x = item
}
let mapper = (v) => v + 1
always {
  y = mapper(2)
}
"#;
        assert!(unresolved(source).is_empty(), "for/closure bindings must not flag");
    }

    #[test]
    fn compound_assignment_does_not_bind_an_undefined_name() {
        // The read in the second line must not be excused by the `+=` target:
        // only `name = value` introduces a binding.
        let source = "always {\n  ticker += 1\n  base = ticker\n}\n";
        let diagnostics = unresolved(source);
        assert_eq!(
            diagnostics.len(),
            1,
            "`name += ...` reads the name, so it must not suppress the diagnostic: {diagnostics:?}"
        );
        assert!(diagnostics[0].contains("ticker"), "{diagnostics:?}");
    }

    #[test]
    fn imported_pub_let_does_not_flag() {
        let dir = tempfile::tempdir().expect("create temp dir");

        let lib_path = dir.path().join("lib.amx");
        std::fs::write(&lib_path, "pub let primary = rgb(1, 0, 0)\n").expect("write lib");

        let main_path = dir.path().join("main.amx");
        let source = "import \"lib.amx\"\nbox: Rect, size: (10, 10), color: primary\n";
        std::fs::write(&main_path, source).expect("write main");
        let mut analyzer = crate::Analyzer::new_with_path(source, Some(main_path.clone()));
        analyzer.merge_import_symbols();
        let diags: Vec<_> = analyzer
            .diagnostics()
            .into_iter()
            .filter(|d| d.code.as_deref() == Some("unresolved-variable"))
            .collect();
        assert!(diags.is_empty(), "imported bindings must not flag: {diags:?}");
    }

    #[test]
    fn aliased_pub_let_values_resolve_by_qualified_path() {
        let dir = tempfile::tempdir().expect("create temp dir");

        let lib_path = dir.path().join("lib.amx");
        std::fs::write(&lib_path, "pub let primary = rgb(1, 0, 0)\n").expect("write lib");

        let main_path = dir.path().join("main.amx");
        let source = r#"import "lib.amx" as palette
valid: Rect, size: (10, 10), color: palette::primary
invalid: Rect, size: (10, 10), color: palette::missing
"#;
        std::fs::write(&main_path, source).expect("write main");
        let mut analyzer = crate::Analyzer::new_with_path(source, Some(main_path));
        analyzer.merge_import_symbols();
        let diags: Vec<_> = analyzer
            .diagnostics()
            .into_iter()
            .filter(|d| d.code.as_deref() == Some("unresolved-variable"))
            .collect();
        assert_eq!(diags.len(), 1, "only missing namespace exports should warn: {diags:?}");
        assert!(diags[0].message.contains("'missing'"), "{diags:?}");
    }

    #[test]
    fn missing_import_file_flags_unresolved_import() {
        let dir = tempfile::tempdir().expect("create temp dir");

        // Only main.amx exists; lib.amx was never written.
        let main_path = dir.path().join("main.amx");
        let source = "import \"lib.amx\"\nbox: Rect, size: (10, 10)\n";
        std::fs::write(&main_path, source).expect("write main");
        let mut analyzer = crate::Analyzer::new_with_path(source, Some(main_path));
        analyzer.merge_import_symbols();

        let import_diags: Vec<_> = analyzer
            .diagnostics()
            .into_iter()
            .filter(|d| d.code.as_deref() == Some("unresolved-import"))
            .collect();
        assert_eq!(import_diags.len(), 1, "missing import must error: {import_diags:?}");
        assert!(
            import_diags[0].message.contains("lib.amx"),
            "error names the missing file: {:?}",
            import_diags[0].message
        );
        // Line 0 (0-based), where the import string sits.
        assert_eq!(import_diags[0].line, 0);
    }

    #[test]
    fn existing_import_file_does_not_flag() {
        let dir = tempfile::tempdir().expect("create temp dir");

        std::fs::write(dir.path().join("lib.amx"), "pub let primary = rgb(1, 0, 0)\n")
            .expect("write lib");
        let main_path = dir.path().join("main.amx");
        let source = "import \"lib.amx\"\nbox: Rect, size: (10, 10)\n";
        std::fs::write(&main_path, source).expect("write main");
        let mut analyzer = crate::Analyzer::new_with_path(source, Some(main_path));
        analyzer.merge_import_symbols();

        let import_diags: Vec<_> = analyzer
            .diagnostics()
            .into_iter()
            .filter(|d| d.code.as_deref() == Some("unresolved-import"))
            .collect();
        assert!(import_diags.is_empty(), "existing import must not flag: {import_diags:?}");
    }

    #[test]
    fn unified_theme_tokens_do_not_flag_as_unresolved() {
        let source = r#"config { theme: "studio", appearance: dark, bg: theme.color.bg }
let pad = theme.shape.margin
let stroke_w = theme.shape.stroke
let beat = theme.motion.beat
box: Rect, size: (120, 80), color: theme.color.surface, stroke: theme.color.accent, corner_radius: theme.shape.radius
label: Text, text: "Hello", color: theme.color.ink
#0s
fade_in(target: box, duration: theme.motion.beat)
always {
  s = theme.motion.stagger + theme.shape.gap + theme.margin
}
"#;
        let diags = unresolved(source);
        assert!(diags.is_empty(), "unified theme tokens must not flag: {diags:?}");
    }

    #[test]
    fn builtin_std_imports_do_not_flag_as_unresolved() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let main_path = dir.path().join("main.amx");
        let source = r#"import "std/layout"
import "std/diagram"

frame: Frame, title: "Demo" {
  n: Node, label: "Step 1"
}
"#;
        std::fs::write(&main_path, source).expect("write main");
        let mut analyzer = crate::Analyzer::new_with_path(source, Some(main_path));
        analyzer.merge_import_symbols();
        let import_diags: Vec<_> = analyzer
            .diagnostics()
            .into_iter()
            .filter(|d| d.code.as_deref() == Some("unresolved-import"))
            .collect();
        assert!(import_diags.is_empty(), "std/* imports must not flag: {import_diags:?}");
    }

    #[test]
    fn evolve_builtins_and_state_declarations_do_not_flag() {
        let source = r#"dot: Circle, radius: 8
#0s
fade_in(target: dot, duration: 0.2s)
evolve [dt: 1/60, from: 0s, to: 2s] {
  state v = 0
  pub state x = 0
  let step_force = -9.8 * dt + elapsed * 0.1 + t * 0.01
  v += step_force
  x += v * dt + prev(x) * 0
}
evolve [dt: 1/60, from: 2s, to: 4s] {
  pub state y = 0
  y += x * dt
}
always {
  dot.at = (x, y)
}
"#;
        let diags = unresolved(source);
        assert!(diags.is_empty(), "evolve builtins and state bindings must not flag: {diags:?}");
    }

    #[test]
    fn evolve_builtins_and_private_state_still_flag_outside_evolve() {
        let source = r#"evolve [dt: 1/60, from: 0s, to: 1s] {
  state secret = 1
  pub state visible = 0
  visible += secret * dt
}
always {
  a = dt
  b = elapsed
  c = secret
  d = visible
}
"#;
        let diags = unresolved(source);
        assert_eq!(diags.len(), 3, "expected dt, elapsed, and private state to flag: {diags:?}");
        assert!(diags.iter().any(|m| m.contains("'dt'")), "{diags:?}");
        assert!(diags.iter().any(|m| m.contains("'elapsed'")), "{diags:?}");
        assert!(diags.iter().any(|m| m.contains("'secret'")), "{diags:?}");
        assert!(diags.iter().all(|m| !m.contains("'visible'")), "{diags:?}");
    }

    #[test]
    fn scene_scoped_pub_state_visible_to_always_and_later_evolve() {
        let source = r#"# physics
dot: Circle, radius: 6
evolve [dt: 1/60, from: 0s, to: 2s] {
  pub state pos = 0
  pos += dt
}
evolve [dt: 1/60, from: 2s, to: 4s] {
  pub state trail = 0
  trail += pos * dt
}
always {
  dot.at = (pos, trail)
}
"#;
        let diags = unresolved(source);
        assert!(
            diags.is_empty(),
            "scene-scoped pub state must be visible to always and later evolve blocks: {diags:?}"
        );
    }

    #[test]
    fn domain_namespaces_resolve_qualified_and_flag_unqualified_new_builtins() {
        let valid = r#"
let a = phys::damp(0, 10, 4, 0.016)
let b = stats::trapz({0, 1, 2}, {0, 2, 4})
let c = curve::bezier2(0, 5, 10, 0.5)
let d = remap(5, 0, 10, 0, 100)
"#;
        let analyzer = crate::Analyzer::new(valid);
        let full_diags: Vec<_> = analyzer
            .diagnostics()
            .into_iter()
            .filter(|d| d.code.as_deref() != Some("unused-label"))
            .collect();
        assert!(
            full_diags.is_empty(),
            "expected zero diagnostics for qualified domain calls, got: {full_diags:?}"
        );

        let invalid_call = r#"
let bad = damp(0, 10, 4, 0.016)
"#;
        let bad_analyzer = crate::Analyzer::new(invalid_call);
        let bad_diags = bad_analyzer.diagnostics();
        assert!(
            bad_diags.iter().any(|d| d.message.contains("damp")),
            "expected bare `damp(...)` to be flagged as unknown callable, got: {bad_diags:?}"
        );

        let invalid_ident = "let bad = damp
";
        let unres = unresolved(invalid_ident);
        assert!(
            unres.iter().any(|d| d.contains("damp")),
            "expected bare `damp` identifier to be flagged as unresolved, got: {unres:?}"
        );
    }

    #[test]
    fn math_constants_from_core_ssot_do_not_flag() {
        let source = r#"
let vals = {pi, PI, tau, TAU, two_pi, e, E, phi, PHI}
"#;
        let diags = unresolved(source);
        assert!(diags.is_empty(), "math constants must not flag as unresolved: {diags:?}");
    }

    #[test]
    fn roles_namespace_qualifier_does_not_flag_but_unknown_role_does() {
        let valid = r#"
pub component Caption(level: Str = roles::body) {
  label: Text, text: "hi"
}
"#;
        let diags = unresolved(valid);
        assert!(diags.is_empty(), "roles::body must not flag as unresolved: {diags:?}");

        let invalid = r#"
pub component Caption(level: Str = roles::bogus) {
  label: Text, text: "hi"
}
"#;
        let bad_diags = unresolved(invalid);
        assert!(
            bad_diags.iter().all(|d| !d.contains("'roles'")),
            "roles namespace qualifier should not flag: {bad_diags:?}"
        );
        assert!(
            bad_diags.iter().any(|d| d.contains("'bogus'")),
            "unknown role member should still flag: {bad_diags:?}"
        );
    }

    #[test]
    fn positional_and_nested_component_enum_literals_do_not_flag() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let main_path = dir.path().join("main.amx");
        let source = r#"import "std/fx"
import "std/fx" as fx

component ModeBadge(
  mode: Enum(alpha_mode, beta_mode) = alpha_mode,
  flag: Bool = true
) {
  if mode == alpha_mode {
    r: Rect((40, 20))
  } else {
    r: Rect((20, 40))
  }
}

fn pick_backdrop(flag: Bool, kind: Enum(dot_grid, cross_grid) = dot_grid) -> Num {
  return if flag { 1 } else { 0 }
}

#0s
bg1: Backdrop(dot_grid), opacity: 0.2
bg2: Backdrop(paper_grain, grain_amount: 0.03)
bg3: fx::Backdrop(cross_grid), opacity: 0.18
bg4: Backdrop, kind: if true { blueprint_grid } else { solid }
badge: ModeBadge(beta_mode)
let chosen = pick_backdrop(true, cross_grid)
"#;
        std::fs::write(&main_path, source).expect("write main");
        let mut analyzer = crate::Analyzer::new_with_path(source, Some(main_path));
        analyzer.merge_import_symbols();
        let diags: Vec<_> = analyzer
            .diagnostics()
            .into_iter()
            .filter(|d| d.code.as_deref() == Some("unresolved-variable"))
            .collect();
        assert!(
            diags.is_empty(),
            "typed enum literals in positional, aliased, default, and conditional positions must not flag: {diags:?}"
        );
    }

    #[test]
    fn config_work_inputs_bare_type_keywords_do_not_flag() {
        let source = r#"config {
  inputs: {
    headline(type: str, default: "Hello"),
    gain(type: num, default: 1.0, min: 0.0, max: 2.0),
    count(type: int, default: 4, min: 1, max: 10),
    flag(type: bool, default: true),
    tint(type: color, default: #38bdf8)
  }
}
#0s
  title: Text(headline)
"#;
        let diags = unresolved(source);
        assert!(diags.is_empty(), "WorkInputType bare keywords must not flag: {diags:?}");
    }
}
