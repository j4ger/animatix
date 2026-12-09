//! P0 syntax tests: relative-end keyframes (`#>`), keyframe block modifiers,
//! native expression-position hex colors, easing shorthands & bare easing
//! modifiers, `config` aliases (`canvas`, `bg`, `ease`, `tail`), and
//! double-quoted string interpolation.

mod common;

use animatix_syntax::ast::{BinaryOp, CallArgument, CueHeader, Expr, Modifier, Stmt, Time};
use animatix_syntax::config_keys::{CONFIG_KEYS, configured_canvas_size, scene_canvas_diagnostic};
use animatix_syntax::diagnostics::{DiagnosticCode, DiagnosticPresentation};
use animatix_syntax::easing::{Easing, parse_easing_name};
use animatix_syntax::format_core::format_stmts_raw;
use animatix_syntax::formatter::Formatter;
use animatix_syntax::highlight;
use animatix_syntax::narration;
use animatix_syntax::parser::{parse_source, parse_source_complete};
use animatix_syntax::token::{TokenKind, tokenize};
use animatix_syntax::visit::{AstFolder, AstVisitor, walk_expr, walk_fold_expr};
use common::parse;

fn assert_format_roundtrip(source: &str) {
    let original = parse(source);
    let formatted = format_stmts_raw(&original, 0, 2);
    let reparsed = parse(&formatted);
    let formatted_twice = format_stmts_raw(&reparsed, 0, 2);
    assert_eq!(
        formatted, formatted_twice,
        "format_stmts_raw is not idempotent.\nsource:\n{source}\nfirst:\n{formatted}\nsecond:\n{formatted_twice}"
    );

    let formatter = Formatter::default();
    let with_comments = formatter.format_source(source, &original);
    let reparsed_comments = parse(&with_comments);
    let with_comments_twice = formatter.format_source(&with_comments, &reparsed_comments);
    assert_eq!(
        with_comments, with_comments_twice,
        "format_source is not idempotent.\nsource:\n{source}\nfirst:\n{with_comments}\nsecond:\n{with_comments_twice}"
    );
}

// ---------------------------------------------------------------------------
// R1.1 & R1.3: `#>` / `#>Ns` / `#>-Ns` / `#>(expr)` & keyframe `[modifiers]`
// ---------------------------------------------------------------------------

#[test]
fn relative_end_keyframes_parse_all_offset_forms() {
    let source = r#"
let delay = 0.3s
#0s
  a: Rect
#>
  a.opacity = 1
#>1s
  a.x = 10
#>0.4s
  a.x = 20
#>500ms
  a.x = 30
#>2b
  a.x = 40
#>-0.2s
  a.x = 50
#>-200ms
  a.x = 60
#>-1b
  a.x = 70
#>(delay + 0.1s)
  a.x = 80
#>-(0.2s)
  a.x = 90
"#;
    let stmts = parse(source);
    let rel_ends: Vec<_> = stmts
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::RelativeEndKeyframe {
                offset,
                negative,
                modifiers,
                body,
                ..
            } => Some((offset.clone(), *negative, modifiers.clone(), body.len())),
            _ => None,
        })
        .collect();

    assert_eq!(rel_ends.len(), 10, "expected 10 relative-end keyframes: {stmts:?}");
    assert_eq!(rel_ends[0], (None, false, vec![], 1));
    assert_eq!(rel_ends[1], (Some(Time::Seconds(1.0)), false, vec![], 1));
    assert_eq!(rel_ends[2], (Some(Time::Seconds(0.4)), false, vec![], 1));
    assert_eq!(rel_ends[3], (Some(Time::Milliseconds(500)), false, vec![], 1));
    assert_eq!(rel_ends[4], (Some(Time::Beats(2.0)), false, vec![], 1));
    assert_eq!(rel_ends[5], (Some(Time::Seconds(0.2)), true, vec![], 1));
    assert_eq!(rel_ends[6], (Some(Time::Milliseconds(200)), true, vec![], 1));
    assert_eq!(rel_ends[7], (Some(Time::Beats(1.0)), true, vec![], 1));
    assert!(matches!(
        &rel_ends[8],
        (Some(Time::Expression(expr)), false, mods, 1)
            if matches!(expr.as_ref(), Expr::Binary(_, BinaryOp::Add, _)) && mods.is_empty()
    ));
    assert!(matches!(
        &rel_ends[9],
        (Some(Time::Expression(expr)), true, mods, 1)
            if matches!(expr.as_ref(), Expr::Duration(d) if (*d - 0.2).abs() < 1e-9) && mods.is_empty()
    ));

    assert_format_roundtrip(source);
}

