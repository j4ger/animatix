use super::*;

#[test]
fn unterminated_string_is_reported_and_does_not_cross_newlines() {
    let source = "a: Text, text: \"oops\nb: Text, text: \"fine\"\n";
    let (tokens, issues) = tokenize_with_issues(source);

    assert_eq!(issues.len(), 1, "one unterminated literal: {issues:?}");
    assert_eq!(issues[0].kind, TokenIssueKind::UnterminatedString);
    // The issue span starts at the opening quote on line 0.
    assert_eq!(issues[0].span.start, source.find('"').unwrap());

    // The newline ends the malformed literal, so line 1 still lexes as its
    // own statement rather than being swallowed into the string.
    let idents: Vec<&str> = tokens
        .iter()
        .filter_map(|t| match &t.kind {
            TokenKind::Ident(name) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert!(idents.contains(&"a"), "first statement present: {idents:?}");
    assert!(idents.contains(&"b"), "second statement survives: {idents:?}");
}

#[test]
fn terminated_string_reports_no_issue() {
    let (_, issues) = tokenize_with_issues("a: Text, text: \"fine\"\n");
    assert!(issues.is_empty(), "well-formed source has no issues: {issues:?}");
}

#[test]
fn escaped_quote_does_not_end_the_literal() {
    let (tokens, issues) = tokenize_with_issues("a: Text, text: \"say \\\"hi\\\"\"\n");
    assert!(issues.is_empty(), "escaped quotes are fine: {issues:?}");
    assert!(
        tokens.iter().any(|t| matches!(&t.kind, TokenKind::Str(s) if s.contains("say"))),
        "the literal is one token: {tokens:?}"
    );
}

#[test]
fn tokenizes_keywords_identifiers_and_literals() {
    let tokens = tokenize("config { let x = 42 }");
    let kinds: Vec<TokenKind> = tokens.into_iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TokenKind::Keyword("config".into()),
            TokenKind::LBrace,
            TokenKind::Keyword("let".into()),
            TokenKind::Ident("x".into()),
            TokenKind::Assign,
            TokenKind::Number(42.0),
            TokenKind::RBrace,
        ]
    );
}

#[test]
fn tokenizes_time_percent_and_strings() {
    let tokens = tokenize(r#"2.5s 500ms 50% "hi" true false null"#);
    let kinds: Vec<TokenKind> = tokens.into_iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TokenKind::Time {
                value: 2.5,
                ms: false
            },
            TokenKind::Time {
                value: 500.0,
                ms: true
            },
            TokenKind::Percent(50.0),
            TokenKind::Str("hi".into()),
            TokenKind::Bool(true),
            TokenKind::Bool(false),
            TokenKind::Null,
        ]
    );
}

#[test]
fn hyphens_separate_identifiers_and_are_never_part_of_a_name() {
    let tokens = tokenize("fade-in move_to a - b");
    let idents: Vec<String> = tokens
        .iter()
        .filter_map(|t| match &t.kind {
            TokenKind::Ident(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(idents, vec!["fade", "move_to", "a", "b"]);
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Minus));
}

#[test]
fn tokenizes_operators_and_punct() {
    let tokens = tokenize(":= => == != <= >= && || ..= :: @ @slot _");
    let kinds: Vec<TokenKind> = tokens.into_iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TokenKind::ReactiveAssign,
            TokenKind::Arrow,
            TokenKind::Eq,
            TokenKind::Neq,
            TokenKind::Le,
            TokenKind::Ge,
            TokenKind::And,
            TokenKind::Or,
            TokenKind::RangeInclusive,
            TokenKind::ColonColon,
            TokenKind::At,
            TokenKind::AtSlot,
            TokenKind::Underscore,
        ]
    );
}

#[test]
fn tokenizes_compound_assignment_operators() {
    let tokens = tokenize("a += 1 b -= 2 c *= 3");
    let kinds: Vec<TokenKind> = tokens.into_iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TokenKind::Ident("a".into()),
            TokenKind::PlusAssign,
            TokenKind::Number(1.0),
            TokenKind::Ident("b".into()),
            TokenKind::MinusAssign,
            TokenKind::Number(2.0),
            TokenKind::Ident("c".into()),
            TokenKind::StarAssign,
            TokenKind::Number(3.0),
        ]
    );
}

