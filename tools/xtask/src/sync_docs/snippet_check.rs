//! Validates fenced ```` ```animatix ```` code blocks in `crates/animatix-mcp/spec/*.md`
//! using the parser and semantic diagnostics so embedded spec snippets stay valid.

use animatix_syntax::diagnostics::{DiagnosticCode, DiagnosticSeverity};
use animatix_syntax::parser::parse_source_complete;
use animatix_syntax::semantic_diagnostics::collect_semantic_diagnostics;
use animatix_syntax::symbol_table::SymbolTable;

/// One extracted fenced ```` ```animatix ```` code block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Snippet {
    pub(super) start_line: usize,
    pub(super) code: String,
    pub(super) skipped: bool,
}

/// Extract all fenced ```` ```animatix ```` blocks from Markdown content.
///
/// Blocks whose info string contains `ignore` or `fragment` are marked `skipped`.
pub(super) fn extract_animatix_snippets(markdown: &str) -> Vec<Snippet> {
    let mut snippets = Vec::new();
    let mut in_block = false;
    let mut skip_block = false;
    let mut start_line = 0;
    let mut body = Vec::new();

    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim_start();
        if !in_block {
            if let Some(rest) = trimmed.strip_prefix("```") {
                let info = rest.trim();
                let mut parts = info.split_whitespace();
                if parts.next() == Some("animatix") {
                    in_block = true;
                    skip_block = parts.any(|flag| flag == "ignore" || flag == "fragment");
                    start_line = idx + 1;
                    body.clear();
                }
            }
        } else if trimmed.starts_with("```") {
            snippets.push(Snippet {
                start_line,
                code: body.join("\n"),
                skipped: skip_block,
            });
            in_block = false;
            skip_block = false;
            body.clear();
        } else {
            body.push(line);
        }
    }

    snippets
}

fn is_blocking_diagnostic(
    severity: DiagnosticSeverity,
    code: DiagnosticCode,
    has_imports: bool,
) -> bool {
    if has_imports && code == DiagnosticCode::UnknownType {
        return false;
    }
    if code == DiagnosticCode::UnknownProperty {
        return true;
    }
    match severity {
        DiagnosticSeverity::Error => true,
        DiagnosticSeverity::Warning => !matches!(code, DiagnosticCode::UnusedLabel),
        DiagnosticSeverity::Info | DiagnosticSeverity::Hint => false,
    }
}

/// Validate a single Markdown document's non-skipped ```` ```animatix ```` blocks.
pub(super) fn validate_markdown_snippets(rel_path: &str, markdown: &str) -> Result<(), String> {
    let mut failures = Vec::new();

    for snippet in extract_animatix_snippets(markdown) {
        if snippet.skipped {
            continue;
        }
        let parsed = parse_source_complete(&snippet.code);
        if !parsed.errors.is_empty() || parsed.ast.is_none() {
            let details: Vec<String> = parsed.errors.iter().map(|e| format!("{e:?}")).collect();
            let detail = if details.is_empty() {
                "parser produced no AST".to_owned()
            } else {
                details.join("; ")
            };
            failures.push(format!("{rel_path}:L{}: parse error: {detail}", snippet.start_line));
            continue;
        }

        let stmts = parsed.ast.as_deref().unwrap_or(&[]);
        let has_imports = stmts
            .iter()
            .any(|stmt| matches!(stmt, animatix_syntax::ast::Stmt::Import { .. }));
        let symbols = SymbolTable::build(stmts);
        let diags = collect_semantic_diagnostics(stmts, &symbols, &parsed.tokens, &snippet.code);
        for diag in diags {
            if is_blocking_diagnostic(diag.severity, diag.code, has_imports) {
                failures.push(format!(
                    "{rel_path}:L{}: {:?} ({:?}): {}",
                    snippet.start_line, diag.severity, diag.code, diag.message
                ));
            }
        }
    }

    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!("Invalid ```animatix doc snippet(s):\n{}", failures.join("\n")))
    }
}

/// Validate all non-skipped ```` ```animatix ```` blocks across spec targets.
pub(super) fn validate_spec_targets(targets: &[super::SyncTarget]) -> Result<(), String> {
    let mut errors = Vec::new();
    for target in targets {
        if target.rel_path.starts_with("crates/animatix-mcp/spec/")
            && let Err(err) = validate_markdown_snippets(target.rel_path, &target.rendered)
        {
            errors.push(err);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_snippet_passes_and_fragments_are_skipped() {
        let md = r#"
Intro.
```animatix
config { canvas: (1280, 720), theme: "studio", appearance: dark }
#0s
title: Text("Hello"), at: (50%, 50%), font_size: 40, color: theme.color.ink
```
Fragment:
```animatix fragment
evolve [dt: 1/240] {
  state x = 0.0
}
```
Ignored:
```animatix ignore
this is not valid animatix {{{
```
"#;
        validate_markdown_snippets("test.md", md).expect("valid + skipped snippets should pass");
    }

    #[test]
    fn invalid_property_or_slot_fails_validation() {
        let bad_slot = r#"
```animatix
config { canvas: (1280, 720) }
#0s
m: Mask, at: (50%, 50%) {
  @bogus_slot {
    _: Circle(40)
  }
}
```
"#;
        let err = validate_markdown_snippets("bad_slot.md", bad_slot)
            .expect_err("unknown slot name must fail snippet check");
        assert!(err.contains("bad_slot.md:L"), "unexpected error: {err}");

        let bad_prop = r#"
```animatix
config { canvas: (1280, 720) }
#0s
r: Rect((100, 100)), definitely_not_a_real_prop: 123
```
"#;
        let err = validate_markdown_snippets("bad_prop.md", bad_prop)
            .expect_err("unknown property must fail snippet check");
        assert!(err.contains("bad_prop.md:L"), "unexpected error: {err}");
    }
}