#[test]
fn spaced_hash_gt_is_not_a_relative_end_keyframe() {
    let (_, errors) = parse_source("# >\n  a.opacity = 1\n");
    assert!(!errors.is_empty(), "`# >` with whitespace must not parse as `#>`");
}

#[test]
fn keyframe_block_modifiers_parse_and_roundtrip_on_all_header_kinds() {
    let source = r#"
#0.25s [1.75s, in_out]
  a.opacity = 1
#+0.5s [1s]
  a.x = 100
#>0.4s [1.1s, in]
  a.x = 200
#> [1s]
  a.x = 300
#>-0.2s [0.8s, out]
  a.x = 400
"#;
    let stmts = parse(source);
    assert_eq!(stmts.len(), 5, "{stmts:?}");

    let Stmt::Keyframe {
        time: Time::Seconds(t0),
        modifiers: m0,
        ..
    } = &stmts[0]
    else {
        panic!("expected absolute keyframe: {:?}", stmts[0]);
    };
    assert!((*t0 - 0.25).abs() < 1e-9);
    assert_eq!(
        m0,
        &[
            Modifier {
                name: None,
                value: Expr::Duration(1.75),
            },
            Modifier {
                name: None,
                value: Expr::Ident("in_out".into()),
            },
        ]
    );

    let Stmt::RelativeKeyframe {
        offset: Time::Seconds(t1),
        modifiers: m1,
        ..
    } = &stmts[1]
    else {
        panic!("expected relative keyframe: {:?}", stmts[1]);
    };
    assert!((*t1 - 0.5).abs() < 1e-9);
    assert_eq!(
        m1,
        &[Modifier {
            name: None,
            value: Expr::Duration(1.0),
        }]
    );

    let Stmt::RelativeEndKeyframe {
        offset: Some(Time::Seconds(t2)),
        negative: false,
        modifiers: m2,
        ..
    } = &stmts[2]
    else {
        panic!("expected relative-end keyframe: {:?}", stmts[2]);
    };
    assert!((*t2 - 0.4).abs() < 1e-9);
    assert_eq!(
        m2,
        &[
            Modifier {
                name: None,
                value: Expr::Duration(1.1),
            },
            Modifier {
                name: None,
                value: Expr::Ident("in".into()),
            },
        ]
    );

    let Stmt::RelativeEndKeyframe {
        offset: None,
        negative: false,
        modifiers: m3,
        ..
    } = &stmts[3]
    else {
        panic!("expected bare relative-end keyframe: {:?}", stmts[3]);
    };
    assert_eq!(
        m3,
        &[Modifier {
            name: None,
            value: Expr::Duration(1.0),
        }]
    );

    let Stmt::RelativeEndKeyframe {
        offset: Some(Time::Seconds(t4)),
        negative: true,
        modifiers: m4,
        ..
    } = &stmts[4]
    else {
        panic!("expected negative relative-end keyframe: {:?}", stmts[4]);
    };
    assert!((*t4 - 0.2).abs() < 1e-9);
    assert_eq!(
        m4,
        &[
            Modifier {
                name: None,
                value: Expr::Duration(0.8),
            },
            Modifier {
                name: None,
                value: Expr::Ident("out".into()),
            },
        ]
    );

    assert_format_roundtrip(source);
}

