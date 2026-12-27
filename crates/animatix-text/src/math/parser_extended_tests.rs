use super::*;

#[test]
fn rejects_invalid_terms_delimiters_colors_and_arities() {
    expect_compile_err("@{x}", "must not be empty");
    expect_compile_err("@", "must not be empty");
    expect_compile_err("@foo + 1", "expected '{'");
    expect_compile_err("@outer{x + @inner{y}}", "nested Math term '@inner'");
    expect_compile_err("@outer{frac(@inner{x}, 2)}", "nested Math term '@inner'");
    expect_compile_err("@dup{x} + @dup{y}", "duplicate Math term name 'dup'");
    expect_compile_err("@open{x", "unclosed Math term '@open'");
    let valid_terms = parse_asciimath("@term_1{x} + @term-2{y} + @empty{}").unwrap();
    assert!(matches!(valid_terms, MathNode::Row(ref items) if items.len() == 5));

    expect_compile_err("{a", "unclosed '{'");
    expect_compile_err("(a + b", "unclosed '('");
    expect_compile_err("[a", "unclosed '['");
    expect_compile_err("{: a", "unclosed '{:'");
    expect_compile_err("(: a", "unclosed '(:'");
    expect_compile_err("\"unclosed", "unclosed string");
    expect_compile_err("text(unclosed", "unclosed 'text(...)'");
    expect_compile_err("color(notacolor, x)", "invalid color");
    expect_compile_err("color(#1234, x)", "invalid color");
    expect_compile_err("color(red)", "expected expression");
    expect_compile_err("color", "expected '('");
    expect_compile_err("frac(", "unclosed '('");
    expect_compile_err("frac(1, )", "empty argument");
    expect_compile_err("frac(, 2)", "empty argument");
    expect_compile_err("mat()", "cannot be empty");
    expect_compile_err("mat(1, 2; 3)", "same number of columns");
    expect_compile_err("a /", "expected denominator");
    expect_compile_err("/ b", "expected numerator");
    expect_compile_err("x^", "expected subscript/superscript");
    expect_compile_err("hat", "expected argument");
    expect_compile_err("text x", "expected '(' after 'text'");
}

#[test]
fn rejects_latex_commands_with_asciimath_replacements() {
    for (input, replacement) in [
        (r"\frac{a}{b}", "frac(a, b)"),
        (r"\lim_{h \to 0}", "lim_(x->0)"),
        (r"x \to 0", "->"),
        (r"\sqrt{x}", "sqrt(x)"),
        (r"\alpha + \beta", "{alpha}"),
        (r"\text{hi}", "text(...)"),
        (r"\mathbf{x}", "bf(...)"),
        (r"\left(x\right)", r"omit '\left'"),
    ] {
        let message = compile_error_message(input);
        assert!(message.contains("AsciiMath"), "missing AsciiMath guidance: {message}");
        assert!(
            message.contains(replacement),
            "missing replacement '{replacement}' in: {message}"
        );
    }
}

#[test]
fn rejects_latex_script_brace_grouping() {
    for input in [r"lim_{h->0}", r"x^{2}", r"a_{i+1}", r"sum_{k=1}^{n}"] {
        let message = compile_error_message(input);
        assert!(
            message.contains("visible literal curly braces"),
            "missing visible-brace explanation for '{input}': {message}"
        );
        assert!(
            message.contains("lim_(h->0)") && message.contains("x^(n+1)"),
            "missing parenthesized script examples for '{input}': {message}"
        );
    }
}

#[test]
fn unbalanced_braces_explain_asciimath_grouping() {
    for input in ["{x + y", "x + y}"] {
        let message = compile_error_message(input);
        assert!(
            message.contains("invisible grouping"),
            "missing grouping guidance for '{input}': {message}"
        );
        assert!(
            message.contains("visible set braces"),
            "missing set-brace explanation for '{input}': {message}"
        );
    }
    expect_compile_err("{x + y", "unclosed '{'");
    expect_compile_err("x + y}", "unexpected '}'");
}

