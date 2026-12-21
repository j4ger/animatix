use animatix_core::error::RenderError;

use crate::math::ast::{AccentKind, MathClass, MathNode, MathStyleOverride, MathVariant};
use crate::math::parser::parse_asciimath;
use crate::math::symbols::{lookup_symbol, map_math_alphanumeric, parse_math_color};

fn sym(text: &str, class: MathClass, variant: MathVariant) -> MathNode {
    MathNode::Symbol {
        text: text.to_string(),
        class,
        variant,
        is_big_op: false,
        limits: false,
    }
}

fn big(text: &str, limits: bool) -> MathNode {
    MathNode::Symbol {
        text: text.to_string(),
        class: MathClass::Op,
        variant: MathVariant::Normal,
        is_big_op: true,
        limits,
    }
}

fn op_fn(text: &str, limits: bool) -> MathNode {
    MathNode::Symbol {
        text: text.to_string(),
        class: MathClass::Op,
        variant: MathVariant::Upright,
        is_big_op: false,
        limits,
    }
}

fn var(text: &str) -> MathNode {
    sym(text, MathClass::Ord, MathVariant::Italic)
}

fn num(n: &str) -> MathNode {
    MathNode::Number(n.to_string())
}

fn expect_compile_err(input: &str, needle: &str) {
    let err = parse_asciimath(input).expect_err(&format!("expected error for: {input}"));
    match err {
        RenderError::TextCompilation(msg) => assert!(
            msg.contains(needle),
            "expected '{needle}' in error message '{msg}' for input '{input}'"
        ),
        other => panic!("expected TextCompilation, got {other:?}"),
    }
}

fn compile_error_message(input: &str) -> String {
    match parse_asciimath(input).expect_err(&format!("expected error for: {input}")) {
        RenderError::TextCompilation(msg) => msg,
        other => panic!("expected TextCompilation, got {other:?}"),
    }
}

#[test]
fn symbol_table_covers_greek_ops_relations_arrows_and_functions() {
    let alpha = lookup_symbol("alpha").unwrap();
    assert_eq!(alpha.text, "α");
    assert_eq!(alpha.class, MathClass::Ord);
    assert_eq!(alpha.variant, MathVariant::Italic);

    for name in ["varepsilon", "phi", "varphi", "vartheta", "varrho", "omega"] {
        assert!(lookup_symbol(name).is_some(), "missing lower Greek {name}");
    }
    assert_eq!(lookup_symbol("phi").unwrap().text, "ϕ");
    assert_eq!(lookup_symbol("varphi").unwrap().text, "φ");

    for (name, glyph) in [
        ("Gamma", "Γ"),
        ("Delta", "Δ"),
        ("Theta", "Θ"),
        ("Lambda", "Λ"),
        ("Xi", "Ξ"),
        ("Pi", "Π"),
        ("Sigma", "Σ"),
        ("Upsilon", "Υ"),
        ("Phi", "Φ"),
        ("Psi", "Ψ"),
        ("Omega", "Ω"),
    ] {
        let s = lookup_symbol(name).unwrap();
        assert_eq!(s.text, glyph);
        assert_eq!(s.variant, MathVariant::Upright);
    }

    let sum = lookup_symbol("sum").unwrap();
    assert!(sum.is_big_op && sum.limits && sum.class == MathClass::Op && sum.text == "∑");
    let int_sym = lookup_symbol("int").unwrap();
    assert!(int_sym.is_big_op && !int_sym.limits && int_sym.text == "∫");
    let sup = lookup_symbol("sup").unwrap();
    assert!(
        !sup.is_big_op && sup.limits && sup.variant == MathVariant::Upright && sup.text == "sup"
    );
    let sin = lookup_symbol("sin").unwrap();
    assert!(!sin.is_big_op && !sin.limits && sin.variant == MathVariant::Upright);

    assert_eq!(lookup_symbol("cdot").unwrap().text, "⋅");
    assert_eq!(lookup_symbol("*").unwrap().class, MathClass::Bin);
    assert_eq!(lookup_symbol("-:").unwrap().text, "÷");
    assert_eq!(lookup_symbol("//").unwrap().class, MathClass::Ord);
    assert_eq!(lookup_symbol("!=").unwrap().text, "≠");
    assert_eq!(lookup_symbol("!in").unwrap().text, "∉");
    assert_eq!(lookup_symbol("|->").unwrap().text, "↦");
    assert_eq!(lookup_symbol("<=>").unwrap().text, "⇔");
    assert_eq!(lookup_symbol("O/").unwrap().text, "∅");
    assert_eq!(lookup_symbol("_|_").unwrap().text, "⊥");
    assert_eq!(lookup_symbol("(:").unwrap().text, "⟨");
    assert_eq!(lookup_symbol(":)").unwrap().text, "⟩");
    assert_eq!(lookup_symbol("'").unwrap().text, "′");
    assert_eq!(lookup_symbol("prime").unwrap().text, "′");
    assert_eq!(lookup_symbol("RR").unwrap().text, "ℝ");
    assert!(lookup_symbol("unknownvar").is_none());
}

