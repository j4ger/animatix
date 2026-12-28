use super::*;

pub(super) struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    issues: Vec<TokenIssue>,
    start_in_expr: bool,
}

impl<'a> Lexer<'a> {
    pub(super) fn new(src: &'a str) -> Self {
        Lexer {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            tokens: Vec::with_capacity(src.len() / 5),
            issues: Vec::new(),
            start_in_expr: false,
        }
    }

    pub(super) fn new_expr(src: &'a str) -> Self {
        Lexer {
            start_in_expr: true,
            ..Self::new(src)
        }
    }

    pub(super) fn run(mut self) -> (Vec<Token>, Vec<TokenIssue>) {
        while self.pos < self.bytes.len() {
            if self.skip_ws_and_comments() {
                continue;
            }
            let start = self.pos;
            let kind = self.lex_token();
            self.push(kind, start, self.pos);
        }
        (self.tokens, self.issues)
    }

    fn skip_ws_and_comments(&mut self) -> bool {
        let mut skipped = false;
        loop {
            // Whitespace
            while self.pos < self.bytes.len() && self.peek().is_ascii_whitespace() {
                self.pos += 1;
                skipped = true;
            }
            // Line comment
            if self.peek() == b'/' && self.peek_n(1) == b'/' {
                let start = self.pos;
                while self.pos < self.bytes.len() && self.peek() != b'\n' {
                    self.pos += 1;
                }
                let text = self.src[start + 2..self.pos].to_string();
                self.push(TokenKind::Comment(text), start, self.pos);
                skipped = true;
                continue;
            }
            break;
        }
        skipped
    }

    fn lex_token(&mut self) -> TokenKind {
        match self.peek() {
            // A lone `_` is the match wildcard; `_foo` and `__` are identifiers.
            b'_' if !self.peek_n(1).is_ascii_alphanumeric() && self.peek_n(1) != b'_' => {
                self.advance(TokenKind::Underscore)
            },
            b'r' if self.raw_string_end_delimiter().is_some() => self.lex_raw_string(),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => self.lex_ident_or_keyword(),
            b'0'..=b'9' => self.lex_number(),
            b'"' | b'\'' => self.lex_string(),
            _ => self.lex_operator_or_punct(),
        }
    }

    fn lex_ident_or_keyword(&mut self) -> TokenKind {
        let start = self.pos;
        self.consume_ident();
        let text = &self.src[start..self.pos];
        if text.eq_ignore_ascii_case("true") {
            TokenKind::Bool(true)
        } else if text.eq_ignore_ascii_case("false") {
            TokenKind::Bool(false)
        } else if text.eq_ignore_ascii_case("null") {
            TokenKind::Null
        } else if crate::builtins::KEYWORDS.contains(&text)
            || crate::builtins::RESERVED_KEYWORDS.contains(&text)
        {
            // Keep the type name Fn distinct from the lowercase fn keyword.
            TokenKind::Keyword(text.to_string())
        } else {
            TokenKind::Ident(text.to_string())
        }
    }

