//! Pure AsciiMath lexer: tokens, delimiter/command descriptors, and character scanner.

use animatix_core::error::RenderError;

use super::ast::{AccentKind, MathClass, MathNode, MathStyleOverride, MathVariant};
use super::symbols::{PUNCT_SYMBOL_KEYS, SymbolSpec, classify_unicode_char, lookup_symbol};

/// Paired math delimiter kinds recognized by the lexer and parser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Delim {
    Paren,
    Bracket,
    Brace,
    Invisible,
    Angle,
    DoubleAngle,
    Bar,
    DoubleBar,
    TermBrace,
}

impl Delim {
    /// Returns `(rendered_left_char, open_label, close_label)` for diagnostics and AST nodes.
    pub(crate) fn info(self) -> (Option<char>, &'static str, &'static str) {
        match self {
            Self::Paren => (Some('('), "'('", "')'"),
            Self::Bracket => (Some('['), "'['", "']'"),
            Self::Brace | Self::TermBrace => (Some('{'), "'{'", "'}'"),
            Self::Invisible => (None, "'{:'", "':}'"),
            Self::Angle => (Some('⟨'), "'(:'", "':)'"),
            Self::DoubleAngle => (Some('⟨'), "'<<'", "'>>'"),
            Self::Bar => (Some('|'), "'|'", "'|'"),
            Self::DoubleBar => (Some('‖'), "'||'", "'||'"),
        }
    }
}

/// Built-in AsciiMath prefix commands recognized during tokenization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cmd {
    Frac,
    Binom,
    Sqrt,
    Root,
    Fence(char, char),
    Accent(AccentKind),
    Styled(MathVariant),
    StyleOverride {
        style: Option<MathStyleOverride>,
        limits: Option<bool>,
    },
    Overbrace,
    Underbrace,
    Overset,
    Underset,
    Text,
    Color,
    Mat,
    BMat,
    VMat,
    Cases,
    Aligned,
}

fn match_command(ident: &str) -> Option<(Cmd, &'static str)> {
    Some(match ident {
        "frac" => (Cmd::Frac, "frac"),
        "binom" => (Cmd::Binom, "binom"),
        "sqrt" => (Cmd::Sqrt, "sqrt"),
        "root" => (Cmd::Root, "root"),
        "abs" => (Cmd::Fence('|', '|'), "abs"),
        "norm" => (Cmd::Fence('‖', '‖'), "norm"),
        "floor" => (Cmd::Fence('⌊', '⌋'), "floor"),
        "ceil" => (Cmd::Fence('⌈', '⌉'), "ceil"),
        "hat" => (Cmd::Accent(AccentKind::Hat), "hat"),
        "bar" => (Cmd::Accent(AccentKind::Bar), "bar"),
        "vec" => (Cmd::Accent(AccentKind::Vec), "vec"),
        "dot" => (Cmd::Accent(AccentKind::Dot), "dot"),
        "ddot" => (Cmd::Accent(AccentKind::DDot), "ddot"),
        "tilde" => (Cmd::Accent(AccentKind::Tilde), "tilde"),
        "ul" | "underline" => (Cmd::Accent(AccentKind::Underline), "underline"),
        "overline" => (Cmd::Accent(AccentKind::Overline), "overline"),
        "widehat" => (Cmd::Accent(AccentKind::WideHat), "widehat"),
        "widetilde" => (Cmd::Accent(AccentKind::WideTilde), "widetilde"),
        "overrightarrow" => (Cmd::Accent(AccentKind::OverRightArrow), "overrightarrow"),
        "cancel" => (Cmd::Accent(AccentKind::Cancel), "cancel"),
        "overbrace" => (Cmd::Overbrace, "overbrace"),
        "underbrace" => (Cmd::Underbrace, "underbrace"),
        "overset" => (Cmd::Overset, "overset"),
        "underset" => (Cmd::Underset, "underset"),
        "bb" | "bbb" => (Cmd::Styled(MathVariant::Blackboard), "bb"),
        "bf" | "bold" => (Cmd::Styled(MathVariant::Bold), "bf"),
        "rm" => (Cmd::Styled(MathVariant::Upright), "rm"),
        "it" => (Cmd::Styled(MathVariant::Italic), "it"),
        "sf" => (Cmd::Styled(MathVariant::Sans), "sf"),
        "tt" => (Cmd::Styled(MathVariant::Mono), "tt"),
        "display" => (
            Cmd::StyleOverride {
                style: Some(MathStyleOverride::Display),
                limits: None,
            },
            "display",
        ),
        "inline" => (
            Cmd::StyleOverride {
                style: Some(MathStyleOverride::Text),
                limits: None,
            },
            "inline",
        ),
        "limits" => (
            Cmd::StyleOverride {
                style: None,
                limits: Some(true),
            },
            "limits",
        ),
        "nolimits" => (
            Cmd::StyleOverride {
                style: None,
                limits: Some(false),
            },
            "nolimits",
        ),
        "scripts" => (
            Cmd::StyleOverride {
                style: None,
                limits: Some(false),
            },
            "scripts",
        ),
        "text" => (Cmd::Text, "text"),
        "color" => (Cmd::Color, "color"),
        "mat" => (Cmd::Mat, "mat"),
        "bmat" => (Cmd::BMat, "bmat"),
        "vmat" => (Cmd::VMat, "vmat"),
        "cases" => (Cmd::Cases, "cases"),
        "aligned" => (Cmd::Aligned, "aligned"),
        _ => return None,
    })
}