#[test]
fn math_alphanumeric_mapping_and_bmp_exceptions() {
    assert_eq!(map_math_alphanumeric('h', MathVariant::Italic), '\u{210E}');
    assert_eq!(map_math_alphanumeric('x', MathVariant::Italic), '𝑥');
    assert_eq!(map_math_alphanumeric('A', MathVariant::Bold), '𝐀');
    assert_eq!(map_math_alphanumeric('a', MathVariant::BoldItalic), '𝒂');
    assert_eq!(map_math_alphanumeric('R', MathVariant::Blackboard), 'ℝ');
    assert_eq!(map_math_alphanumeric('C', MathVariant::Blackboard), 'ℂ');
    assert_eq!(map_math_alphanumeric('H', MathVariant::Blackboard), 'ℍ');
    assert_eq!(map_math_alphanumeric('N', MathVariant::Blackboard), 'ℕ');
    assert_eq!(map_math_alphanumeric('P', MathVariant::Blackboard), 'ℙ');
    assert_eq!(map_math_alphanumeric('Q', MathVariant::Blackboard), 'ℚ');
    assert_eq!(map_math_alphanumeric('Z', MathVariant::Blackboard), 'ℤ');
    assert_eq!(map_math_alphanumeric('A', MathVariant::Blackboard), '𝔸');
    assert_eq!(map_math_alphanumeric('A', MathVariant::Sans), '𝖠');
    assert_eq!(map_math_alphanumeric('a', MathVariant::Mono), '𝚊');
    assert_eq!(map_math_alphanumeric('5', MathVariant::Bold), '𝟓');
    assert_eq!(map_math_alphanumeric('0', MathVariant::Blackboard), '𝟘');
    assert_eq!(map_math_alphanumeric('9', MathVariant::Sans), '𝟫');
    assert_eq!(map_math_alphanumeric('3', MathVariant::Mono), '𝟹');
    assert_eq!(map_math_alphanumeric('α', MathVariant::Bold), '𝛂');
    assert_eq!(map_math_alphanumeric('Σ', MathVariant::Italic), '𝛴');
    assert_eq!(map_math_alphanumeric('x', MathVariant::Normal), 'x');
    assert_eq!(map_math_alphanumeric('x', MathVariant::Upright), 'x');
}

#[test]
fn color_parsing_supports_hex_and_named_colors() {
    assert_eq!(parse_math_color("#f0a"), Some([255, 0, 170, 255]));
    assert_eq!(parse_math_color("#FC6255"), Some([252, 98, 85, 255]));
    assert_eq!(parse_math_color("#11223344"), Some([0x11, 0x22, 0x33, 0x44]));
    assert_eq!(parse_math_color("  Amber "), Some([255, 191, 0, 255]));
    assert_eq!(parse_math_color("indigo"), Some([75, 0, 130, 255]));
    assert_eq!(parse_math_color("grey"), Some([128, 128, 128, 255]));
    assert_eq!(parse_math_color("#12"), None);
    assert_eq!(parse_math_color("#1234"), None);
    assert_eq!(parse_math_color("#zzzzzz"), None);
    assert_eq!(parse_math_color("chartreuse"), None);
}