#[test]
fn cue_groups_preserve_relative_end_headers_and_modifiers() {
    let source =
        "#0.5s [1s]\n#>0.2s [0.8s, in_out]\n#cue:beat\n  card.opacity = 1\n\n#>-200ms\n#cue:end\n";
    let stmts = parse(source);
    let [
        Stmt::RelativeEndKeyframe {
            offset: Some(Time::Seconds(off)),
            negative: false,
            modifiers,
            cue_group: Some(group),
            body,
            ..
        },
        end,
    ] = stmts.as_slice()
    else {
        panic!("expected two relative-end cue groups: {stmts:?}");
    };
    assert!((*off - 0.2).abs() < 1e-9);
    assert_eq!(modifiers.len(), 2);
    assert_eq!(
        group.preceding,
        vec![CueHeader::Absolute {
            time: Time::Seconds(0.5),
            modifiers: vec![Modifier {
                name: None,
                value: Expr::Duration(1.0),
            }],
        }]
    );
    assert_eq!(group.names, ["beat"]);
    assert_eq!(body.len(), 1);
    assert!(end.is_cue_only_keyframe());
    assert_format_roundtrip(source);
}

#[test]
fn local_plan_bodies_support_relative_end_and_block_modifiers() {
    let source = r#"
let clip = #{
  #0s [0.5s, out]
    a.opacity = 1
  #> [1s]
    a.x = 200
  #>-200ms [0.4s, in_out]
    a.opacity = 0
}
"#;
    let stmts = parse(source);
    let Stmt::LetDecl {
        value: Expr::Timeline(plan),
        ..
    } = &stmts[0]
    else {
        panic!("expected timeline let decl: {stmts:?}");
    };
    assert_eq!(plan.statements.len(), 3, "{:?}", plan.statements);
    assert!(
        matches!(&plan.statements[0], Stmt::Keyframe { modifiers, .. } if modifiers.len() == 2)
    );
    assert!(matches!(
        &plan.statements[1],
        Stmt::RelativeEndKeyframe { offset: None, negative: false, modifiers, .. } if modifiers.len() == 1
    ));
    assert!(matches!(
        &plan.statements[2],
        Stmt::RelativeEndKeyframe {
            offset: Some(Time::Milliseconds(200)),
            negative: true,
            modifiers,
            ..
        } if modifiers.len() == 2
    ));

    // Local headers get `keyframe.local` highlight role; top-level headers get `keyframe`.
    let parsed = parse_source_complete(source);
    let ranges = highlight::ranges(&parsed.tokens, &parsed.occurrences, &parsed.headers);
    let local_headers: Vec<&str> = ranges
        .iter()
        .filter(|(_, _, role)| *role == "keyframe.local")
        .map(|(s, e, _)| &source[*s..*e])
        .collect();
    assert_eq!(local_headers, vec!["#0s", "#>", "#>-200ms"]);

    let top_source = "#0.25s [1s]\n  a.x = 1\n#>0.4s [0.5s]\n  a.x = 2\n#>-200ms\n  a.x = 3\n";
    let top_parsed = parse_source_complete(top_source);
    let top_ranges =
        highlight::ranges(&top_parsed.tokens, &top_parsed.occurrences, &top_parsed.headers);
    let top_headers: Vec<&str> = top_ranges
        .iter()
        .filter(|(_, _, role)| *role == "keyframe")
        .map(|(s, e, _)| &top_source[*s..*e])
        .collect();
    assert_eq!(top_headers, vec!["#0.25s", "#>0.4s", "#>-200ms"]);

    assert_format_roundtrip(source);
}

#[test]
fn visitor_and_folder_traverse_relative_end_keyframe_expressions() {
    struct IdentCollector(Vec<String>);
    impl<'ast> AstVisitor<'ast> for IdentCollector {
        fn visit_expr(&mut self, expr: &'ast Expr) {
            if let Expr::Ident(name) = expr {
                self.0.push(name.clone());
            }
            walk_expr(self, expr);
        }
    }
    struct Renamer;
    impl AstFolder for Renamer {
        fn fold_expr(&mut self, expr: Expr) -> Expr {
            match expr {
                Expr::Ident(n) if n == "old_d" => Expr::Ident("new_d".into()),
                Expr::Ident(n) if n == "old_m" => Expr::Ident("new_m".into()),
                other => walk_fold_expr(self, other),
            }
        }
    }

    let stmts = parse("#>(old_d) [old_m]\n  a.x = 1\n");
    let mut collector = IdentCollector(Vec::new());
    collector.visit_stmt(&stmts[0]);
    assert!(collector.0.contains(&"old_d".to_string()), "{:?}", collector.0);
    assert!(collector.0.contains(&"old_m".to_string()), "{:?}", collector.0);

    let folded = Renamer.fold_stmt(stmts[0].clone());
    let Stmt::RelativeEndKeyframe {
        offset: Some(Time::Expression(expr)),
        modifiers,
        ..
    } = folded
    else {
        panic!("expected RelativeEndKeyframe");
    };
    assert_eq!(*expr, Expr::Ident("new_d".into()));
    assert_eq!(modifiers[0].value, Expr::Ident("new_m".into()));
}