#[test]
fn accepts_valid_asciimath_forms_instead_of_latex() {
    for input in [
        "lim_(h->0) frac(f(x+h)-f(x), h)",
        "|x|^@px{2}",
        "x_(@idx{k})",
        "_({1, 2})",
        "{1, 2, 3}",
        "{: x :}",
        r"a \\ b",
        r"a \, b \: c \; d \! e",
        r#""\frac{1}{2}""#,
        r"text(\frac)",
    ] {
        parse_asciimath(input).unwrap_or_else(|error| {
            panic!("expected valid AsciiMath for '{input}', got {error:?}")
        });
    }
}

#[test]
fn lexer_scans_numbers_word_boundaries_spacing_and_text_calls() {
    assert_eq!(parse_asciimath(".5").unwrap(), num(".5"));
    assert_eq!(
        parse_asciimath("1.").unwrap(),
        MathNode::Row(vec![num("1"), sym(".", MathClass::Ord, MathVariant::Normal)])
    );
    assert_eq!(parse_asciimath("ox").unwrap(), sym("⊗", MathClass::Bin, MathVariant::Normal));
    assert_eq!(
        parse_asciimath("oxx").unwrap(),
        MathNode::Row(vec![var("o"), var("x"), var("x")])
    );
    assert_eq!(parse_asciimath("!in").unwrap(), sym("∉", MathClass::Rel, MathVariant::Normal));
    assert_eq!(
        parse_asciimath("!info").unwrap(),
        MathNode::Row(vec![
            sym("!", MathClass::Ord, MathVariant::Normal),
            var("i"),
            var("n"),
            var("f"),
            var("o"),
        ])
    );
    assert_eq!(parse_asciimath("text (spaced)").unwrap(), MathNode::Text("spaced".into()));
    assert_eq!(
        parse_asciimath("1 / x^2!").unwrap(),
        MathNode::Frac {
            num: Box::new(num("1")),
            den: Box::new(MathNode::Row(vec![
                MathNode::Scripts {
                    base: Box::new(var("x")),
                    sub: None,
                    sup: Some(Box::new(num("2"))),
                    limits: false,
                },
                sym("!", MathClass::Ord, MathVariant::Normal),
            ])),
            bar: true,
        }
    );
    assert_eq!(
        parse_asciimath("1 / x^2 !").unwrap(),
        MathNode::Row(vec![
            MathNode::Frac {
                num: Box::new(num("1")),
                den: Box::new(MathNode::Scripts {
                    base: Box::new(var("x")),
                    sub: None,
                    sup: Some(Box::new(num("2"))),
                    limits: false,
                }),
                bar: true,
            },
            sym("!", MathClass::Ord, MathVariant::Normal),
        ])
    );
    assert_eq!(
        parse_asciimath("a || b").unwrap(),
        MathNode::Row(vec![
            var("a"),
            sym("||", MathClass::Rel, MathVariant::Normal),
            var("b"),
        ])
    );
    assert_eq!(
        parse_asciimath("<< x").unwrap(),
        MathNode::Row(vec![sym("⟨", MathClass::Open, MathVariant::Normal), var("x")])
    );
    assert_eq!(
        parse_asciimath("α + ∑_i x_i").unwrap(),
        MathNode::Row(vec![
            var("α"),
            sym("+", MathClass::Bin, MathVariant::Normal),
            MathNode::Scripts {
                base: Box::new(big("∑", true)),
                sub: Some(Box::new(var("i"))),
                sup: None,
                limits: true,
            },
            MathNode::Scripts {
                base: Box::new(var("x")),
                sub: Some(Box::new(var("i"))),
                sup: None,
                limits: false,
            },
        ])
    );
}

