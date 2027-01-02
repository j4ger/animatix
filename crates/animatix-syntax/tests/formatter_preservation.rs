//! Integration tests for source-preserving formatting: multiline declarations,
//! comment anchoring, nested `for`-in-container indentation, compound AST
//! lowering alignment, and corpus-wide invariants across `web/content/scenes/`.

use std::path::{Path, PathBuf};

use crate::common::{comment_texts, parse};
use animatix_syntax::ast::{Expr, InlineItem, IntegrateStmt, Property, Stmt};
use animatix_syntax::formatter::Formatter;
use animatix_syntax::visit::{AstFolder, walk_fold_expr, walk_fold_inline_item, walk_fold_stmt};

/// Scrub spans and AST-carried comments so two parsed ASTs can be compared for
/// structural equivalence across formatting passes.
fn scrub_integrate_stmts(body: &mut [IntegrateStmt]) {
    for stmt in body {
        match stmt {
            IntegrateStmt::LetDecl { span, .. } | IntegrateStmt::DerivAssign { span, .. } => {
                *span = None;
            },
            IntegrateStmt::Conditional {
                then_branch,
                else_branch,
                span,
                ..
            } => {
                *span = None;
                scrub_integrate_stmts(then_branch);
                if let Some(branch) = else_branch {
                    scrub_integrate_stmts(branch);
                }
            },
        }
    }
}

struct AstEquivalenceScrubber;

impl AstFolder for AstEquivalenceScrubber {
    fn fold_stmt(&mut self, mut stmt: Stmt) -> Stmt {
        match &mut stmt {
            Stmt::LetDecl { span, .. }
            | Stmt::TypeAlias { span, .. }
            | Stmt::PublicProp { span, .. }
            | Stmt::Import { span, .. }
            | Stmt::Return { span, .. }
            | Stmt::Sequence { span, .. }
            | Stmt::Stagger { span, .. }
            | Stmt::StateDecl { span, .. }
            | Stmt::Evolve { span, .. }
            | Stmt::PoseDecl { span, .. }
            | Stmt::OnEvent { span, .. }
            | Stmt::Always { span, .. }
            | Stmt::Conditional { span, .. }
            | Stmt::Match { span, .. }
            | Stmt::ForLoop { span, .. }
            | Stmt::FnDecl { span, .. }
            | Stmt::Block { span, .. }
            | Stmt::Expr { span, .. }
            | Stmt::Config { span, .. }
            | Stmt::Scene { span, .. }
            | Stmt::Play { span, .. }
            | Stmt::Comment(_, span)
            | Stmt::Step { span, .. }
            | Stmt::Keyframe { span, .. }
            | Stmt::RelativeKeyframe { span, .. }
            | Stmt::RelativeEndKeyframe { span, .. }
            | Stmt::ComponentDef(_, span) => *span = None,
            Stmt::Integrate {
                pairs, body, span, ..
            } => {
                *span = None;
                for pair in pairs {
                    pair.span = None;
                }
                scrub_integrate_stmts(body);
            },
            Stmt::ActorDecl {
                positional_args,
                span,
                ..
            } => {
                *span = None;
                for arg in positional_args {
                    arg.span = None;
                }
            },
            Stmt::Assignment {
                value_span, span, ..
            }
            | Stmt::ReactiveBinding {
                value_span, span, ..
            } => {
                *value_span = None;
                *span = None;
            },
        }
        walk_fold_stmt(self, stmt)
    }

    fn fold_inline_item(&mut self, mut item: InlineItem) -> InlineItem {
        match &mut item {
            InlineItem::Anonymous {
                positional_args, ..
            } => {
                for arg in positional_args {
                    arg.span = None;
                }
            },
            InlineItem::Labeled {
                positional_args,
                span,
                ..
            } => {
                *span = None;
                for arg in positional_args {
                    arg.span = None;
                }
            },
            InlineItem::Expr(_, span)
            | InlineItem::LetDecl { span, .. }
            | InlineItem::ForLoop { span, .. } => *span = None,
            InlineItem::SlotFill { .. }
            | InlineItem::ComponentBody(_)
            | InlineItem::SlotMarker { .. } => {},
        }
        walk_fold_inline_item(self, item)
    }

    fn fold_expr(&mut self, mut expr: Expr) -> Expr {
        if let Expr::Call(_, args) = &mut expr {
            for arg in args {
                arg.byte_span = None;
            }
        }
        walk_fold_expr(self, expr)
    }

    fn fold_property(&mut self, prop: Property) -> Property {
        Property {
            name: prop.name,
            value: self.fold_expr(prop.value),
            value_span: None,
            trailing_comment: None,
        }
    }
}