#[test]
fn parses_empty_and_micro_formula_with_terms() {
    assert_eq!(parse_asciimath("").unwrap(), MathNode::Row(vec![]));
    assert_eq!(parse_asciimath("   \n\t ").unwrap(), MathNode::Row(vec![]));

    let parsed = parse_asciimath("y = @amp{A} sin(@freq{k} x)").unwrap();
    assert_eq!(
        parsed,
        MathNode::Row(vec![
            var("y"),
            sym("=", MathClass::Rel, MathVariant::Normal),
            MathNode::Term {
                name: "amp".into(),
                body: Box::new(var("A"))
            },
            op_fn("sin", false),
            MathNode::Delimited {
                left: Some('('),
                body: Box::new(MathNode::Row(vec![
                    MathNode::Term {
                        name: "freq".into(),
                        body: Box::new(var("k"))
                    },
                    var("x"),
                ])),
                right: Some(')'),
            },
        ])
    );
}

#[test]
fn parses_manim_lp_norm_formulas() {
    let plain = parse_asciimath("|x|^@px{2} + |y|^@py{2} =").unwrap();
    assert_eq!(
        plain,
        MathNode::Row(vec![
            MathNode::Scripts {
                base: Box::new(MathNode::Delimited {
                    left: Some('|'),
                    body: Box::new(var("x")),
                    right: Some('|'),
                }),
                sub: None,
                sup: Some(Box::new(MathNode::Term {
                    name: "px".into(),
                    body: Box::new(num("2")),
                })),
                limits: false,
            },
            sym("+", MathClass::Bin, MathVariant::Normal),
            MathNode::Scripts {
                base: Box::new(MathNode::Delimited {
                    left: Some('|'),
                    body: Box::new(var("y")),
                    right: Some('|'),
                }),
                sub: None,
                sup: Some(Box::new(MathNode::Term {
                    name: "py".into(),
                    body: Box::new(num("2")),
                })),
                limits: false,
            },
            sym("=", MathClass::Rel, MathVariant::Normal),
        ])
    );

    let colored =
        parse_asciimath("|x|^@px{color(#FC6255, p)} + |y|^@py{color(#FC6255, p)} =").unwrap();
    let expected_sup = |name: &str| {
        Some(Box::new(MathNode::Term {
            name: name.into(),
            body: Box::new(MathNode::Color {
                rgba: [252, 98, 85, 255],
                body: Box::new(var("p")),
            }),
        }))
    };
    assert_eq!(
        colored,
        MathNode::Row(vec![
            MathNode::Scripts {
                base: Box::new(MathNode::Delimited {
                    left: Some('|'),
                    body: Box::new(var("x")),
                    right: Some('|'),
                }),
                sub: None,
                sup: expected_sup("px"),
                limits: false,
            },
            sym("+", MathClass::Bin, MathVariant::Normal),
            MathNode::Scripts {
                base: Box::new(MathNode::Delimited {
                    left: Some('|'),
                    body: Box::new(var("y")),
                    right: Some('|'),
                }),
                sub: None,
                sup: expected_sup("py"),
                limits: false,
            },
            sym("=", MathClass::Rel, MathVariant::Normal),
        ])
    );
}