#[test]
fn spacing_escapes_quads_and_extended_symbols_parse_cleanly() {
    assert_eq!(
        parse_asciimath("a \\, b \\: c \\; d \\! e quad f qquad g").unwrap(),
        MathNode::Row(vec![
            var("a"),
            MathNode::Space(3),
            var("b"),
            MathNode::Space(4),
            var("c"),
            MathNode::Space(5),
            var("d"),
            MathNode::Space(-3),
            var("e"),
            MathNode::Space(18),
            var("f"),
            MathNode::Space(36),
            var("g"),
        ])
    );
    assert_eq!(
        parse_asciimath("quadx").unwrap(),
        MathNode::Row(vec![var("q"), var("u"), var("a"), var("d"), var("x")])
    );
    // Unary/binary classification ignores Space nodes just like TeX glue.
    assert_eq!(
        parse_asciimath("a + \\, -b").unwrap(),
        MathNode::Row(vec![
            var("a"),
            sym("+", MathClass::Bin, MathVariant::Normal),
            MathNode::Space(3),
            sym("−", MathClass::Ord, MathVariant::Normal),
            var("b"),
        ])
    );
    assert_eq!(
        parse_asciimath("a quad - b").unwrap(),
        MathNode::Row(vec![
            var("a"),
            MathNode::Space(18),
            sym("−", MathClass::Bin, MathVariant::Normal),
            var("b"),
        ])
    );

    assert_eq!(
        parse_asciimath("A setminus B").unwrap(),
        MathNode::Row(vec![
            var("A"),
            sym("∖", MathClass::Bin, MathVariant::Normal),
            var("B")
        ])
    );

    for (src, expected_text, expected_class) in [
        ("infinity", "∞", MathClass::Ord),
        ("ell", "ℓ", MathClass::Ord),
        ("therefore", "∴", MathClass::Rel),
        ("because", "∵", MathClass::Rel),
        ("bot", "⊥", MathClass::Ord),
        ("top", "⊤", MathClass::Ord),
        ("square", "□", MathClass::Ord),
        ("qed", "□", MathClass::Ord),
        ("triangle", "△", MathClass::Ord),
        ("bullet", "•", MathClass::Bin),
        ("diamond", "⋄", MathClass::Bin),
        ("longrightarrow", "⟶", MathClass::Rel),
        ("-->", "⟶", MathClass::Rel),
        ("longleftarrow", "⟵", MathClass::Rel),
        ("<--", "⟵", MathClass::Rel),
        ("longmapsto", "⟼", MathClass::Rel),
        ("|-->", "⟼", MathClass::Rel),
        ("dots", "…", MathClass::Ord),
        ("mid", "∣", MathClass::Rel),
    ] {
        assert_eq!(
            parse_asciimath(src).unwrap(),
            sym(expected_text, expected_class, MathVariant::Normal),
            "symbol '{src}' mismatch"
        );
    }

    // Longest-first punctuation disambiguation around arrows and turnstiles.
    assert_eq!(
        parse_asciimath("a |--> b |-> c |- d --> e -> f <-- g <- h").unwrap(),
        MathNode::Row(vec![
            var("a"),
            sym("⟼", MathClass::Rel, MathVariant::Normal),
            var("b"),
            sym("↦", MathClass::Rel, MathVariant::Normal),
            var("c"),
            sym("⊢", MathClass::Rel, MathVariant::Normal),
            var("d"),
            sym("⟶", MathClass::Rel, MathVariant::Normal),
            var("e"),
            sym("→", MathClass::Rel, MathVariant::Normal),
            var("f"),
            sym("⟵", MathClass::Rel, MathVariant::Normal),
            var("g"),
            sym("←", MathClass::Rel, MathVariant::Normal),
            var("h"),
        ])
    );
}