// ---------------------------------------------------------------------------
// R2.1: Expression-position native hex color literals
// ---------------------------------------------------------------------------

#[test]
fn native_hex_colors_parse_3_4_6_8_digits_and_expression_contexts() {
    let source = r#"
let c3 = #fff
let c4 = #fff8
let c6 = #f9b980
let c8 = #202c3980
let c_fade = #Fade
let palette = { #fff, #000, #123b }
let picked = if ok { #fff } else { #000 }
let indexed = if arr[0] { #08f } else { #1234 }
let blended = mix(#fff, #000, 0.5)
let matched = match k { 1 => #fff, _ => #000 }
fn accent() -> Color { return #f9b980 }
box: Rect, color: #123b
#0s
  box.color = #fff
  box.stroke_color := #202c3980
"#;
    let stmts = parse(source);

    let let_val = |name: &str| -> &Expr {
        stmts
            .iter()
            .find_map(|s| match s {
                Stmt::LetDecl { name: n, value, .. } if n == name => Some(value),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing let {name}"))
    };

    assert_eq!(let_val("c3"), &Expr::Color([255, 255, 255, 255]));
    assert_eq!(let_val("c4"), &Expr::Color([255, 255, 255, 0x88]));
    assert_eq!(let_val("c6"), &Expr::Color([0xf9, 0xb9, 0x80, 255]));
    assert_eq!(let_val("c8"), &Expr::Color([0x20, 0x2c, 0x39, 0x80]));
    // #Fade -> 0xFF, 0xAA, 0xDD, 0xEE
    assert_eq!(let_val("c_fade"), &Expr::Color([0xff, 0xaa, 0xdd, 0xee]));
    assert_eq!(
        let_val("palette"),
        &Expr::List(vec![
            Expr::Color([255, 255, 255, 255]),
            Expr::Color([0, 0, 0, 255]),
            Expr::Color([0x11, 0x22, 0x33, 0xbb]),
        ])
    );
    assert!(matches!(
        let_val("picked"),
        Expr::Conditional(_, t, e)
            if **t == Expr::Color([255, 255, 255, 255]) && **e == Expr::Color([0, 0, 0, 255])
    ));
    assert!(matches!(
        let_val("indexed"),
        Expr::Conditional(_, t, e)
            if **t == Expr::Color([0x00, 0x88, 0xff, 255])
                && **e == Expr::Color([0x11, 0x22, 0x33, 0x44])
    ));
    assert!(matches!(
        let_val("blended"),
        Expr::Call(_, args)
            if args[0].value == Expr::Color([255, 255, 255, 255])
                && args[1].value == Expr::Color([0, 0, 0, 255])
    ));
    assert!(matches!(
        let_val("matched"),
        Expr::Match(_, arms)
            if *arms[0].1 == Expr::Color([255, 255, 255, 255])
                && *arms[1].1 == Expr::Color([0, 0, 0, 255])
    ));

    // Highlight maps TokenKind::HexColor to "number".
    let color_src = "let c = #f9b980\n";
    let parsed = parse_source_complete(color_src);
    assert!(
        parsed
            .tokens
            .iter()
            .any(|t| matches!(&t.kind, TokenKind::HexColor(h) if h == "f9b980"))
    );
    let ranges = highlight::ranges(&parsed.tokens, &parsed.occurrences, &parsed.headers);
    assert!(
        ranges
            .iter()
            .any(|(s, e, role)| &color_src[*s..*e] == "#f9b980" && *role == "number")
    );
}

#[test]
fn hex_color_disambiguates_from_beat_stamps_speech_markers_and_scenes() {
    // 1. Beat keyframes at statement boundaries and inside plan/sequence/stagger blocks.
    let beats_source = r#"
#2b
  a.opacity = 1
#123b
  a.opacity = 0.5
let p1 = #{
  #123b
    a.opacity = 1
}
sequence {
  #123b
    a.opacity = 1
}
stagger [100ms] {
  #123b
    a.opacity = 1
}
#ace@marker
  a.opacity = 1
"#;
    let stmts = parse(beats_source);
    assert!(
        matches!(&stmts[0], Stmt::Keyframe { time: Time::Beats(b), .. } if (*b - 2.0).abs() < 1e-9)
    );
    assert!(
        matches!(&stmts[1], Stmt::Keyframe { time: Time::Beats(b), .. } if (*b - 123.0).abs() < 1e-9)
    );
    assert!(matches!(
        stmts.last(),
        Some(Stmt::Keyframe { time: Time::SpeechMarker { track, marker, .. }, .. })
            if track == "ace" && marker == "marker"
    ));

    // 2. Scene headers `# SceneName` and unspaced `#Fade` at statement boundaries.
    let scene_source = r#"
let c = #Fade
/// Opening line
box: Rect, color: #fff

#Fade
/// Inside Fade scene
box.opacity = 1

# Outro
/// Inside Outro scene
box.opacity = 0
"#;
    let scene_stmts = parse(scene_source);
    let scene_names: Vec<&str> = scene_stmts
        .iter()
        .filter_map(|s| match s {
            Stmt::Scene { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(scene_names, vec!["Fade", "Outro"]);

    // 3. Narration paragraph scanner does not split scenes on `#Fade` / `#fff` in expressions.
    let paras = narration::paragraphs(scene_source);
    assert_eq!(paras.len(), 3, "{paras:?}");
    assert_eq!(paras[0].scene, None);
    assert_eq!(paras[0].text, "Opening line");
    assert_eq!(paras[1].scene.as_deref(), Some("Fade"));
    assert_eq!(paras[1].text, "Inside Fade scene");
    assert_eq!(paras[2].scene.as_deref(), Some("Outro"));
    assert_eq!(paras[2].text, "Inside Outro scene");

    // 4. Token check: `#123b` after `:` is HexColor, `#123b` at start is Hash + BeatTime.
    let prop_tokens = tokenize("color: #123b");
    assert!(
        prop_tokens
            .iter()
            .any(|t| matches!(&t.kind, TokenKind::HexColor(h) if h == "123b"))
    );
    let kf_tokens = tokenize("#123b");
    assert!(matches!(
        kf_tokens.as_slice(),
        [t0, t1] if t0.kind == TokenKind::Hash && matches!(t1.kind, TokenKind::BeatTime { value } if (value - 123.0).abs() < 1e-9)
    ));
}

// ---------------------------------------------------------------------------
// R2.2: Easing shorthands, bare easing modifiers, and `config` keys
// ---------------------------------------------------------------------------

#[test]
fn easing_shorthands_and_bare_modifiers_parse_and_highlight() {
    assert_eq!(parse_easing_name("in"), Some(Easing::EaseIn));
    assert_eq!(parse_easing_name("out"), Some(Easing::EaseOut));
    assert_eq!(parse_easing_name("in_out"), Some(Easing::EaseInOut));
    assert_eq!(parse_easing_name("linear"), Some(Easing::Linear));
    assert_eq!(parse_easing_name("ease_in"), Some(Easing::EaseIn));
    assert_eq!(parse_easing_name("ease_out"), Some(Easing::EaseOut));
    assert_eq!(parse_easing_name("ease_in_out"), Some(Easing::EaseInOut));

    let source = r#"
config { ease: in }
#0s
  a.x = 100 [1.5s, in_out]
  a.y = 200 [1s, in]
  a.opacity = 1 [ease: in]
  a.scale = 2 [out]
  a.rotation = 90 [spring(6, 9)]
  fade_in(a, ease: in)
  for item in {1, 2, 3} {
    a.x = item
  }
"#;
    let parsed = parse_source_complete(source);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let stmts = parsed.ast.as_ref().expect("ast");

    // config { ease: in }
    let Stmt::Config { settings, .. } = &stmts[0] else {
        panic!("expected config");
    };
    assert_eq!(settings[0].name, "ease");
    assert_eq!(settings[0].value, Expr::Ident("in".into()));

    let Stmt::Keyframe { body, .. } = &stmts[1] else {
        panic!("expected keyframe");
    };
    let easings: Vec<Option<Easing>> = body[..5]
        .iter()
        .map(|s| match s {
            Stmt::Assignment { easing, .. } => *easing,
            other => panic!("expected assignment, got {other:?}"),
        })
        .collect();
    assert_eq!(
        easings,
        vec![
            Some(Easing::EaseInOut),
            Some(Easing::EaseIn),
            Some(Easing::EaseIn),
            Some(Easing::EaseOut),
            Some(Easing::Spring {
                damping: 6.0,
                frequency: 9.0,
            }),
        ]
    );
    // `fade_in(a, ease: in)`
    assert!(matches!(
        &body[5],
        Stmt::Expr {
            expr: Expr::Call(_, args),
            ..
        }
            if args.len() == 2
                && args[1].name.as_deref() == Some("ease")
                && args[1].value == Expr::Ident("in".into())
    ));
    // `for item in {1, 2, 3}` still parses as ForLoop.
    assert!(matches!(&body[6], Stmt::ForLoop { .. }));

    // Highlight: `in` in easing positions gets `enumMember`; `in` in `for` stays `keyword`.
    let ranges = highlight::ranges(&parsed.tokens, &parsed.occurrences, &parsed.headers);
    let in_roles: Vec<&str> = ranges
        .iter()
        .filter(|(s, e, _)| &source[*s..*e] == "in")
        .map(|(_, _, role)| *role)
        .collect();
    assert_eq!(
        in_roles,
        vec![
            "enumMember",
            "enumMember",
            "enumMember",
            "enumMember",
            "keyword"
        ],
        "unexpected highlight roles for `in`: {in_roles:?}"
    );

    assert_format_roundtrip(source);
}

#[test]
fn bare_easing_modifier_disambiguates_from_index_expression() {
    let source = r#"
#0s
  a.x = target [out]
  a.y = arr[out]
  a.z = arr[out] [in_out]
  a.opacity = arr[0] [1s, in]
  a.scale = target [1s]
"#;
    let stmts = parse(source);
    let Stmt::Keyframe { body, .. } = &stmts[0] else {
        panic!("expected keyframe");
    };

    // a.x = target [out] -> modifier `[out]`
    assert!(matches!(
        &body[0],
        Stmt::Assignment {
            value: Expr::Ident(v),
            easing: Some(Easing::EaseOut),
            modifiers,
            ..
        } if v == "target" && modifiers.is_empty()
    ));
    // a.y = arr[out] -> index expression
    assert!(matches!(
        &body[1],
        Stmt::Assignment {
            value: Expr::Index(base, idx),
            easing: None,
            modifiers,
            ..
        } if **base == Expr::Ident("arr".into())
            && **idx == Expr::Ident("out".into())
            && modifiers.is_empty()
    ));
    // a.z = arr[out] [in_out] -> index expression + bare easing modifier
    assert!(matches!(
        &body[2],
        Stmt::Assignment {
            value: Expr::Index(base, idx),
            easing: Some(Easing::EaseInOut),
            modifiers,
            ..
        } if **base == Expr::Ident("arr".into())
            && **idx == Expr::Ident("out".into())
            && modifiers.is_empty()
    ));
    // a.opacity = arr[0] [1s, in]
    assert!(matches!(
        &body[3],
        Stmt::Assignment {
            value: Expr::Index(_, _),
            easing: Some(Easing::EaseIn),
            modifiers,
            ..
        } if modifiers.len() == 1
    ));
    // a.scale = target [1s]
    assert!(matches!(
        &body[4],
        Stmt::Assignment {
            value: Expr::Ident(v),
            easing: None,
            modifiers,
            ..
        } if v == "target" && modifiers == &[Modifier { name: None, value: Expr::Duration(1.0) }]
    ));

    assert_format_roundtrip(source);
}

#[test]
fn config_aliases_catalog_and_diagnostics() {
    for name in ["canvas", "bg", "ease", "tail"] {
        assert!(CONFIG_KEYS.iter().any(|k| k.name == name), "CONFIG_KEYS missing `{name}`");
    }

    let source = "config { canvas: (640, 360), bg: #202c39, ease: in_out, tail: 0.5 }\n";
    let stmts = parse(source);
    let mut diagnostics = Vec::new();
    assert_eq!(configured_canvas_size(&stmts, &mut diagnostics), Some((640, 360)));
    assert!(diagnostics.is_empty(), "{diagnostics:?}");

    // Duplicate canvas + canvas_size reports DuplicateCanvasSize.
    let dup_source = "config { canvas: (640, 360), canvas_size: (1280, 720) }\n";
    let dup_stmts = parse(dup_source);
    let mut dup_diags = Vec::new();
    assert_eq!(configured_canvas_size(&dup_stmts, &mut dup_diags), Some((640, 360)));
    assert!(
        dup_diags.iter().any(|d| d.code == DiagnosticCode::InvalidConfigValue
            && d.presentation == Some(DiagnosticPresentation::DuplicateCanvasSize)),
        "expected DuplicateCanvasSize: {dup_diags:?}"
    );

    // Scene-level `canvas` reports SceneCanvasSize.
    let scene_source = "# Intro\nconfig { canvas: (640, 360) }\n";
    let scene_stmts = parse(scene_source);
    let Stmt::Scene { name, config, .. } = &scene_stmts[0] else {
        panic!("expected scene");
    };
    let diag = scene_canvas_diagnostic(&config[0], name)
        .expect("scene-level `canvas` should emit SceneCanvasSize");
    assert_eq!(diag.code, DiagnosticCode::InvalidConfigValue);
    assert_eq!(diag.presentation, Some(DiagnosticPresentation::SceneCanvasSize));
}

// ---------------------------------------------------------------------------
// R2.3: Double-quoted string interpolation
// ---------------------------------------------------------------------------

#[test]
fn string_interpolation_lowers_and_preserves_exclusions() {
    let source = r###"
let s1 = "View elevation {pitch}°"
let s2 = "{val:.1}"
let s3 = "{val:.2f}"
let s4 = "a = {{b}} + {c}"
let s5 = format("x={:.2}", v)
let s6 = "y = @amp{A} sin(@freq{k} x)"
let s7 = r#"{pitch}"#
let s8 = '{pitch}'
let s9 = "fn step() { state += 1; }"
let s10 = "only {{escaped}} braces"
let s11 = "nested {if ok { 1 } else { 2 }}!"
let s12 = "sum {a + b:.2}"
label: "Score: {n}"
"###;
    let stmts = parse(source);

    let let_val = |name: &str| -> &Expr {
        stmts
            .iter()
            .find_map(|s| match s {
                Stmt::LetDecl { name: n, value, .. } if n == name => Some(value),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing let {name}"))
    };

    let format_call = |template: &str, args: Vec<Expr>| -> Expr {
        let mut all = Vec::with_capacity(args.len() + 1);
        all.push(CallArgument::positional(Expr::Str(template.into())));
        all.extend(args.into_iter().map(CallArgument::positional));
        Expr::Call(Box::new(Expr::Ident("format".into())), all)
    };

    struct SpanScrubber;
    impl AstFolder for SpanScrubber {
        fn fold_expr(&mut self, expr: Expr) -> Expr {
            match expr {
                Expr::Call(callee, args) => Expr::Call(
                    Box::new(self.fold_expr(*callee)),
                    args.into_iter()
                        .map(|mut arg| {
                            arg.byte_span = None;
                            arg.value = self.fold_expr(arg.value);
                            arg
                        })
                        .collect(),
                ),
                other => walk_fold_expr(self, other),
            }
        }
    }
    let scrub = |expr: &Expr| SpanScrubber.fold_expr(expr.clone());

    assert_eq!(
        scrub(let_val("s1")),
        format_call("View elevation {}°", vec![Expr::Ident("pitch".into())])
    );
    assert_eq!(scrub(let_val("s2")), format_call("{:.1}", vec![Expr::Ident("val".into())]));
    assert_eq!(scrub(let_val("s3")), format_call("{:.2f}", vec![Expr::Ident("val".into())]));
    assert_eq!(
        scrub(let_val("s4")),
        format_call("a = {{b}} + {}", vec![Expr::Ident("c".into())])
    );
    assert_eq!(scrub(let_val("s5")), format_call("x={:.2}", vec![Expr::Ident("v".into())]));
    assert_eq!(let_val("s6"), &Expr::Str("y = @amp{A} sin(@freq{k} x)".into()));
    assert_eq!(let_val("s7"), &Expr::Str("{pitch}".into()));
    assert_eq!(let_val("s8"), &Expr::Str("{pitch}".into()));
    assert_eq!(let_val("s9"), &Expr::Str("fn step() { state += 1; }".into()));
    assert_eq!(let_val("s10"), &Expr::Str("only {escaped} braces".into()));
    assert!(matches!(
        let_val("s11"),
        Expr::Call(callee, args)
            if **callee == Expr::Ident("format".into())
                && args[0].value == Expr::Str("nested {}!".into())
                && matches!(args[1].value, Expr::Conditional(..))
    ));
    assert!(matches!(
        let_val("s12"),
        Expr::Call(callee, args)
            if **callee == Expr::Ident("format".into())
                && args[0].value == Expr::Str("sum {:.2}".into())
                && matches!(args[1].value, Expr::Binary(_, BinaryOp::Add, _))
    ));

    // Text shorthand `label: "Score: {n}"` also interpolates.
    let actor_text = stmts.iter().find_map(|s| match s {
        Stmt::ActorDecl { label, props, .. } if label == "label" => {
            props.iter().find(|p| p.name == "text").map(|p| scrub(&p.value))
        },
        _ => None,
    });
    assert_eq!(actor_text, Some(format_call("Score: {}", vec![Expr::Ident("n".into())])));

    // Formatter round-trip must preserve raw/escaped/interpolated AST identically.
    let formatted = format_stmts_raw(&stmts, 0, 2);
    let reparsed = parse(&formatted);
    assert_eq!(
        stmts.len(),
        reparsed.len(),
        "statement count drifted after formatting:\n{formatted}"
    );
    for name in [
        "s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11", "s12",
    ] {
        let reparsed_val = reparsed
            .iter()
            .find_map(|s| match s {
                Stmt::LetDecl { name: n, value, .. } if n == name => Some(value),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            scrub(let_val(name)),
            scrub(reparsed_val),
            "AST changed after formatting `{name}`:\n{formatted}"
        );
    }
    assert_format_roundtrip(source);
}

#[test]
fn match_string_patterns_are_not_interpolated() {
    let source = r#"
#0s
  match s {
    "{pitch}" => { a.opacity = 1 },
    _ => { a.opacity = 0 }
  }
"#;
    let stmts = parse(source);
    let Stmt::Keyframe { body, .. } = &stmts[0] else {
        panic!("expected keyframe");
    };
    assert!(matches!(
        &body[0],
        Stmt::Match { arms, .. }
            if matches!(&arms[0].0, animatix_syntax::ast::MatchPattern::Str(s) if s == "{pitch}")
    ));
}

#[test]
fn computed_keyframes_with_block_modifiers_and_play_shorthands_parse() {
    let source = r#"
let delay = 0.5s
#(delay) [1s, in_out]
  a.opacity = 1
#+(delay) [0.5s, out]
  a.opacity = 0.5
play Next [fade, 500ms, out]
play Final [fade, 300ms, ease: in]
# Next
# Final
"#;
    let stmts = parse(source);
    assert!(matches!(
        &stmts[1],
        Stmt::Keyframe {
            time: Time::Expression(expr),
            modifiers,
            ..
        } if **expr == Expr::Ident("delay".into()) && modifiers.len() == 2
    ));
    assert!(matches!(
        &stmts[2],
        Stmt::RelativeKeyframe {
            offset: Time::Expression(expr),
            modifiers,
            ..
        } if **expr == Expr::Ident("delay".into()) && modifiers.len() == 2
    ));
    assert!(matches!(
        &stmts[3],
        Stmt::Play {
            scene_name,
            transition: Some(t),
            ..
        } if scene_name == "Next" && t.id == "fade" && t.duration_ms == 500 && t.easing == Easing::EaseOut
    ));
    assert!(matches!(
        &stmts[4],
        Stmt::Play {
            scene_name,
            transition: Some(t),
            ..
        } if scene_name == "Final" && t.id == "fade" && t.duration_ms == 300 && t.easing == Easing::EaseIn
    ));
    assert_format_roundtrip(source);
}