/// Token classification emitted by the AsciiMath lexer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MathToken {
    Atom(MathNode),
    Cmd(Cmd, &'static str),
    TermStart(String),
    Open(Delim),
    Close(Delim),
    DoubleGt,
    Bar,
    DoubleBar,
    RowBreak,
    AlignTab,
    Underscore,
    Caret,
    Slash,
    Plus,
    Minus,
    Bang,
}

/// Positioned lexer token with leading-whitespace tracking for postfix disambiguation.
#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub(crate) kind: MathToken,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) preceded_by_space: bool,
}

/// Construct a `RenderError::TextCompilation` error for math lexing/parsing.
pub(crate) fn err(msg: impl Into<String>) -> RenderError {
    RenderError::TextCompilation(msg.into())
}

/// Construct a `MathNode::Symbol` leaf node.
pub(crate) fn make_symbol(
    text: impl Into<String>,
    class: MathClass,
    variant: MathVariant,
    is_big_op: bool,
    limits: bool,
) -> MathNode {
    MathNode::Symbol {
        text: text.into(),
        class,
        variant,
        is_big_op,
        limits,
    }
}

fn spec_atom(spec: SymbolSpec) -> MathToken {
    MathToken::Atom(make_symbol(spec.text, spec.class, spec.variant, spec.is_big_op, spec.limits))
}

fn scan_quoted_string(input: &str, quote_start: usize) -> Result<(String, usize), RenderError> {
    let mut out = String::new();
    let mut chars = input[quote_start + 1..].char_indices();
    while let Some((off, ch)) = chars.next() {
        match ch {
            '"' => return Ok((out, quote_start + 1 + off + 1)),
            '\\' => match chars.next() {
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, other)) => {
                    out.push('\\');
                    out.push(other);
                },
                None => return Err(err("unclosed string literal in math expression")),
            },
            other => out.push(other),
        }
    }
    Err(err("unclosed string literal in math expression"))
}

fn scan_raw_paren_text(input: &str, open_paren: usize) -> Result<(String, usize), RenderError> {
    let mut depth = 1usize;
    for (off, ch) in input[open_paren + 1..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let s = open_paren + 1;
                    return Ok((input[s..s + off].to_string(), s + off + 1));
                }
            },
            _ => {},
        }
    }
    Err(err("unclosed 'text(...)' in math expression"))
}

fn scan_punct_symbol(rest: &str) -> Option<(MathToken, usize)> {
    const DELIMS: &[(&str, MathToken)] = &[
        ("(:", MathToken::Open(Delim::Angle)),
        (":)", MathToken::Close(Delim::Angle)),
        ("{:", MathToken::Open(Delim::Invisible)),
        (":}", MathToken::Close(Delim::Invisible)),
        ("<<", MathToken::Open(Delim::DoubleAngle)),
        (">>", MathToken::DoubleGt),
        ("||", MathToken::DoubleBar),
    ];
    for (pat, kind) in DELIMS {
        if rest.starts_with(pat) {
            return Some((kind.clone(), pat.len()));
        }
    }
    for pat in PUNCT_SYMBOL_KEYS {
        if rest.starts_with(pat) {
            return lookup_symbol(pat).map(|spec| (spec_atom(spec), pat.len()));
        }
    }
    for pat in ["ox", "!in"] {
        if rest.starts_with(pat)
            && !rest[pat.len()..].chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        {
            return lookup_symbol(pat).map(|spec| (spec_atom(spec), pat.len()));
        }
    }
    None
}