#[test]
fn braces_stacks_wide_accents_and_style_overrides_parse_cleanly() {
    for (src, kind) in [
        ("widetilde(x + y)", AccentKind::WideTilde),
        ("overrightarrow(A B)", AccentKind::OverRightArrow),
        ("cancel(x)", AccentKind::Cancel),
    ] {
        assert!(
            matches!(parse_asciimath(src).unwrap(), MathNode::Accent { kind: k, .. } if k == kind)
        );
    }

    assert_eq!(
        parse_asciimath("overbrace(a + b)").unwrap(),
        MathNode::Brace {
            over: true,
            body: Box::new(MathNode::Row(vec![
                var("a"),
                sym("+", MathClass::Bin, MathVariant::Normal),
                var("b"),
            ])),
            label: None,
        }
    );
    assert_eq!(
        parse_asciimath("overbrace(a + b)^n").unwrap(),
        parse_asciimath("overbrace(a + b, n)").unwrap()
    );
    assert_eq!(
        parse_asciimath("underbrace(a + b)_n").unwrap(),
        parse_asciimath("underbrace(a + b, n)").unwrap()
    );
    assert_eq!(
        parse_asciimath("underbrace(a + b)_n^k").unwrap(),
        MathNode::Scripts {
            base: Box::new(MathNode::Brace {
                over: false,
                body: Box::new(MathNode::Row(vec![
                    var("a"),
                    sym("+", MathClass::Bin, MathVariant::Normal),
                    var("b"),
                ])),
                label: Some(Box::new(var("n"))),
            }),
            sub: None,
            sup: Some(Box::new(var("k"))),
            limits: false,
        }
    );
    assert_eq!(
        parse_asciimath("underbrace(a + b, n)^k").unwrap(),
        parse_asciimath("underbrace(a + b)^k_n").unwrap()
    );

    assert_eq!(
        parse_asciimath("overset(?, =)").unwrap(),
        MathNode::Stack {
            over: Some(Box::new(sym("?", MathClass::Ord, MathVariant::Normal))),
            base: Box::new(sym("=", MathClass::Rel, MathVariant::Normal)),
            under: None,
        }
    );
    assert_eq!(
        parse_asciimath("overset ? =").unwrap(),
        parse_asciimath("overset(?, =)").unwrap()
    );
    assert_eq!(
        parse_asciimath("underset(x -> 0, lim)").unwrap(),
        MathNode::Stack {
            over: None,
            base: Box::new(op_fn("lim", true)),
            under: Some(Box::new(MathNode::Row(vec![
                var("x"),
                sym("→", MathClass::Rel, MathVariant::Normal),
                num("0"),
            ]))),
        }
    );

    assert_eq!(
        parse_asciimath("display(sum_(k=1)^n k)").unwrap(),
        MathNode::StyleOverride {
            style: Some(MathStyleOverride::Display),
            limits: None,
            body: Box::new(MathNode::Row(vec![
                MathNode::Scripts {
                    base: Box::new(big("∑", true)),
                    sub: Some(Box::new(MathNode::Row(vec![
                        var("k"),
                        sym("=", MathClass::Rel, MathVariant::Normal),
                        num("1"),
                    ]))),
                    sup: Some(Box::new(var("n"))),
                    limits: true,
                },
                var("k"),
            ])),
        }
    );
    assert!(matches!(
        parse_asciimath("inline(x)").unwrap(),
        MathNode::StyleOverride {
            style: Some(MathStyleOverride::Text),
            limits: None,
            ..
        }
    ));
    assert_eq!(
        parse_asciimath("limits(int)_0^1").unwrap(),
        MathNode::Scripts {
            base: Box::new(MathNode::StyleOverride {
                style: None,
                limits: Some(true),
                body: Box::new(big("∫", false)),
            }),
            sub: Some(Box::new(num("0"))),
            sup: Some(Box::new(num("1"))),
            limits: true,
        }
    );
    assert_eq!(
        parse_asciimath("limits int_0^1").unwrap(),
        parse_asciimath("limits(int)_0^1").unwrap()
    );
    assert_eq!(
        parse_asciimath("nolimits(sum)_(k=1)^n").unwrap(),
        MathNode::Scripts {
            base: Box::new(MathNode::StyleOverride {
                style: None,
                limits: Some(false),
                body: Box::new(big("∑", true)),
            }),
            sub: Some(Box::new(MathNode::Row(vec![
                var("k"),
                sym("=", MathClass::Rel, MathVariant::Normal),
                num("1"),
            ]))),
            sup: Some(Box::new(var("n"))),
            limits: false,
        }
    );
    assert_eq!(
        parse_asciimath("scripts(sum)_(k=1)^n").unwrap(),
        parse_asciimath("nolimits(sum)_(k=1)^n").unwrap()
    );
}