#[test]
fn thin_arrow_keeps_priority_over_minus_assign() {
    let tokens = tokenize("-> -= + += -");
    let kinds: Vec<TokenKind> = tokens.into_iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TokenKind::ThinArrow,
            TokenKind::MinusAssign,
            TokenKind::Plus,
            TokenKind::PlusAssign,
            TokenKind::Minus,
        ],
        "the two-byte operators must not be split into unary +/- and `=`"
    );
}

#[test]
fn hex_color_is_lexed_after_compound_assignment() {
    let tokens = tokenize("tint += #fff");
    let kinds: Vec<TokenKind> = tokens.into_iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TokenKind::Ident("tint".into()),
            TokenKind::PlusAssign,
            TokenKind::HexColor("fff".into()),
        ]
    );
}

#[test]
fn tokenizes_math_shorthand() {
    let tokens = tokenize("$$ x^2 + y^2 $$");
    assert_eq!(tokens[0].kind, TokenKind::Math("x^2 + y^2".to_string()));
}

#[test]
fn tokenizes_multibyte_without_panicking() {
    let tokens = tokenize("box: Rect, size你: (100, 100)");
    assert!(tokens.iter().any(|t| matches!(&t.kind, TokenKind::Ident(s) if s == "你")));
}

#[test]
fn skips_comments() {
    let tokens = tokenize("// hi\nlet x = 1 // tail");
    assert!(matches!(tokens[0].kind, TokenKind::Comment(_)));
    assert!(matches!(tokens.last().unwrap().kind, TokenKind::Comment(_)));
}

#[cfg(test)]
mod line_index_tests {
    use super::*;

    #[test]
    fn utf16_columns_count_code_units() {
        let idx = LineIndex::new("a你b\ncd");
        // '你' is 3 bytes and one UTF-16 code unit.
        assert_eq!(idx.byte_to_line_col_utf16("a你".len()), (0, 2));
        assert_eq!(idx.byte_to_line_col_utf16("a你b\n".len()), (1, 0));
    }

    #[test]
    fn utf16_line_col_to_byte_counts_surrogate_pairs() {
        // '😀' is four UTF-8 bytes but two UTF-16 code units.
        let source = "a😀b\nc😀d";
        let b_byte = "a😀".len();
        assert_eq!(line_col_to_byte_utf16(source, 0, 3), b_byte);
        assert_eq!(line_col_to_byte(source, 0, 2), b_byte, "char columns differ");

        let idx = LineIndex::new(source);
        assert_eq!(idx.line_col_to_byte_utf16(0, 3), b_byte);
        assert_eq!(idx.line_col_to_byte_utf16(1, 3), source.len() - 1);
        // A position inside the surrogate pair resolves after the character.
        assert_eq!(idx.line_col_to_byte_utf16(0, 2), b_byte);
        // A column past the line end clamps to that line's end, not EOF.
        assert_eq!(line_col_to_byte_utf16(source, 0, 100), "a😀b".len());
        assert_eq!(idx.line_col_to_byte_utf16(0, 100), "a😀b".len());
    }
}

#[test]
fn unclosed_math_block_handles_utf8_and_ascii_eof_without_panic() {
    let tokens_utf8 = tokenize("$$中");
    assert_eq!(tokens_utf8.len(), 1);
    assert_eq!(tokens_utf8[0].kind, TokenKind::Math("中".into()));

    let tokens_ascii = tokenize("$$abc");
    assert_eq!(tokens_ascii.len(), 1);
    assert_eq!(tokens_ascii[0].kind, TokenKind::Math("abc".into()));
}

#[test]
fn lexes_angle_deg_literals_with_identifier_boundary() {
    let tokens = tokenize("45deg 12.5deg 45degree");
    assert_eq!(tokens[0].kind, TokenKind::Angle(45.0));
    assert_eq!(tokens[1].kind, TokenKind::Angle(12.5));
    // `45degree` must not split into `45deg` + `ree`
    assert_eq!(tokens[2].kind, TokenKind::Number(45.0));
    assert_eq!(tokens[3].kind, TokenKind::Ident("degree".into()));
}