fn scan_single_char(ch: char) -> MathToken {
    match ch {
        '(' => MathToken::Open(Delim::Paren),
        ')' => MathToken::Close(Delim::Paren),
        '[' => MathToken::Open(Delim::Bracket),
        ']' => MathToken::Close(Delim::Bracket),
        '{' => MathToken::Open(Delim::Brace),
        '}' => MathToken::Close(Delim::Brace),
        '⟨' => MathToken::Open(Delim::Angle),
        '⟩' => MathToken::Close(Delim::Angle),
        '‖' => MathToken::DoubleBar,
        '−' | '-' => MathToken::Minus,
        '|' => MathToken::Bar,
        '&' => MathToken::AlignTab,
        '_' => MathToken::Underscore,
        '^' => MathToken::Caret,
        '/' => MathToken::Slash,
        '+' => MathToken::Plus,
        '!' => MathToken::Bang,
        ',' | ';' => {
            MathToken::Atom(make_symbol(ch, MathClass::Punct, MathVariant::Normal, false, false))
        },
        ':' => MathToken::Atom(make_symbol(":", MathClass::Rel, MathVariant::Normal, false, false)),
        '.' => MathToken::Atom(make_symbol(".", MathClass::Ord, MathVariant::Normal, false, false)),
        '=' | '<' | '>' | '*' | '~' | '\'' => {
            let mut buf = [0u8; 4];
            spec_atom(lookup_symbol(ch.encode_utf8(&mut buf)).expect("single-char symbol"))
        },
        c if c.is_ascii() => {
            MathToken::Atom(make_symbol(c, MathClass::Ord, MathVariant::Normal, false, false))
        },
        c => {
            let (class, variant, is_big_op, limits) = classify_unicode_char(c);
            MathToken::Atom(make_symbol(c, class, variant, is_big_op, limits))
        },
    }
}

fn scan_number(input: &str, start: usize) -> usize {
    let bytes = input.as_bytes();
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end + 1 < bytes.len() && bytes[end] == b'.' && bytes[end + 1].is_ascii_digit() {
        end += 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
    }
    end
}

struct Lexer<'a> {
    input: &'a str,
    pos: usize,
    had_space: bool,
    tokens: Vec<Token>,
}

impl<'a> Lexer<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            pos: 0,
            had_space: false,
            tokens: Vec::new(),
        }
    }

    fn push(&mut self, kind: MathToken, start: usize, end: usize, prev_space: bool) {
        self.tokens.push(Token {
            kind,
            start,
            end,
            preceded_by_space: prev_space,
        });
    }

    fn scan_term_start(&mut self, prev_space: bool) -> Result<(), RenderError> {
        let ns = self.pos + 1;
        let bytes = self.input.as_bytes();
        let mut end = ns;
        while end < bytes.len()
            && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b'-'))
        {
            end += 1;
        }
        if end == ns {
            return Err(err("Math term name after '@' must not be empty"));
        }
        self.push(MathToken::TermStart(self.input[ns..end].to_string()), self.pos, end, prev_space);
        self.pos = end;
        Ok(())
    }

    fn scan_alpha(&mut self, prev_space: bool) -> Result<(), RenderError> {
        let start = self.pos;
        let bytes = self.input.as_bytes();
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
            end += 1;
        }
        let ident = &self.input[start..end];
        if let Some((cmd, cmd_name)) = match_command(ident) {
            if cmd == Cmd::Text {
                let mut ws = end;
                while ws < self.input.len()
                    && self.input[ws..].chars().next().is_some_and(char::is_whitespace)
                {
                    ws += self.input[ws..].chars().next().map_or(0, char::len_utf8);
                }
                if bytes.get(ws) == Some(&b'(') {
                    let (raw, next_i) = scan_raw_paren_text(self.input, ws)?;
                    self.push(MathToken::Atom(MathNode::Text(raw)), start, next_i, prev_space);
                    self.pos = next_i;
                    return Ok(());
                }
            }
            self.push(MathToken::Cmd(cmd, cmd_name), start, end, prev_space);
            self.pos = end;
            return Ok(());
        }
        if let Some(space) = match ident {
            "quad" => Some(18),
            "qquad" => Some(36),
            _ => None,
        } {
            self.push(MathToken::Atom(MathNode::Space(space)), start, end, prev_space);
            self.pos = end;
            return Ok(());
        }
        if let Some(spec) = lookup_symbol(ident) {
            self.push(spec_atom(spec), start, end, prev_space);
            self.pos = end;
            return Ok(());
        }
        for (idx, ch) in ident.char_indices() {
            let cs = start + idx;
            let kind =
                MathToken::Atom(make_symbol(ch, MathClass::Ord, MathVariant::Italic, false, false));
            self.push(kind, cs, cs + 1, idx == 0 && prev_space);
        }
        self.pos = end;
        Ok(())
    }

    fn scan_all(mut self) -> Result<Vec<Token>, RenderError> {
        while self.pos < self.input.len() {
            let ch = self.input[self.pos..].chars().next().expect("non-empty slice");
            if ch.is_whitespace() {
                self.had_space = true;
                self.pos += ch.len_utf8();
                continue;
            }
            let prev = std::mem::take(&mut self.had_space);
            if ch == '@' {
                self.scan_term_start(prev)?;
            } else if ch == '"' {
                let (text, next_i) = scan_quoted_string(self.input, self.pos)?;
                self.push(MathToken::Atom(MathNode::Text(text)), self.pos, next_i, prev);
                self.pos = next_i;
            } else if ch == '\\' {
                let rest = &self.input[self.pos..];
                if rest.starts_with(r"\\") {
                    self.push(MathToken::RowBreak, self.pos, self.pos + 2, prev);
                    self.pos += 2;
                } else if let Some(space) = scan_backslash_space(rest) {
                    self.push(
                        MathToken::Atom(MathNode::Space(space)),
                        self.pos,
                        self.pos + 2,
                        prev,
                    );
                    self.pos += 2;
                } else if self
                    .input
                    .as_bytes()
                    .get(self.pos + 1)
                    .is_some_and(|b| b.is_ascii_alphabetic())
                {
                    return Err(reject_latex_command(self.input, self.pos));
                } else {
                    let end = self.pos + 1;
                    self.push(scan_single_char('\\'), self.pos, end, prev);
                    self.pos = end;
                }
            } else if let Some((kind, len)) = scan_punct_symbol(&self.input[self.pos..]) {
                self.push(kind, self.pos, self.pos + len, prev);
                self.pos += len;
            } else if ch.is_ascii_digit()
                || (ch == '.'
                    && self.input[self.pos + 1..]
                        .chars()
                        .next()
                        .is_some_and(|n| n.is_ascii_digit()))
            {
                let end = scan_number(self.input, self.pos);
                self.push(
                    MathToken::Atom(MathNode::Number(self.input[self.pos..end].to_string())),
                    self.pos,
                    end,
                    prev,
                );
                self.pos = end;
            } else if ch.is_ascii_alphabetic() {
                self.scan_alpha(prev)?;
            } else {
                let end = self.pos + ch.len_utf8();
                self.push(scan_single_char(ch), self.pos, end, prev);
                self.pos = end;
            }
        }
        Ok(self.tokens)
    }
}