#[test]
fn aligned_rows_bmat_vmat_and_fence_matrices_parse_and_validate() {
    assert_eq!(
        parse_asciimath("bmat(1, 2; 3, 4)").unwrap(),
        parse_asciimath("[[1, 2], [3, 4]]").unwrap()
    );
    assert_eq!(
        parse_asciimath("vmat(a, b; c, d)").unwrap(),
        MathNode::Matrix {
            rows: vec![vec![var("a"), var("b")], vec![var("c"), var("d")]],
            left: Some('|'),
            right: Some('|'),
        }
    );
    assert_eq!(
        parse_asciimath("|(a, b), (c, d)|").unwrap(),
        parse_asciimath("vmat(a, b; c, d)").unwrap()
    );
    assert_eq!(
        parse_asciimath("||(a, b), (c, d)||").unwrap(),
        MathNode::Matrix {
            rows: vec![vec![var("a"), var("b")], vec![var("c"), var("d")]],
            left: Some('‖'),
            right: Some('‖'),
        }
    );
    // Single-row tuple inside bars stays Delimited.
    assert!(matches!(
        parse_asciimath("|(a, b)|").unwrap(),
        MathNode::Delimited {
            left: Some('|'),
            right: Some('|'),
            ..
        }
    ));

    let top_aligned = parse_asciimath("a &= b \\\\ c &= -d").unwrap();
    assert_eq!(
        top_aligned,
        MathNode::Aligned {
            rows: vec![
                vec![
                    var("a"),
                    MathNode::Row(vec![sym("=", MathClass::Rel, MathVariant::Normal), var("b")])
                ],
                vec![
                    var("c"),
                    MathNode::Row(vec![
                        sym("=", MathClass::Rel, MathVariant::Normal),
                        sym("−", MathClass::Ord, MathVariant::Normal),
                        var("d"),
                    ]),
                ],
            ],
        }
    );
    assert_eq!(parse_asciimath("aligned(a &= b \\\\ c &= -d)").unwrap(), top_aligned);
    assert_eq!(parse_asciimath("aligned(a &= b; c &= -d)").unwrap(), top_aligned);
    assert_eq!(parse_asciimath("a \\\\ b \\\\").unwrap(), parse_asciimath("a \\\\ b").unwrap());
    assert_eq!(
        parse_asciimath("a + & -b").unwrap(),
        MathNode::Aligned {
            rows: vec![vec![
                MathNode::Row(vec![var("a"), sym("+", MathClass::Bin, MathVariant::Normal)]),
                MathNode::Row(vec![sym("−", MathClass::Ord, MathVariant::Normal), var("b")]),
            ]],
        }
    );
    assert!(matches!(
        parse_asciimath("aligned(mat(1, 2; 3, 4) &= I \\\\ x &= 0)").unwrap(),
        MathNode::Aligned { rows } if rows.len() == 2 && rows[0].len() == 2 && rows[1].len() == 2
    ));
    assert!(matches!(
        parse_asciimath("@lhs{a} &= @rhs{b} \\\\ |x| &= |y|").unwrap(),
        MathNode::Aligned { rows } if rows.len() == 2 && rows[0].len() == 2
    ));

    expect_compile_err("aligned()", "cannot be empty");
    expect_compile_err("aligned(\\\\)", "cannot be empty");
    expect_compile_err("aligned(a & b", "unclosed '(' in 'aligned(...)'");
    expect_compile_err("aligned", "expected '(' after 'aligned'");
    expect_compile_err("(a & b)", "unexpected '&'");
    expect_compile_err("(a \\\\ b)", "unexpected '\\\\'");
    expect_compile_err("@t{a \\\\ b}", "unexpected '\\\\'");
    expect_compile_err("a / & b", "expected denominator");
    expect_compile_err("x^&", "expected subscript/superscript");
    expect_compile_err("overset(a)", "expects two arguments");
    expect_compile_err("underset", "expects two arguments");
    expect_compile_err("overbrace(a, )", "empty argument");
    expect_compile_err("limits", "expected argument after 'limits'");
    expect_compile_err("vmat(1, 2; 3)", "same number of columns");
}