    fn consume_ident(&mut self) {
        if let Some(c) = self.peek_char() {
            if c.is_ascii_alphabetic() || c == '_' {
                self.pos += 1;
            } else {
                return;
            }
        } else {
            return;
        }
        while let Some(c) = self.peek_char() {
            if c.is_ascii_alphanumeric() || c == '_' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn lex_number(&mut self) -> TokenKind {
        let start = self.pos;
        while self.pos < self.bytes.len() && self.peek().is_ascii_digit() {
            self.pos += 1;
        }
        if self.peek() == b'.' && self.peek_n(1).is_ascii_digit() {
            self.pos += 1;
            while self.pos < self.bytes.len() && self.peek().is_ascii_digit() {
                self.pos += 1;
            }
        }
        let value: f64 = self.src[start..self.pos].parse().unwrap_or(0.0);

        // Time literal: number immediately followed by `s` or `ms`.
        if self.peek() == b'm' && self.peek_n(1) == b's' {
            self.pos += 2;
            return TokenKind::Time { value, ms: true };
        }
        if self.peek() == b's' {
            self.pos += 1;
            return TokenKind::Time { value, ms: false };
        }
        // Try beat suffix b after s and ms.
        if self.peek() == b'b' {
            self.pos += 1;
            return TokenKind::BeatTime { value };
        }
        // Percentage literal: number immediately followed by `%`.
        if self.peek() == b'%' {
            self.pos += 1;
            return TokenKind::Percent(value);
        }
        // Angle literal: number immediately followed by `deg` (not part of a longer identifier).
        if self.peek() == b'd'
            && self.peek_n(1) == b'e'
            && self.peek_n(2) == b'g'
            && !(self.peek_n(3).is_ascii_alphanumeric() || self.peek_n(3) == b'_')
        {
            self.pos += 3;
            return TokenKind::Angle(value);
        }
        TokenKind::Number(value)
    }

    fn lex_string(&mut self) -> TokenKind {
        let quote = self.peek();
        let open = self.pos;
        self.pos += 1; // opening quote
        let mut chunk_start = self.pos;
        let mut text = String::new();
        let mut terminated = false;
        while self.pos < self.bytes.len() {
            if self.peek() == quote {
                terminated = true;
                break;
            }
            if self.peek() == b'\\' {
                let next = self.peek_n(1);
                let decoded = match next {
                    b'n' => Some('\n'),
                    b'r' => Some('\r'),
                    b't' => Some('\t'),
                    b'\\' => Some('\\'),
                    value if value == quote => Some(char::from(quote)),
                    _ => None,
                };
                if let Some(character) = decoded {
                    text.push_str(&self.src[chunk_start..self.pos]);
                    text.push(character);
                    self.pos += 2;
                    chunk_start = self.pos;
                } else {
                    // A payload may use its own escapes (e.g. raw \$).
                    self.pos += 1;
                }
            } else if self.peek() == b'\n' {
                // Recover an unterminated literal at newline, not EOF.
                break;
            } else {
                self.pos += 1;
            }
        }
        text.push_str(&self.src[chunk_start..self.pos]);
        if terminated {
            self.pos += 1; // closing quote
        } else {
            self.issues.push(TokenIssue {
                kind: TokenIssueKind::UnterminatedString,
                span: crate::ast::ByteSpan {
                    start: open,
                    end: self.pos,
                },
            });
        }
        if quote == b'\'' {
            TokenKind::RawStr(text)
        } else {
            TokenKind::Str(text)
        }
    }

    fn raw_string_end_delimiter(&self) -> Option<usize> {
        let hashes = self.bytes[self.pos + 1..].iter().take_while(|&&b| b == b'#').count();
        (self.peek_n(hashes + 1) == b'"').then_some(hashes)
    }

    fn lex_raw_string(&mut self) -> TokenKind {
        let open = self.pos;
        let hashes = self.raw_string_end_delimiter().expect("raw string opener");
        let start = open + hashes + 2;
        let delimiter = format!("\"{}", "#".repeat(hashes));
        if let Some(length) = self.src[start..].find(&delimiter) {
            let end = start + length;
            self.pos = end + delimiter.len();
            TokenKind::RawStr(self.src[start..end].to_owned())
        } else {
            self.pos = self.bytes.len();
            self.issues.push(TokenIssue {
                kind: TokenIssueKind::UnterminatedString,
                span: crate::ast::ByteSpan {
                    start: open,
                    end: self.pos,
                },
            });
            TokenKind::RawStr(self.src[start..].to_owned())
        }
    }

    fn lex_operator_or_punct(&mut self) -> TokenKind {
        match self.peek() {
            b'(' => self.advance(TokenKind::LParen),
            b')' => self.advance(TokenKind::RParen),
            b'[' => self.advance(TokenKind::LBracket),
            b']' => self.advance(TokenKind::RBracket),
            b'{' => self.advance(TokenKind::LBrace),
            b'}' => self.advance(TokenKind::RBrace),
            b',' => self.advance(TokenKind::Comma),
            b'.' if self.peek_n(1) == b'.' && self.peek_n(2) == b'=' => {
                self.pos += 3;
                TokenKind::RangeInclusive
            },
            b'.' => self.advance(TokenKind::Dot),
            b':' if self.peek_n(1) == b':' => {
                self.pos += 2;
                TokenKind::ColonColon
            },
            b':' if self.peek_n(1) == b'=' => {
                self.pos += 2;
                TokenKind::ReactiveAssign
            },
            b':' => self.advance(TokenKind::Colon),
            b'=' if self.peek_n(1) == b'=' => {
                self.pos += 2;
                TokenKind::Eq
            },
            b'=' if self.peek_n(1) == b'>' => {
                self.pos += 2;
                TokenKind::Arrow
            },
            b'=' => self.advance(TokenKind::Assign),
            b'+' if self.peek_n(1) == b'=' => {
                self.pos += 2;
                TokenKind::PlusAssign
            },
            b'+' => self.advance(TokenKind::Plus),
            b'-' if self.peek_n(1) == b'>' => {
                self.pos += 2;
                TokenKind::ThinArrow
            },
            b'-' if self.peek_n(1) == b'=' => {
                self.pos += 2;
                TokenKind::MinusAssign
            },
            b'-' => self.advance(TokenKind::Minus),
            b'*' if self.peek_n(1) == b'=' => {
                self.pos += 2;
                TokenKind::StarAssign
            },
            b'*' => self.advance(TokenKind::Star),
            b'/' => self.advance(TokenKind::Slash),
            b'%' => self.advance(TokenKind::PercentOp),
            b'^' => self.advance(TokenKind::Caret),
            b'!' if self.peek_n(1) == b'=' => {
                self.pos += 2;
                TokenKind::Neq
            },
            b'!' => self.advance(TokenKind::Not),
            b'<' if self.peek_n(1) == b'=' => {
                self.pos += 2;
                TokenKind::Le
            },
            b'<' => self.advance(TokenKind::Lt),
            b'>' if self.peek_n(1) == b'=' => {
                self.pos += 2;
                TokenKind::Ge
            },
            b'>' => self.advance(TokenKind::Gt),
            b'&' if self.peek_n(1) == b'&' => {
                self.pos += 2;
                TokenKind::And
            },
            b'&' => self.advance(TokenKind::Amp),
            b'|' if self.peek_n(1) == b'|' => {
                self.pos += 2;
                TokenKind::Or
            },
            b'|' => self.advance(TokenKind::Pipe),
            b'#' => self.lex_hash_or_hex_color(),
            b'@' if self.peek_n(1) == b's'
                && self.peek_n(2) == b'l'
                && self.peek_n(3) == b'o'
                && self.peek_n(4) == b't' =>
            {
                self.pos += 5;
                TokenKind::AtSlot
            },
            b'@' => self.advance(TokenKind::At),
            b'$' if self.peek_n(1) == b'$' => self.lex_math(),
            b'_' => self.advance(TokenKind::Underscore),
            _ => {
                // Unknown byte: recover by consuming one full UTF-8 character.
                let start = self.pos;
                if let Some(c) = self.peek_char() {
                    self.pos += c.len_utf8();
                } else {
                    self.pos += 1;
                }
                TokenKind::Ident(self.src[start..self.pos].to_string())
            },
        }
    }

    fn lex_hash_or_hex_color(&mut self) -> TokenKind {
        if self.is_hex_color_expr_context() {
            let hex_start = self.pos + 1;
            let mut hex_end = hex_start;
            while hex_end < self.bytes.len() && self.bytes[hex_end].is_ascii_hexdigit() {
                hex_end += 1;
            }
            let hex_len = hex_end - hex_start;
            let after = self.bytes.get(hex_end).copied().unwrap_or(0);
            let followed_by_disqualifier =
                after.is_ascii_alphanumeric() || matches!(after, b'_' | b'@' | b'[');
            if matches!(hex_len, 3 | 4 | 6 | 8) && !followed_by_disqualifier {
                let digits = self.src[hex_start..hex_end].to_owned();
                self.pos = hex_end;
                return TokenKind::HexColor(digits);
            }
        }
        self.advance(TokenKind::Hash)
    }

    fn is_hex_color_expr_context(&self) -> bool {
        let mut code = self
            .tokens
            .iter()
            .rev()
            .filter(|t| !matches!(t.kind, TokenKind::Comment(_)))
            .map(|t| &t.kind);
        let Some(prev) = code.next() else {
            return self.start_in_expr;
        };
        match prev {
            TokenKind::Colon
            | TokenKind::Assign
            | TokenKind::PlusAssign
            | TokenKind::MinusAssign
            | TokenKind::StarAssign
            | TokenKind::ReactiveAssign
            | TokenKind::LParen
            | TokenKind::Comma
            | TokenKind::Arrow
            | TokenKind::LBracket
            | TokenKind::Plus
            | TokenKind::Minus
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::PercentOp
            | TokenKind::Caret
            | TokenKind::Eq
            | TokenKind::Neq
            | TokenKind::Lt
            | TokenKind::Gt
            | TokenKind::Le
            | TokenKind::Ge
            | TokenKind::And
            | TokenKind::Or
            | TokenKind::Not => true,
            TokenKind::Keyword(k) if matches!(k.as_str(), "return" | "if" | "else") => true,
            TokenKind::LBrace => match code.next() {
                Some(TokenKind::Hash) => false,
                Some(TokenKind::Keyword(k))
                    if matches!(k.as_str(), "sequence" | "stagger" | "evolve") =>
                {
                    false
                },
                Some(TokenKind::RBracket) => !self.block_modifier_close(),
                _ => true,
            },
            _ => false,
        }
    }

    /// Whether the bracket pair immediately preceding expression position closes
    /// a `stagger[...] {` or `evolve[...] {` modifier rather than an ordinary index expression.
    fn block_modifier_close(&self) -> bool {
        let mut depth = 0usize;
        let mut closed = false;
        for kind in self
            .tokens
            .iter()
            .rev()
            .filter(|t| !matches!(t.kind, TokenKind::Comment(_)))
            .map(|t| &t.kind)
        {
            if closed {
                return matches!(kind, TokenKind::Keyword(k) if matches!(k.as_str(), "stagger" | "evolve"));
            }
            match kind {
                TokenKind::RBracket => depth += 1,
                TokenKind::LBracket => {
                    depth = depth.saturating_sub(1);
                    closed = depth == 0;
                },
                _ => {},
            }
        }
        false
    }

    fn advance(&mut self, kind: TokenKind) -> TokenKind {
        self.pos += 1;
        kind
    }

    /// Lex a trimmed `$$ ... $$` math body without delimiters. Recover at
    /// EOF if the closing delimiter is absent.
    fn lex_math(&mut self) -> TokenKind {
        let start = self.pos;
        self.pos += 2; // opening `$$`
        let content_start = self.pos;
        let mut closed = false;
        while self.pos + 1 < self.bytes.len() {
            if self.peek() == b'$' && self.peek_n(1) == b'$' {
                closed = true;
                break;
            }
            self.pos += 1;
        }
        if !closed {
            self.pos = self.bytes.len();
            self.issues.push(TokenIssue {
                kind: TokenIssueKind::UnterminatedMath,
                span: ByteSpan {
                    start,
                    end: self.pos,
                },
            });
        }
        let content = self.src[content_start..self.pos].trim().to_string();
        if closed {
            self.pos += 2; // closing `$$`
        }
        TokenKind::Math(content)
    }

    fn push(&mut self, kind: TokenKind, start: usize, end: usize) {
        self.tokens.push(Token {
            kind,
            span: ByteSpan { start, end },
        });
    }

    fn peek(&self) -> u8 {
        if self.pos < self.bytes.len() {
            self.bytes[self.pos]
        } else {
            0
        }
    }

    fn peek_n(&self, n: usize) -> u8 {
        let idx = self.pos + n;
        if idx < self.bytes.len() {
            self.bytes[idx]
        } else {
            0
        }
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }
}

/// Whether `tokens` ends with `[...]` immediately following a `stagger` keyword.
/// Tokenize in source order without whitespace or an explicit EOF token.
/// Recover unrecognized runs as [`TokenKind::Ident`].
pub fn tokenize(source: &str) -> Vec<Token> {
    Lexer::new(source).run().0
}

/// Tokenize a standalone expression snippet (e.g. inside string interpolation),
/// treating index 0 as expression position so leading `#RGB`/`#RRGGBB` lex as hex colors.
pub(crate) fn tokenize_expr_with_issues(source: &str) -> (Vec<Token>, Vec<TokenIssue>) {
    Lexer::new_expr(source).run()
}