#[test]
fn parses_taylor_fft_sorting_and_einstein_formulas() {
    let taylor = parse_asciimath("1 - x^2 / 2!").unwrap();
    assert_eq!(
        taylor,
        MathNode::Row(vec![
            num("1"),
            sym("−", MathClass::Bin, MathVariant::Normal),
            MathNode::Frac {
                num: Box::new(MathNode::Scripts {
                    base: Box::new(var("x")),
                    sub: None,
                    sup: Some(Box::new(num("2"))),
                    limits: false,
                }),
                den: Box::new(MathNode::Row(vec![
                    num("2"),
                    sym("!", MathClass::Ord, MathVariant::Normal),
                ])),
                bar: true,
            },
        ])
    );

    let fft_decomp = parse_asciimath(
        "x(t) = @f1{sin(2 pi cdot 2t)} + 0.55 cdot @f2{sin(2 pi cdot 5t)} + 0.3 cdot @f3{sin(2 pi cdot 9t)}",
    )
    .unwrap();
    assert!(matches!(fft_decomp, MathNode::Row(ref items) if items.len() == 12));

    let fft_sum = parse_asciimath("x(t) = sum_k A_k sin(2 pi f_k t)").unwrap();
    assert!(matches!(
        fft_sum,
        MathNode::Row(ref items)
            if matches!(
                items.get(3),
                Some(MathNode::Scripts { base, sub: Some(_), sup: None, limits: true })
                    if **base == big("∑", true)
            )
    ));

    let fft_recon =
        parse_asciimath("hat(x)(t) = sum_(k=0)^(N-1) X_k e^((2 pi i k t) / N)").unwrap();
    assert_eq!(
        fft_recon,
        MathNode::Row(vec![
            MathNode::Accent {
                kind: AccentKind::Hat,
                body: Box::new(var("x"))
            },
            MathNode::Delimited {
                left: Some('('),
                body: Box::new(var("t")),
                right: Some(')'),
            },
            sym("=", MathClass::Rel, MathVariant::Normal),
            MathNode::Scripts {
                base: Box::new(big("∑", true)),
                sub: Some(Box::new(MathNode::Row(vec![
                    var("k"),
                    sym("=", MathClass::Rel, MathVariant::Normal),
                    num("0"),
                ]))),
                sup: Some(Box::new(MathNode::Row(vec![
                    var("N"),
                    sym("−", MathClass::Bin, MathVariant::Normal),
                    num("1"),
                ]))),
                limits: true,
            },
            MathNode::Scripts {
                base: Box::new(var("X")),
                sub: Some(Box::new(var("k"))),
                sup: None,
                limits: false,
            },
            MathNode::Scripts {
                base: Box::new(var("e")),
                sub: None,
                sup: Some(Box::new(MathNode::Frac {
                    num: Box::new(MathNode::Row(vec![
                        num("2"),
                        var("π"),
                        var("i"),
                        var("k"),
                        var("t"),
                    ])),
                    den: Box::new(var("N")),
                    bar: true,
                })),
                limits: false,
            },
        ])
    );

    let sorting =
        parse_asciimath("\"insertion sort: \" O(n^2) \" comparisons · \" O(1) \" extra memory\"")
            .unwrap();
    assert_eq!(
        sorting,
        MathNode::Row(vec![
            MathNode::Text("insertion sort: ".into()),
            var("O"),
            MathNode::Delimited {
                left: Some('('),
                body: Box::new(MathNode::Scripts {
                    base: Box::new(var("n")),
                    sub: None,
                    sup: Some(Box::new(num("2"))),
                    limits: false,
                }),
                right: Some(')'),
            },
            MathNode::Text(" comparisons · ".into()),
            var("O"),
            MathNode::Delimited {
                left: Some('('),
                body: Box::new(num("1")),
                right: Some(')'),
            },
            MathNode::Text(" extra memory".into()),
        ])
    );

    let einstein = parse_asciimath("E = m @c2{c^2}").unwrap();
    assert_eq!(
        einstein,
        MathNode::Row(vec![
            var("E"),
            sym("=", MathClass::Rel, MathVariant::Normal),
            var("m"),
            MathNode::Term {
                name: "c2".into(),
                body: Box::new(MathNode::Scripts {
                    base: Box::new(var("c")),
                    sub: None,
                    sup: Some(Box::new(num("2"))),
                    limits: false,
                }),
            },
        ])
    );
}

