use super::*;
use crate::ast::{Expr, InlineItem, LoopPattern, MatchPattern, PlanBody, Stmt};

#[test]
fn indent_leaves_blank_lines_empty() {
    let input = "alpha\n\nbeta\n\ngamma";
    assert_eq!(indent(input, 2, 2), "    alpha\n\n    beta\n\n    gamma");
}

#[test]
fn format_inline_for_loop_uses_newline_separator_and_uniform_indent() {
    let item = InlineItem::ForLoop {
        var: LoopPattern::Single("i".into()),
        index_var: None,
        iterable: Expr::List(vec![Expr::Num(0.0), Expr::Num(1.0)]),
        span: None,
        body: vec![
            InlineItem::Labeled {
                label: "tile".into(),
                array_index: Some(Expr::Ident("i".into())),
                ty: "Rect".into(),
                positional_args: vec![],
                props: vec![],
                modifiers: vec![],
                children: vec![],
                span: None,
            },
            InlineItem::Anonymous {
                ty: "Circle".into(),
                positional_args: vec![],
                props: vec![],
                modifiers: vec![],
                children: vec![],
            },
        ],
    };
    let expected =
        concat!("    for i in {0, 1} {\n", "      tile[i]: Rect\n", "      Circle\n", "    }",);
    assert_eq!(format_inline_item(&item, 2, 2), expected);
}

#[test]
fn format_inline_slot_and_multiline_expr_indent_every_line() {
    let slot = InlineItem::SlotMarker { modifiers: vec![] };
    assert_eq!(format_inline_item(&slot, 2, 2), "    @slot");

    let chain = Expr::LetChain(
        vec![("a".into(), Expr::Num(1.0)), ("b".into(), Expr::Num(2.0))],
        Box::new(Expr::Ident("a".into())),
    );
    let item = InlineItem::Expr(chain, None);
    let expected =
        concat!("    {\n", "      let a = 1\n", "      let b = 2\n", "      a\n", "    }");
    assert_eq!(format_inline_item(&item, 2, 2), expected);
}

#[test]
fn format_match_indents_arm_headers_and_bodies() {
    let stmt = Stmt::Match {
        scrutinee: Expr::Ident("mode".into()),
        arms: vec![
            (
                MatchPattern::Num(0.0),
                vec![Stmt::Return {
                    value: Some(Expr::Num(1.0)),
                    span: None,
                }],
            ),
            (
                MatchPattern::Wildcard,
                vec![Stmt::Return {
                    value: Some(Expr::Num(0.0)),
                    span: None,
                }],
            ),
        ],
        span: None,
    };
    let expected = concat!(
        "match mode {\n",
        "  0 => {\n",
        "    return 1\n",
        "  },\n",
        "  _ => {\n",
        "    return 0\n",
        "  }\n",
        "}",
    );
    assert_eq!(format_stmt_raw(&stmt, 0, 2), expected);
}

#[test]
fn multi_stmt_plan_and_let_chain_exprs_align_closing_brace_to_parent() {
    let call_a = Stmt::Expr {
        expr: Expr::call("fade_in", vec![Expr::Ident("a".into())]),
        modifiers: vec![],
        span: None,
    };
    let call_b = Stmt::Expr {
        expr: Expr::call("fade_out", vec![Expr::Ident("a".into())]),
        modifiers: vec![],
        span: None,
    };

    let timeline_stmt = Stmt::Expr {
        expr: Expr::Timeline(PlanBody::new(vec![call_a.clone(), call_b.clone()])),
        modifiers: vec![],
        span: None,
    };
    assert_eq!(
        format_stmts_raw(&[timeline_stmt], 1, 2),
        "  #{\n    fade_in(a)\n    fade_out(a)\n  }"
    );

    let seq_stmt = Stmt::Expr {
        expr: Expr::Sequence(PlanBody::new(vec![call_a.clone(), call_b.clone()])),
        modifiers: vec![],
        span: None,
    };
    assert_eq!(
        format_stmts_raw(&[seq_stmt], 1, 2),
        "  sequence {\n    fade_in(a)\n    fade_out(a)\n  }"
    );

    let stagger_stmt = Stmt::Expr {
        expr: Expr::Stagger {
            modifiers: vec![],
            plan: PlanBody::new(vec![call_a, call_b]),
        },
        modifiers: vec![],
        span: None,
    };
    assert_eq!(
        format_stmts_raw(&[stagger_stmt], 1, 2),
        "  stagger {\n    fade_in(a)\n    fade_out(a)\n  }"
    );

    let let_chain_stmt = Stmt::LetDecl {
        is_pub: false,
        name: "f".into(),
        value: Expr::Closure(
            vec!["x".into()],
            Box::new(Expr::LetChain(
                vec![("y".into(), Expr::Ident("x".into()))],
                Box::new(Expr::Ident("y".into())),
            )),
        ),
        span: None,
    };
    assert_eq!(
        format_stmts_raw(&[let_chain_stmt], 1, 2),
        "  let f = (x) => {\n    let y = x\n    y\n  }"
    );
}

#[test]
fn format_color_uses_short_hex_when_opaque_and_rgba_when_translucent() {
    assert_eq!(format_expr(&Expr::Color([0xff, 0xf1, 0xd6, 0xff])), "#fff1d6");
    assert_eq!(format_expr(&Expr::Color([0x00, 0xa1, 0xff, 0x80])), "#00a1ff80");
}