#[test]
fn signed_parenthesized_script_preserves_parentheses() {
    assert_eq!(parse_asciimath("e^-(x + y)").unwrap(), parse_asciimath("e^(-(x + y))").unwrap());
    assert_eq!(
        parse_asciimath("e^-(x + y)").unwrap(),
        MathNode::Scripts {
            base: Box::new(var("e")),
            sub: None,
            sup: Some(Box::new(MathNode::Row(vec![
                sym("−", MathClass::Ord, MathVariant::Normal),
                MathNode::Delimited {
                    left: Some('('),
                    body: Box::new(MathNode::Row(vec![
                        var("x"),
                        sym("+", MathClass::Bin, MathVariant::Normal),
                        var("y"),
                    ])),
                    right: Some(')'),
                },
            ]))),
            limits: false,
        }
    );
}

#[test]
fn colored_and_styled_operators_preserve_limits_flag() {
    for expr in [
        "color(red, sum)_(i=1)^n",
        "bf(sum)_(i=1)^n",
        "color(blue, lim)_(x->0)",
    ] {
        assert!(
            matches!(parse_asciimath(expr).unwrap(), MathNode::Scripts { limits: true, .. }),
            "expected limits: true for '{expr}'"
        );
    }
}

#[test]
fn unpaired_double_gt_does_not_corrupt_paren_or_bar_nesting() {
    assert_eq!(
        parse_asciimath("frac((x >> 0), 2)").unwrap(),
        MathNode::Frac {
            num: Box::new(MathNode::Delimited {
                left: Some('('),
                body: Box::new(MathNode::Row(vec![
                    var("x"),
                    sym("⟩", MathClass::Close, MathVariant::Normal),
                    num("0"),
                ])),
                right: Some(')'),
            }),
            den: Box::new(num("2")),
            bar: true,
        }
    );
    assert!(matches!(
        parse_asciimath("color(red, (x >> 0))").unwrap(),
        MathNode::Color {
            rgba: [255, 0, 0, 255],
            ..
        }
    ));
    assert!(matches!(
        parse_asciimath("|(x >> 0)|").unwrap(),
        MathNode::Delimited {
            left: Some('|'),
            right: Some('|'),
            ..
        }
    ));
    assert!(matches!(
        parse_asciimath("frac(<< u, v >>, 2)").unwrap(),
        MathNode::Frac {
            num: numer,
            den,
            bar: true,
        } if matches!(*numer, MathNode::Delimited { left: Some('⟨'), right: Some('⟩'), .. })
            && *den == num("2")
    ));
}

#[test]
fn frac_two_arg_preserves_scripted_parenthesized_numerator() {
    assert_eq!(
        parse_asciimath("frac (a + b)^2 c").unwrap(),
        MathNode::Frac {
            num: Box::new(MathNode::Scripts {
                base: Box::new(MathNode::Delimited {
                    left: Some('('),
                    body: Box::new(MathNode::Row(vec![
                        var("a"),
                        sym("+", MathClass::Bin, MathVariant::Normal),
                        var("b"),
                    ])),
                    right: Some(')'),
                }),
                sub: None,
                sup: Some(Box::new(num("2"))),
                limits: false,
            }),
            den: Box::new(var("c")),
            bar: true,
        }
    );
}