#[test]
fn scripts_precedence_fraction_parens_and_unary_minus() {
    let sub_sup = parse_asciimath("a_1^2").unwrap();
    let sup_sub = parse_asciimath("a^2_1").unwrap();
    assert_eq!(sub_sup, sup_sub);
    assert_eq!(
        sub_sup,
        MathNode::Scripts {
            base: Box::new(var("a")),
            sub: Some(Box::new(num("1"))),
            sup: Some(Box::new(num("2"))),
            limits: false,
        }
    );

    assert_eq!(
        parse_asciimath("x^2^3").unwrap(),
        MathNode::Scripts {
            base: Box::new(var("x")),
            sub: None,
            sup: Some(Box::new(MathNode::Scripts {
                base: Box::new(num("2")),
                sub: None,
                sup: Some(Box::new(num("3"))),
                limits: false,
            })),
            limits: false,
        }
    );

    assert_eq!(parse_asciimath("x^-1").unwrap(), parse_asciimath("x^(-1)").unwrap());

    assert_eq!(
        parse_asciimath("(a + b) / (c + d)").unwrap(),
        MathNode::Frac {
            num: Box::new(MathNode::Row(vec![
                var("a"),
                sym("+", MathClass::Bin, MathVariant::Normal),
                var("b"),
            ])),
            den: Box::new(MathNode::Row(vec![
                var("c"),
                sym("+", MathClass::Bin, MathVariant::Normal),
                var("d"),
            ])),
            bar: true,
        }
    );

    // Brackets and abs bars are NOT stripped by `/`.
    assert_eq!(
        parse_asciimath("[a] / |b|").unwrap(),
        MathNode::Frac {
            num: Box::new(MathNode::Delimited {
                left: Some('['),
                body: Box::new(var("a")),
                right: Some(']'),
            }),
            den: Box::new(MathNode::Delimited {
                left: Some('|'),
                body: Box::new(var("b")),
                right: Some('|'),
            }),
            bar: true,
        }
    );

    assert_eq!(
        parse_asciimath("a // b").unwrap(),
        MathNode::Row(vec![
            var("a"),
            sym("/", MathClass::Ord, MathVariant::Normal),
            var("b"),
        ])
    );

    // Unary minus binds as Ord and leaves superscript on x; `-:` is ÷.
    assert_eq!(
        parse_asciimath("-x^2").unwrap(),
        MathNode::Row(vec![
            sym("−", MathClass::Ord, MathVariant::Normal),
            MathNode::Scripts {
                base: Box::new(var("x")),
                sub: None,
                sup: Some(Box::new(num("2"))),
                limits: false,
            },
        ])
    );
    assert_eq!(
        parse_asciimath("a -: b").unwrap(),
        MathNode::Row(vec![
            var("a"),
            sym("÷", MathClass::Bin, MathVariant::Normal),
            var("b"),
        ])
    );
    assert_eq!(parse_asciimath("dx").unwrap(), MathNode::Row(vec![var("d"), var("x")]));
    assert_eq!(
        parse_asciimath("mc^2").unwrap(),
        MathNode::Row(vec![
            var("m"),
            MathNode::Scripts {
                base: Box::new(var("c")),
                sub: None,
                sup: Some(Box::new(num("2"))),
                limits: false,
            },
        ])
    );
}