/// Tokenize an AsciiMath expression into positioned `Token`s.
pub(crate) fn tokenize(input: &str) -> Result<Vec<Token>, RenderError> {
    Lexer::new(input).scan_all()
}

fn scan_backslash_space(rest: &str) -> Option<i16> {
    if rest.starts_with(r"\,") {
        Some(3)
    } else if rest.starts_with(r"\:") {
        Some(4)
    } else if rest.starts_with(r"\;") {
        Some(5)
    } else if rest.starts_with(r"\!") {
        Some(-3)
    } else {
        None
    }
}

fn reject_latex_command(input: &str, slash_start: usize) -> RenderError {
    let bytes = input.as_bytes();
    let mut end = slash_start + 1;
    while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
        end += 1;
    }
    let ident = &input[slash_start + 1..end];
    let message = if let Some(replacement) = latex_command_replacement(ident) {
        format!(
            "LaTeX command '\\{ident}' is not valid in Animatix Math. Use AsciiMath spelling instead: {replacement}."
        )
    } else if lookup_symbol(ident).is_some() {
        format!(
            "LaTeX command '\\{ident}' is not valid in Animatix Math. Animatix uses AsciiMath (not LaTeX); write '{{{ident}}}' without the leading backslash."
        )
    } else {
        format!(
            "LaTeX command '\\{ident}' is not valid in Animatix Math. Animatix uses AsciiMath (not LaTeX); write '{ident}' without the backslash or use AsciiMath syntax."
        )
    };
    err(message)
}

fn latex_command_replacement(ident: &str) -> Option<&'static str> {
    Some(match ident {
        "frac" => "frac(a, b) or 'a / b'",
        "lim" => "lim_(x->0)",
        "to" | "rightarrow" => "->",
        "leftarrow" => "<-",
        "leftrightarrow" => "<->",
        "Rightarrow" | "implies" => "=>",
        "Leftrightarrow" | "iff" => "<=>",
        "sqrt" => "sqrt(x) or 'root(n)(x)'",
        "sum" => "sum",
        "prod" => "prod",
        "int" => "int",
        "cdot" => "cdot or '*'",
        "times" => "xx",
        "div" => "-:",
        "pm" => "+-",
        "infty" => "oo",
        "approx" => "~~",
        "neq" | "ne" => "!=",
        "leq" | "le" => "<=",
        "geq" | "ge" => ">=",
        "partial" => "del",
        "nabla" => "grad",
        "in" => "in",
        "notin" => "!in",
        "subset" => "sub",
        "subseteq" => "sube",
        "cup" => "uu",
        "cap" => "nn",
        "mathbb" => "bb(...)",
        "mathbf" | "textbf" => "bf(...)",
        "mathrm" | "textrm" => "rm(...)",
        "text" => "text(...) or \"...\"",
        "left" | "right" => {
            "omit '\\left' / '\\right' and use plain '(...)', '[...]', or '{: ... :}'"
        },
        _ => return None,
    })
}