fn scrub_for_equivalence(stmts: &[Stmt]) -> Vec<Stmt> {
    AstEquivalenceScrubber.fold_stmts(stmts.to_vec())
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn assert_format_source_exact(source: &str, expected: &str) {
    let formatter = Formatter::default();
    let original = parse(source);
    let first = formatter.format_source(source, &original);
    assert_eq!(first, expected, "unexpected formatted output for:\n{source}");

    let reparsed = parse(&first);
    assert_eq!(
        scrub_for_equivalence(&original),
        scrub_for_equivalence(&reparsed),
        "AST changed after formatting:\n{first}"
    );
    assert_eq!(
        comment_texts(source),
        comment_texts(&first),
        "comments changed after formatting:\n{first}"
    );

    let second = formatter.format_source(&first, &reparsed);
    assert_eq!(first, second, "format_source is not idempotent:\n{first}");
}

#[test]
fn multiline_for_in_container_preserves_indentation_and_leading_comment() {
    let source = concat!(
        "// 0 starts with a ripple, 1 starts with a cascade. Both patterns play.
",
        "config { canvas: (640, 360), duration: 2 }
",
        "let columns = 4
",
        "let count = 8
",
        "let cell = (24, 24)
",
        "#0s
",
        "  field: Grid, cols: columns, gap: theme.gap, anchor: center {
",
        "    for mix, i in linspace(0, 1, count) {
",
        "      tile[i]: Rect(cell), corner_radius: theme.radius, opacity: 0,
",
        "        color: lerp_color_oklab(theme.color.accent, theme.color.info, mix)
",
        "    }
",
        "  }
",
    );
    let original = parse(source);
    let formatter = Formatter::default();
    let formatted = formatter.format_source(source, &original);

    assert!(
        formatted.starts_with(
            "// 0 starts with a ripple, 1 starts with a cascade. Both patterns play.\n"
        ),
        "leading comment drifted:\n{formatted}"
    );
    let expected_grid = concat!(
        "  field: Grid, cols: columns, gap: theme.gap, anchor: center {\n",
        "    for mix, i in linspace(0, 1, count) {\n",
        "      tile[i]: Rect(cell), corner_radius: theme.radius, opacity: 0,\n",
        "        color: lerp_color_oklab(theme.color.accent, theme.color.info, mix)\n",
        "    }\n",
        "  }\n",
    );
    assert!(
        formatted.contains(expected_grid),
        "nested for-in-container indentation drifted.\nExpected block:\n{expected_grid}\nActual:\n{formatted}"
    );

    let reparsed = parse(&formatted);
    assert_eq!(scrub_for_equivalence(&original), scrub_for_equivalence(&reparsed));
    assert_eq!(comment_texts(source), comment_texts(&formatted));
    assert_eq!(formatter.format_source(&formatted, &reparsed), formatted);
}

#[test]
fn nested_for_in_container_with_comments_and_empty_blocks() {
    let source = concat!(
        "#0s\n",
        "  // grid container\n",
        "  grid: Grid, cols: 4 {\n",
        "    // outer loop\n",
        "    for row in range(0, 2) {\n",
        "      // inner tile\n",
        "      tile[row]: Rect((20, 20)),\n",
        "        color: #183e3f  // hex fill\n",
        "      // end of row body\n",
        "    }\n",
        "    // end of grid\n",
        "  }\n",
        "  always {\n",
        "    // keep empty block comment aligned\n",
        "    // second line\n",
        "  }\n",
    );
    let expected = concat!(
        "#0s\n",
        "  // grid container\n",
        "  grid: Grid, cols: 4 {\n",
        "    // outer loop\n",
        "    for row in range(0, 2) {\n",
        "      // inner tile\n",
        "      tile[row]: Rect((20, 20)),\n",
        "        color: #183e3f  // hex fill\n",
        "      // end of row body\n",
        "    }\n",
        "    // end of grid\n",
        "  }\n",
        "  always {\n",
        "    // keep empty block comment aligned\n",
        "    // second line\n",
        "  }\n",
    );
    assert_format_source_exact(source, expected);
}

#[test]
fn unsplit_outer_call_wrapping_multiline_collection_does_not_double_indent() {
    let source = concat!(
        "#0s\n",
        "  backdrop: Rect((1280, 720)),\n",
        "    fill_gradient: linear(140, {\n",
        "      #050810,\n",
        "      #0b1222,\n",
        "      #050810\n",
        "    })\n",
        "  compact: Rect((10, 10)), color: red, opacity: 1\n",
    );
    let expected = concat!(
        "#0s\n",
        "  backdrop: Rect((1280, 720)),\n",
        "    fill_gradient: linear(140, {\n",
        "      #050810,\n",
        "      #0b1222,\n",
        "      #050810\n",
        "    })\n",
        "  compact: Rect((10, 10)), color: red, opacity: 1\n",
    );
    assert_format_source_exact(source, expected);
}

#[test]
fn compound_lowering_spans_preserve_multiline_breaks_and_comments() {
    let source = concat!(
        "let count = 4\n\n",
        "#0s\n",
        "  title: \"Hello\"  // text shorthand\n",
        "  caption: Text,\n",
        "    text: \"Count is {count}\",  // interpolated\n",
        "    color: #183e3f  // hex color\n",
        "  eq: $$x^2 + y^2$$  // math shorthand\n\n",
        "#1s\n",
        "  tile[0].opacity = 1 [0.5s, ease: in_out]  // static index and easing\n",
    );
    let expected = concat!(
        "let count = 4\n\n",
        "#0s\n",
        "  title: Text, text: \"Hello\"  // text shorthand\n",
        "  caption: Text,\n",
        "    text: format(\"Count is {}\", count),  // interpolated\n",
        "    color: #183e3f  // hex color\n",
        "  eq: Math, text: \"x^2 + y^2\"  // math shorthand\n\n",
        "#1s\n",
        "  tile__0.opacity = 1 [0.5s, ease: ease_in_out]  // static index and easing\n",
    );
    assert_format_source_exact(source, expected);
}

#[test]
fn web_scenes_corpus_preserves_parseability_idempotence_comments_and_ast() {
    let examples_root = workspace_root().join("examples");
    let mut scene_files = Vec::new();
    for subdir in ["showcase", "labs", "learn"] {
        let dir = examples_root.join(subdir);
        for entry in std::fs::read_dir(&dir).expect("read public examples subdir") {
            let path = entry.expect("dir entry").path();
            if path.is_file() && path.extension().is_some_and(|ext| ext == "amx") {
                scene_files.push(path);
            }
        }
    }
    scene_files.sort();
    assert!(!scene_files.is_empty(), "expected public examples/*.amx files");

    let formatter = Formatter::default();
    let mut failures = Vec::new();

    for path in scene_files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let source = std::fs::read_to_string(&path).expect(&name);
        let (orig_opt, orig_errs) = animatix_syntax::parser::parse_source(&source);
        let Some(orig_stmts) = orig_opt else {
            failures.push(format!("{name}: original failed to parse: {orig_errs:?}"));
            continue;
        };
        if !orig_errs.is_empty() {
            failures.push(format!("{name}: original had parse errors: {orig_errs:?}"));
            continue;
        }

        let first = formatter.format_source(&source, &orig_stmts);

        // 1. 100% comment preservation
        let before_comments = comment_texts(&source);
        let after_comments = comment_texts(&first);
        if before_comments != after_comments {
            failures.push(format!(
                "{name}: comments drifted ({} -> {})",
                before_comments.len(),
                after_comments.len()
            ));
            continue;
        }

        // 2. Parseability
        let (reparsed_opt, re_errs) = animatix_syntax::parser::parse_source(&first);
        let Some(reparsed_stmts) = reparsed_opt else {
            failures.push(format!(
                "{name}: formatted output failed to parse: {:?}",
                re_errs.iter().map(|e| &e.message).collect::<Vec<_>>()
            ));
            continue;
        };
        if !re_errs.is_empty() {
            failures.push(format!(
                "{name}: formatted output had parse errors: {:?}",
                re_errs.iter().map(|e| &e.message).collect::<Vec<_>>()
            ));
            continue;
        }

        // 3. Structural AST equivalence
        if scrub_for_equivalence(&orig_stmts) != scrub_for_equivalence(&reparsed_stmts) {
            failures.push(format!("{name}: AST changed after format_source"));
            continue;
        }

        // 4. Idempotence: format(format(src)) == format(src)
        let second = formatter.format_source(&first, &reparsed_stmts);
        if first != second {
            let diff = first
                .lines()
                .zip(second.lines())
                .enumerate()
                .find(|(_, (a, b))| a != b)
                .map(|(idx, (a, b))| format!("line {}: {:?} vs {:?}", idx + 1, a, b))
                .unwrap_or_else(|| "line count mismatch".to_string());
            failures.push(format!("{name}: not idempotent ({diff})"));
        }
    }

    assert!(
        failures.is_empty(),
        "{} scene(s) failed corpus invariants:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