#[test]
fn commands_accents_variants_color_and_raw_text() {
    assert_eq!(parse_asciimath("frac(a, b)").unwrap(), parse_asciimath("frac a b").unwrap());
    assert_eq!(
        parse_asciimath("binom(n, k)").unwrap(),
        MathNode::Delimited {
            left: Some('('),
            body: Box::new(MathNode::Frac {
                num: Box::new(var("n")),
                den: Box::new(var("k")),
                bar: false,
            }),
            right: Some(')'),
        }
    );
    assert_eq!(parse_asciimath("sqrt(x)").unwrap(), parse_asciimath("sqrt x").unwrap());
    assert_eq!(parse_asciimath("root(n)(x)").unwrap(), parse_asciimath("root(n, x)").unwrap());

    assert_eq!(
        parse_asciimath("abs(x)").unwrap(),
        MathNode::Delimited {
            left: Some('|'),
            body: Box::new(var("x")),
            right: Some('|')
        }
    );
    assert_eq!(
        parse_asciimath("norm(x)").unwrap(),
        MathNode::Delimited {
            left: Some('‖'),
            body: Box::new(var("x")),
            right: Some('‖')
        }
    );
    assert_eq!(
        parse_asciimath("floor(x)").unwrap(),
        MathNode::Delimited {
            left: Some('⌊'),
            body: Box::new(var("x")),
            right: Some('⌋')
        }
    );
    assert_eq!(
        parse_asciimath("ceil(x)").unwrap(),
        MathNode::Delimited {
            left: Some('⌈'),
            body: Box::new(var("x")),
            right: Some('⌉')
        }
    );

    for (src, kind) in [
        ("hat(x)", AccentKind::Hat),
        ("hat x", AccentKind::Hat),
        ("bar(x)", AccentKind::Bar),
        ("vec(x)", AccentKind::Vec),
        ("dot(x)", AccentKind::Dot),
        ("ddot(x)", AccentKind::DDot),
        ("tilde(x)", AccentKind::Tilde),
        ("ul(x)", AccentKind::Underline),
        ("underline(x)", AccentKind::Underline),
        ("overline(x)", AccentKind::Overline),
        ("widehat(x)", AccentKind::WideHat),
    ] {
        assert_eq!(
            parse_asciimath(src).unwrap(),
            MathNode::Accent {
                kind,
                body: Box::new(var("x"))
            }
        );
    }

    for (src, variant) in [
        ("bb(R)", MathVariant::Blackboard),
        ("bbb(R)", MathVariant::Blackboard),
        ("bf(R)", MathVariant::Bold),
        ("bold(R)", MathVariant::Bold),
        ("rm(R)", MathVariant::Upright),
        ("it(R)", MathVariant::Italic),
        ("sf(R)", MathVariant::Sans),
        ("tt(R)", MathVariant::Mono),
    ] {
        assert_eq!(
            parse_asciimath(src).unwrap(),
            MathNode::Styled {
                variant,
                body: Box::new(var("R"))
            }
        );
    }

    assert_eq!(
        parse_asciimath("text(raw (nested) text \"quote)").unwrap(),
        MathNode::Text("raw (nested) text \"quote".into())
    );
    assert_eq!(
        parse_asciimath("\"esc \\\"q\\\" \\\\ s\"").unwrap(),
        MathNode::Text("esc \"q\" \\ s".into())
    );
    assert_eq!(
        parse_asciimath("color(#FC6255, p)").unwrap(),
        parse_asciimath("color(\"#FC6255\", p)").unwrap()
    );
    assert_eq!(
        parse_asciimath("color(red)(x^2)").unwrap(),
        MathNode::Color {
            rgba: [255, 0, 0, 255],
            body: Box::new(MathNode::Scripts {
                base: Box::new(var("x")),
                sub: None,
                sup: Some(Box::new(num("2"))),
                limits: false,
            }),
        }
    );
}

