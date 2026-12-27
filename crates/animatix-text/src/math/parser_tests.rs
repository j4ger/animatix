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

#[path = "parser_extended_tests.rs"]
mod extended;