#[test]
fn delimiters_intervals_bars_and_matrices() {
    // Half-open intervals
    assert_eq!(
        parse_asciimath("[0, 1)").unwrap(),
        MathNode::Delimited {
            left: Some('['),
            body: Box::new(MathNode::Row(vec![
                num("0"),
                sym(",", MathClass::Punct, MathVariant::Normal),
                num("1"),
            ])),
            right: Some(')'),
        }
    );
    assert!(matches!(
        parse_asciimath("@iv{(0, 1]}").unwrap(),
        MathNode::Term { name, body }
            if name == "iv"
                && matches!(*body, MathNode::Delimited { left: Some('('), right: Some(']'), .. })
    ));

    // Invisible & angle delimiters
    assert_eq!(
        parse_asciimath("{: x :}").unwrap(),
        MathNode::Delimited {
            left: None,
            body: Box::new(var("x")),
            right: None
        }
    );
    assert_eq!(parse_asciimath("(: u, v :)").unwrap(), parse_asciimath("<< u, v >>").unwrap());

    // Absolute value, nested bars, conditional bars
    assert_eq!(
        parse_asciimath("|a/b|").unwrap(),
        MathNode::Delimited {
            left: Some('|'),
            body: Box::new(MathNode::Frac {
                num: Box::new(var("a")),
                den: Box::new(var("b")),
                bar: true,
            }),
            right: Some('|'),
        }
    );
    assert_eq!(
        parse_asciimath("| |x| - |y| |").unwrap(),
        MathNode::Delimited {
            left: Some('|'),
            body: Box::new(MathNode::Row(vec![
                MathNode::Delimited {
                    left: Some('|'),
                    body: Box::new(var("x")),
                    right: Some('|')
                },
                sym("−", MathClass::Bin, MathVariant::Normal),
                MathNode::Delimited {
                    left: Some('|'),
                    body: Box::new(var("y")),
                    right: Some('|')
                },
            ])),
            right: Some('|'),
        }
    );
    assert_eq!(
        parse_asciimath("||v||").unwrap(),
        MathNode::Delimited {
            left: Some('‖'),
            body: Box::new(var("v")),
            right: Some('‖')
        }
    );
    assert_eq!(
        parse_asciimath("P(A | B)").unwrap(),
        MathNode::Row(vec![
            var("P"),
            MathNode::Delimited {
                left: Some('('),
                body: Box::new(MathNode::Row(vec![
                    var("A"),
                    sym("|", MathClass::Rel, MathVariant::Normal),
                    var("B"),
                ])),
                right: Some(')'),
            },
        ])
    );
    assert_eq!(
        parse_asciimath("P(A | |B|)").unwrap(),
        MathNode::Row(vec![
            var("P"),
            MathNode::Delimited {
                left: Some('('),
                body: Box::new(MathNode::Row(vec![
                    var("A"),
                    sym("|", MathClass::Rel, MathVariant::Normal),
                    MathNode::Delimited {
                        left: Some('|'),
                        body: Box::new(var("B")),
                        right: Some('|')
                    },
                ])),
                right: Some(')'),
            },
        ])
    );
    assert_eq!(parse_asciimath("|").unwrap(), sym("|", MathClass::Rel, MathVariant::Normal));

    // Tuple matrices and concise mat / cases
    assert_eq!(
        parse_asciimath("((a, b), (c, d))").unwrap(),
        MathNode::Matrix {
            rows: vec![vec![var("a"), var("b")], vec![var("c"), var("d")]],
            left: Some('('),
            right: Some(')'),
        }
    );
    assert_eq!(
        parse_asciimath("[[1, 2], [3, 4]]").unwrap(),
        MathNode::Matrix {
            rows: vec![vec![num("1"), num("2")], vec![num("3"), num("4")]],
            left: Some('['),
            right: Some(']'),
        }
    );
    assert_eq!(
        parse_asciimath("{(x, 1), (-x, 0):}").unwrap(),
        MathNode::Matrix {
            rows: vec![
                vec![var("x"), num("1")],
                vec![
                    MathNode::Row(vec![sym("−", MathClass::Ord, MathVariant::Normal), var("x")]),
                    num("0")
                ],
            ],
            left: Some('{'),
            right: None,
        }
    );
    assert_eq!(
        parse_asciimath("mat(a, b; c, d)").unwrap(),
        parse_asciimath("((a, b), (c, d))").unwrap()
    );
    assert!(matches!(
        parse_asciimath("cases(a, \"if \" x > 0; b, \"else\")").unwrap(),
        MathNode::Matrix { rows, left: Some('{'), right: None } if rows.len() == 2 && rows[0].len() == 2
    ));

    // Single sub-tuple or mismatched lengths remain Delimited
    assert!(matches!(parse_asciimath("((a, b))").unwrap(), MathNode::Delimited { .. }));
    assert!(matches!(parse_asciimath("((a, b), (c))").unwrap(), MathNode::Delimited { .. }));
    assert!(matches!(
        parse_asciimath("([0, 1), [2, 3))").unwrap(),
        MathNode::Delimited { .. }
    ));
}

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
