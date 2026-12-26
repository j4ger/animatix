//! Pure AsciiMath recursive-descent parser.

use std::collections::HashSet;

use animatix_core::error::RenderError;

use super::ast::{MathClass, MathNode, MathVariant};
use super::lexer::{Cmd, Delim, MathToken, Token, err, make_symbol, tokenize};
use super::parser_composite::try_into_tuple_matrix;
use super::symbols::parse_math_color;

pub(super) fn simplify_row(mut items: Vec<MathNode>) -> MathNode {
    if items.len() == 1 {
        items.pop().expect("len == 1")
    } else {
        MathNode::Row(items)
    }
}

fn strip_outer_parens(node: MathNode) -> MathNode {
    match node {
        MathNode::Delimited {
            left: Some('('),
            body,
            right: Some(')'),
        } => *body,
        other => other,
    }
}

fn brace_grouping_guidance() -> &'static str {
    " (AsciiMath uses '(...)' for invisible grouping; '{...}' is only for visible set braces or '@name{...}' term highlights)"
}

fn is_closing_position(items: &[MathNode]) -> bool {
    let last = items.iter().rev().find(|n| !matches!(n, MathNode::Space(_)));
    match last {
        None => false,
        Some(MathNode::Symbol { class, .. }) => !matches!(
            class,
            MathClass::Bin | MathClass::Rel | MathClass::Op | MathClass::Punct | MathClass::Open
        ),
        Some(_) => true,
    }
}

const MAX_MATH_DEPTH: usize = 128;

fn attach_right_script(
    mut base: MathNode,
    is_sup: bool,
    arg: MathNode,
) -> Result<MathNode, RenderError> {
    let mut cur = &mut base;
    let mut depth = 0usize;
    loop {
        if depth >= MAX_MATH_DEPTH {
            return Err(err("math expression nesting depth exceeded"));
        }
        depth += 1;
        match cur {
            MathNode::Scripts { sub, sup, .. } => {
                let slot = if is_sup { sup } else { sub };
                if slot.is_none() {
                    *slot = Some(Box::new(arg));
                    return Ok(base);
                }
                cur = slot.as_deref_mut().expect("checked is_some");
            },
            other => {
                let owned = std::mem::replace(other, MathNode::Row(Vec::new()));
                let limits = owned.default_limits();
                let (sub, sup) = if is_sup {
                    (None, Some(Box::new(arg)))
                } else {
                    (Some(Box::new(arg)), None)
                };
                *other = MathNode::Scripts {
                    base: Box::new(owned),
                    sub,
                    sup,
                    limits,
                };
                return Ok(base);
            },
        }
    }
}

pub(super) fn split_top_level_punct(items: &[MathNode], sep: &str) -> Vec<Vec<MathNode>> {
    let (mut parts, mut cur) = (Vec::new(), Vec::new());
    for item in items {
        if matches!(item, MathNode::Symbol { text, class: MathClass::Punct, .. } if text == sep) {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(item.clone());
        }
    }
    parts.push(cur);
    parts
}

pub(super) enum ParenArgs {
    Pair(MathNode, MathNode),
    Single(MathNode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowBreakMode {
    None,
    TopLevel,
    AlignedCmd,
}

pub(super) struct Parser<'a> {
    input: &'a str,
    tokens: Vec<Token>,
    pos: usize,
    seen_terms: HashSet<String>,
    in_term: Option<String>,
    pub(super) open_bars_in_scope: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    pub(super) fn with_depth<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, RenderError>,
    ) -> Result<T, RenderError> {
        if self.depth >= MAX_MATH_DEPTH {
            return Err(err("math expression nesting depth exceeded"));
        }
        self.depth += 1;
        let res = f(self);
        self.depth -= 1;
        res
    }

    pub(super) fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }
    pub(super) fn peek_kind(&self) -> Option<&MathToken> {
        self.peek().map(|t| &t.kind)
    }
    pub(super) fn advance(&mut self) -> Option<&Token> {
        let tok = self.tokens.get(self.pos)?;
        self.pos += 1;
        Some(tok)
    }

    pub(super) fn is_delimiter_closer(&self) -> bool {
        matches!(
            self.peek_kind(),
            Some(
                MathToken::Close(_)
                    | MathToken::DoubleGt
                    | MathToken::RowBreak
                    | MathToken::AlignTab
            )
        )
    }

    pub(super) fn is_stop_token(
        &self,
        expected: Option<Delim>,
        items: &[MathNode],
        mode: RowBreakMode,
    ) -> bool {
        match self.peek_kind() {
            None => true,
            Some(MathToken::RowBreak | MathToken::AlignTab) => mode != RowBreakMode::None,
            Some(MathToken::Atom(MathNode::Symbol {
                text,
                class: MathClass::Punct,
                ..
            })) if mode == RowBreakMode::AlignedCmd && text == ";" => true,
            Some(MathToken::Close(Delim::Paren)) => {
                matches!(expected, Some(Delim::Paren | Delim::Bracket))
            },
            Some(MathToken::Close(Delim::Bracket)) => {
                matches!(expected, Some(Delim::Bracket | Delim::Paren))
            },
            Some(MathToken::Close(Delim::Brace)) => {
                matches!(expected, Some(Delim::Brace | Delim::Invisible | Delim::TermBrace))
            },
            Some(MathToken::Close(Delim::Invisible)) => {
                matches!(expected, Some(Delim::Brace | Delim::Invisible))
            },
            Some(MathToken::Close(Delim::Angle)) => expected == Some(Delim::Angle),
            Some(MathToken::DoubleGt) => expected == Some(Delim::DoubleAngle),
            Some(MathToken::Bar) => expected == Some(Delim::Bar) && is_closing_position(items),
            Some(MathToken::DoubleBar) => {
                expected == Some(Delim::DoubleBar) && is_closing_position(items)
            },
            _ => false,
        }
    }

    pub(super) fn parse_scoped_items(
        &mut self,
        expected: Option<Delim>,
    ) -> Result<Vec<MathNode>, RenderError> {
        let saved_bars = self.open_bars_in_scope;
        self.open_bars_in_scope = 0;
        let res = self.parse_row_items_with_mode(expected, RowBreakMode::None);
        self.open_bars_in_scope = saved_bars;
        res
    }

    fn parse_row_items(&mut self, expected: Option<Delim>) -> Result<Vec<MathNode>, RenderError> {
        self.parse_row_items_with_mode(expected, RowBreakMode::None)
    }

    pub(super) fn parse_row_items_with_mode(
        &mut self,
        expected: Option<Delim>,
        mode: RowBreakMode,
    ) -> Result<Vec<MathNode>, RenderError> {
        let mut items = Vec::new();
        while !self.is_stop_token(expected, &items, mode) {
            items.push(self.parse_fraction(!is_closing_position(&items))?);
        }
        Ok(items)
    }

    fn parse_fraction(&mut self, unary_pos: bool) -> Result<MathNode, RenderError> {
        if matches!(self.peek_kind(), Some(MathToken::Slash)) {
            return Err(err("expected numerator before '/'"));
        }
        let mut cur = self.parse_postfixed(unary_pos)?;
        let mut chain_depth = 0usize;
        while matches!(self.peek_kind(), Some(MathToken::Slash)) {
            if chain_depth >= MAX_MATH_DEPTH {
                return Err(err("math expression nesting depth exceeded"));
            }
            chain_depth += 1;
            self.advance();
            if self.peek().is_none() || self.is_delimiter_closer() {
                return Err(err("expected denominator after '/'"));
            }
            let den = self.parse_signed_postfixed()?;
            cur = MathNode::Frac {
                num: Box::new(strip_outer_parens(cur)),
                den: Box::new(strip_outer_parens(den)),
                bar: true,
            };
        }
        Ok(cur)
    }

    fn take_optional_sign(&mut self) -> Result<Option<MathNode>, RenderError> {
        if let Some(kind @ (MathToken::Minus | MathToken::Plus)) = self.peek_kind().cloned() {
            let is_minus = matches!(kind, MathToken::Minus);
            self.advance();
            if self.peek().is_none() || self.is_delimiter_closer() {
                return Err(err(if is_minus {
                    "expected expression after '-'"
                } else {
                    "expected expression after '+'"
                }));
            }
            return Ok(Some(make_symbol(
                if is_minus { "−" } else { "+" },
                MathClass::Ord,
                MathVariant::Normal,
                false,
                false,
            )));
        }
        Ok(None)
    }

    fn parse_signed_postfixed(&mut self) -> Result<MathNode, RenderError> {
        if let Some(sign) = self.take_optional_sign()? {
            return Ok(MathNode::Row(vec![sign, self.parse_postfixed(true)?]));
        }
        self.parse_postfixed(true)
    }

    fn parse_postfixed(&mut self, unary_pos: bool) -> Result<MathNode, RenderError> {
        let mut node = self.parse_scripted(unary_pos)?;
        while let Some(tok) = self.peek()
            && matches!(tok.kind, MathToken::Bang)
            && !tok.preceded_by_space
        {
            self.advance();
            let bang = make_symbol("!", MathClass::Ord, MathVariant::Normal, false, false);
            node = match node {
                MathNode::Row(mut items) => {
                    items.push(bang);
                    MathNode::Row(items)
                },
                other => MathNode::Row(vec![other, bang]),
            };
        }
        Ok(node)
    }

    fn parse_scripted(&mut self, unary_pos: bool) -> Result<MathNode, RenderError> {
        // A leading `_`/`^` is only meaningful when it introduces an explicitly
        // delimited group, as in `_({1, 2})`; otherwise keep the "missing base"
        // diagnostic for forms such as `_x`.
        let leading_script_group =
            matches!(self.peek_kind(), Some(MathToken::Underscore | MathToken::Caret))
                && matches!(
                    self.tokens.get(self.pos + 1).map(|t| &t.kind),
                    Some(MathToken::Open(_))
                );
        let base = if leading_script_group {
            MathNode::Row(Vec::new())
        } else {
            self.parse_atom(unary_pos)?
        };
        self.parse_scripts_tail(base)
    }

    fn parse_scripts_tail(&mut self, mut base: MathNode) -> Result<MathNode, RenderError> {
        let (mut sub, mut sup): (Option<Box<MathNode>>, Option<Box<MathNode>>) = (None, None);
        while let Some(kind @ (MathToken::Underscore | MathToken::Caret)) =
            self.peek_kind().cloned()
        {
            self.advance();
            let is_sup = matches!(kind, MathToken::Caret);
            let arg = self.parse_script_arg()?;
            if let MathNode::Brace {
                over,
                label: ref mut lbl @ None,
                ..
            } = base
                && over == is_sup
            {
                *lbl = Some(Box::new(arg));
                continue;
            }
            let slot = if is_sup { &mut sup } else { &mut sub };
            let next = match slot.take() {
                None => arg,
                Some(prev) => attach_right_script(*prev, is_sup, arg)?,
            };
            *slot = Some(Box::new(next));
        }
        if sub.is_none() && sup.is_none() {
            return Ok(base);
        }
        let limits = base.default_limits();
        Ok(MathNode::Scripts {
            base: Box::new(base),
            sub,
            sup,
            limits,
        })
    }

    fn parse_script_arg(&mut self) -> Result<MathNode, RenderError> {
        if self.peek().is_none() || self.is_delimiter_closer() {
            return Err(err("expected subscript/superscript expression after '_'/'^'"));
        }
        if matches!(self.peek_kind(), Some(MathToken::Open(Delim::Brace))) {
            return Err(err(
                "LaTeX-style '{...}' script grouping is not valid in AsciiMath: '{}' renders visible literal curly braces. Use '(...)' after '_' or '^' instead, for example 'lim_(h->0)' or 'x^(n+1)'.",
            ));
        }
        if let Some(sign) = self.take_optional_sign()? {
            return Ok(MathNode::Row(vec![sign, self.parse_atom(true)?]));
        }
        Ok(strip_outer_parens(self.parse_atom(true)?))
    }

    fn parse_atom(&mut self, unary_pos: bool) -> Result<MathNode, RenderError> {
        self.with_depth(|this| this.parse_atom_inner(unary_pos))
    }

    fn parse_atom_inner(&mut self, unary_pos: bool) -> Result<MathNode, RenderError> {
        let tok = self.peek().cloned().ok_or_else(|| err("unexpected end of math expression"))?;
        match tok.kind {
            MathToken::Atom(node) => {
                self.advance();
                Ok(node)
            },
            MathToken::Cmd(cmd, name) => self.parse_command(cmd, name),
            MathToken::TermStart(name) => self.parse_term(name),
            MathToken::Open(Delim::DoubleAngle) => self.parse_double_lt(),
            MathToken::Open(open) => self.parse_delimited(open),
            MathToken::Bar => self.parse_fence_bar(false),
            MathToken::DoubleBar => self.parse_fence_bar(true),
            MathToken::Plus | MathToken::Minus => {
                let text = if matches!(tok.kind, MathToken::Minus) {
                    "−"
                } else {
                    "+"
                };
                self.advance();
                let class = if unary_pos {
                    MathClass::Ord
                } else {
                    MathClass::Bin
                };
                Ok(make_symbol(text, class, MathVariant::Normal, false, false))
            },
            MathToken::Bang => {
                self.advance();
                Ok(make_symbol("!", MathClass::Ord, MathVariant::Normal, false, false))
            },
            MathToken::Underscore | MathToken::Caret => Err(err("missing base before '_' or '^'")),
            MathToken::Slash => Err(err("expected numerator before '/'")),
            MathToken::RowBreak => Err(err("unexpected '\\\\' in math expression")),
            MathToken::AlignTab => Err(err("unexpected '&' in math expression")),
            MathToken::Close(c) => {
                let guidance = if c == Delim::Brace {
                    brace_grouping_guidance()
                } else {
                    ""
                };
                Err(err(format!("unexpected {} in math expression{guidance}", c.info().2)))
            },
            MathToken::DoubleGt => {
                self.advance();
                Ok(make_symbol("⟩", MathClass::Close, MathVariant::Normal, false, false))
            },
        }
    }

    fn parse_term(&mut self, name: String) -> Result<MathNode, RenderError> {
        self.advance();
        if let Some(outer) = &self.in_term {
            return Err(err(format!(
                "nested Math term '@{name}' is not allowed inside '@{outer}'"
            )));
        }
        if !self.seen_terms.insert(name.clone()) {
            return Err(err(format!("duplicate Math term name '{name}'")));
        }
        if !matches!(self.peek_kind(), Some(MathToken::Open(Delim::Brace))) {
            return Err(err(format!("expected '{{' after Math term '@{name}'")));
        }
        self.advance();
        let prev_term = self.in_term.replace(name.clone());
        let items_res = self.parse_scoped_items(Some(Delim::TermBrace));
        self.in_term = prev_term;
        let items = items_res?;
        if !matches!(self.peek_kind(), Some(MathToken::Close(Delim::Brace))) {
            return Err(err(format!("unclosed Math term '@{name}'")));
        }
        self.advance();
        Ok(MathNode::Term {
            name,
            body: Box::new(simplify_row(items)),
        })
    }

    fn parse_delimited(&mut self, open: Delim) -> Result<MathNode, RenderError> {
        self.advance();
        let items = self.parse_scoped_items(Some(open))?;
        let right = match (open, self.peek_kind()) {
            (Delim::Paren | Delim::Bracket, Some(MathToken::Close(Delim::Paren))) => Some(')'),
            (Delim::Paren | Delim::Bracket, Some(MathToken::Close(Delim::Bracket))) => Some(']'),
            (Delim::Brace | Delim::Invisible, Some(MathToken::Close(Delim::Brace))) => Some('}'),
            (Delim::Brace | Delim::Invisible, Some(MathToken::Close(Delim::Invisible))) => None,
            (Delim::Angle, Some(MathToken::Close(Delim::Angle))) => Some('⟩'),
            (Delim::DoubleAngle, Some(MathToken::DoubleGt)) => Some('⟩'),
            _ => {
                let guidance = if open == Delim::Brace {
                    brace_grouping_guidance()
                } else {
                    ""
                };
                return Err(err(format!(
                    "unclosed {} in math expression{guidance}",
                    open.info().1
                )));
            },
        };
        self.advance();
        let left = open.info().0;
        if matches!(open, Delim::Paren | Delim::Bracket | Delim::Brace | Delim::Invisible)
            && let Some(matrix) = try_into_tuple_matrix(left, right, &items)
        {
            return Ok(matrix);
        }
        Ok(MathNode::Delimited {
            left,
            body: Box::new(simplify_row(items)),
            right,
        })
    }

    fn count_depth0_in_scope(&self, start: usize, target: &MathToken) -> (usize, bool) {
        let mut stack: Vec<Delim> = Vec::new();
        let (mut count, mut found) = (0usize, false);
        for tok in &self.tokens[start..] {
            match &tok.kind {
                MathToken::Open(d) => stack.push(*d),
                MathToken::DoubleGt => {
                    if stack.last() == Some(&Delim::DoubleAngle) {
                        stack.pop();
                    } else if stack.is_empty() && target == &MathToken::DoubleGt {
                        found = true;
                        break;
                    }
                },
                MathToken::Close(_) => {
                    while stack.last() == Some(&Delim::DoubleAngle) {
                        stack.pop();
                    }
                    if stack.is_empty() {
                        found |= &tok.kind == target;
                        break;
                    }
                    stack.pop();
                },
                k if stack.is_empty() && k == target => {
                    count += 1;
                    found = true;
                },
                _ => {},
            }
        }
        (count, found)
    }

    fn parse_double_lt(&mut self) -> Result<MathNode, RenderError> {
        if self.count_depth0_in_scope(self.pos + 1, &MathToken::DoubleGt).1 {
            return self.parse_delimited(Delim::DoubleAngle);
        }
        self.advance();
        Ok(make_symbol("⟨", MathClass::Open, MathVariant::Normal, false, false))
    }

    fn parse_fence_bar(&mut self, is_double: bool) -> Result<MathNode, RenderError> {
        let (target, delim, ch, label) = if is_double {
            (MathToken::DoubleBar, Delim::DoubleBar, '‖', "||")
        } else {
            (MathToken::Bar, Delim::Bar, '|', "|")
        };
        let is_sep = if is_double {
            !self.count_depth0_in_scope(self.pos + 1, &target).1
        } else {
            let tok = self.peek().expect("Bar");
            let followed = self.input[tok.end..].chars().next().is_some_and(char::is_whitespace);
            let avail = self
                .count_depth0_in_scope(self.pos, &target)
                .0
                .saturating_sub(self.open_bars_in_scope);
            avail < 2 || (avail % 2 == 1 && tok.preceded_by_space && followed)
        };
        if is_sep {
            self.advance();
            return Ok(make_symbol(label, MathClass::Rel, MathVariant::Normal, false, false));
        }
        self.advance();
        if !is_double {
            self.open_bars_in_scope += 1;
        }
        let items_res = self.parse_row_items(Some(delim));
        if !is_double {
            self.open_bars_in_scope -= 1;
        }
        let items = items_res?;
        if self.peek_kind() != Some(&target) {
            return Err(err(format!("unclosed '{label}' in math expression")));
        }
        self.advance();
        if let Some(matrix) = try_into_tuple_matrix(Some(ch), Some(ch), &items) {
            return Ok(matrix);
        }
        Ok(MathNode::Delimited {
            left: Some(ch),
            body: Box::new(simplify_row(items)),
            right: Some(ch),
        })
    }

    fn parse_command(&mut self, cmd: Cmd, name: &'static str) -> Result<MathNode, RenderError> {
        self.advance();
        match cmd {
            Cmd::Frac => self.parse_frac_or_binom(true),
            Cmd::Binom => Ok(MathNode::Delimited {
                left: Some('('),
                body: Box::new(self.parse_frac_or_binom(false)?),
                right: Some(')'),
            }),
            Cmd::Sqrt => Ok(MathNode::Root {
                index: None,
                body: Box::new(self.parse_unary_arg("sqrt")?),
            }),
            Cmd::Root => self.parse_root(),
            Cmd::Fence(l, r) => Ok(MathNode::Delimited {
                left: Some(l),
                body: Box::new(self.parse_unary_arg(name)?),
                right: Some(r),
            }),
            Cmd::Accent(kind) => Ok(MathNode::Accent {
                kind,
                body: Box::new(self.parse_unary_arg(name)?),
            }),
            Cmd::Styled(variant) => Ok(MathNode::Styled {
                variant,
                body: Box::new(self.parse_unary_arg(name)?),
            }),
            Cmd::StyleOverride { style, limits } => Ok(MathNode::StyleOverride {
                style,
                limits,
                body: Box::new(self.parse_unary_arg(name)?),
            }),
            Cmd::Overbrace => self.parse_brace_cmd(true),
            Cmd::Underbrace => self.parse_brace_cmd(false),
            Cmd::Overset => self.parse_stack_cmd(true),
            Cmd::Underset => self.parse_stack_cmd(false),
            Cmd::Text => Err(err("expected '(' after 'text'")),
            Cmd::Color => self.parse_color(),
            Cmd::Mat => self.parse_matrix_cmd("mat", Some('('), Some(')'), true),
            Cmd::BMat => self.parse_matrix_cmd("bmat", Some('['), Some(']'), true),
            Cmd::VMat => self.parse_matrix_cmd("vmat", Some('|'), Some('|'), true),
            Cmd::Cases => self.parse_matrix_cmd("cases", Some('{'), None, false),
            Cmd::Aligned => self.parse_aligned_cmd(),
        }
    }

    pub(super) fn parse_unary_arg(&mut self, cmd: &str) -> Result<MathNode, RenderError> {
        if self.peek().is_none() || self.is_delimiter_closer() {
            return Err(err(format!("expected argument after '{cmd}'")));
        }
        if matches!(self.peek_kind(), Some(MathToken::Open(Delim::Paren))) {
            self.advance();
            let items = self.parse_scoped_items(Some(Delim::Paren))?;
            if !matches!(self.peek_kind(), Some(MathToken::Close(Delim::Paren))) {
                return Err(err(format!("unclosed '(' in '{cmd}(...)'")));
            }
            self.advance();
            return Ok(simplify_row(items));
        }
        if let Some(sign) = self.take_optional_sign()? {
            return Ok(MathNode::Row(vec![sign, self.parse_atom(true)?]));
        }
        self.parse_atom(true)
    }

    pub(super) fn parse_paren_args(&mut self, cmd: &str) -> Result<ParenArgs, RenderError> {
        self.advance();
        let items = self.parse_scoped_items(Some(Delim::Paren))?;
        if !matches!(self.peek_kind(), Some(MathToken::Close(Delim::Paren))) {
            return Err(err(format!("unclosed '(' in '{cmd}(...)'")));
        }
        self.advance();
        if let Some(comma_idx) = items.iter().position(|item| {
            matches!(
                item,
                MathNode::Symbol {
                    text,
                    class: MathClass::Punct,
                    ..
                } if text == ","
            )
        }) {
            let first = &items[..comma_idx];
            let second = &items[comma_idx + 1..];
            if first.is_empty() || second.is_empty() {
                return Err(err(format!("empty argument in '{cmd}(...)'")));
            }
            if matches!(cmd, "frac" | "binom" | "root" | "overset" | "underset")
                && second.iter().any(|item| {
                    matches!(
                        item,
                        MathNode::Symbol {
                            text,
                            class: MathClass::Punct,
                            ..
                        } if text == ","
                    )
                })
            {
                return Err(err(format!("too many arguments in '{cmd}(...)'")));
            }
            return Ok(ParenArgs::Pair(
                simplify_row(first.to_vec()),
                simplify_row(second.to_vec()),
            ));
        }
        Ok(ParenArgs::Single(simplify_row(items)))
    }

    fn parse_frac_or_binom(&mut self, bar: bool) -> Result<MathNode, RenderError> {
        let cmd = if bar { "frac" } else { "binom" };
        let num = if matches!(self.peek_kind(), Some(MathToken::Open(Delim::Paren))) {
            match self.parse_paren_args(cmd)? {
                ParenArgs::Pair(num, den) => {
                    return Ok(MathNode::Frac {
                        num: Box::new(num),
                        den: Box::new(den),
                        bar,
                    });
                },
                ParenArgs::Single(inner) => {
                    if matches!(self.peek_kind(), Some(MathToken::Underscore | MathToken::Caret)) {
                        let base = MathNode::Delimited {
                            left: Some('('),
                            body: Box::new(inner),
                            right: Some(')'),
                        };
                        self.parse_scripts_tail(base)?
                    } else {
                        inner
                    }
                },
            }
        } else {
            if self.peek().is_none() || self.is_delimiter_closer() {
                return Err(err(format!("'{cmd}' expects two arguments")));
            }
            strip_outer_parens(self.parse_scripted(true)?)
        };
        if self.peek().is_none() || self.is_delimiter_closer() {
            return Err(err(format!("'{cmd}' expects two arguments")));
        }
        let den = strip_outer_parens(self.parse_scripted(true)?);
        Ok(MathNode::Frac {
            num: Box::new(num),
            den: Box::new(den),
            bar,
        })
    }

    fn parse_root(&mut self) -> Result<MathNode, RenderError> {
        let index = if matches!(self.peek_kind(), Some(MathToken::Open(Delim::Paren))) {
            match self.parse_paren_args("root")? {
                ParenArgs::Pair(index, body) => {
                    return Ok(MathNode::Root {
                        index: Some(Box::new(index)),
                        body: Box::new(body),
                    });
                },
                ParenArgs::Single(index) => index,
            }
        } else {
            self.parse_unary_arg("root")?
        };
        let body = self.parse_unary_arg("root")?;
        Ok(MathNode::Root {
            index: Some(Box::new(index)),
            body: Box::new(body),
        })
    }

    fn parse_color(&mut self) -> Result<MathNode, RenderError> {
        if !matches!(self.peek_kind(), Some(MathToken::Open(Delim::Paren))) {
            return Err(err("expected '(' after 'color'"));
        }
        let open_byte = self.tokens[self.pos].end;
        self.advance();

        let mut end_idx = None;
        let mut has_comma = false;
        let mut paren_depth = 0usize;
        for (idx, token) in self.tokens.iter().enumerate().skip(self.pos) {
            match &token.kind {
                MathToken::Open(Delim::Paren) => {
                    paren_depth += 1;
                },
                MathToken::Atom(MathNode::Symbol {
                    text,
                    class: MathClass::Punct,
                    ..
                }) if text == "," && paren_depth == 0 => {
                    end_idx = Some(idx);
                    has_comma = true;
                    break;
                },
                MathToken::Close(Delim::Paren) => {
                    if paren_depth == 0 {
                        end_idx = Some(idx);
                        break;
                    }
                    paren_depth -= 1;
                },
                _ => {},
            }
        }
        let sep_idx = end_idx.ok_or_else(|| err("unclosed '(' in 'color(...)'"))?;
        let raw_spec = self.input[open_byte..self.tokens[sep_idx].start].trim();
        let cleaned = raw_spec
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| raw_spec.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(raw_spec)
            .trim();
        let rgba = parse_math_color(cleaned)
            .ok_or_else(|| err(format!("invalid color '{cleaned}' in color(...)")))?;

        self.pos = sep_idx + 1;
        let body = if has_comma {
            let items = self.parse_scoped_items(Some(Delim::Paren))?;
            if !matches!(self.peek_kind(), Some(MathToken::Close(Delim::Paren))) {
                return Err(err("unclosed '(' in 'color(...)'"));
            }
            self.advance();
            if items.is_empty() {
                return Err(err("expected expression in 'color(...)'"));
            }
            simplify_row(items)
        } else {
            if self.peek().is_none() || self.is_delimiter_closer() {
                return Err(err("expected expression after 'color(...)'"));
            }
            self.parse_unary_arg("color")?
        };
        Ok(MathNode::Color {
            rgba,
            body: Box::new(body),
        })
    }
}

/// Parse an AsciiMath expression string into a `MathNode` AST.
pub fn parse_asciimath(input: &str) -> Result<MathNode, RenderError> {
    let tokens = tokenize(input)?;
    let mut parser = Parser {
        input,
        tokens,
        pos: 0,
        seen_terms: HashSet::new(),
        in_term: None,
        open_bars_in_scope: 0,
        depth: 0,
    };
    let mut parsed = parser.parse_aligned_rows(None, RowBreakMode::TopLevel)?;
    if let Some(tok) = parser.peek() {
        let guidance =
            if matches!(tok.kind, MathToken::Open(Delim::Brace) | MathToken::Close(Delim::Brace)) {
                brace_grouping_guidance()
            } else {
                ""
            };
        return Err(err(format!(
            "unexpected '{}' in math expression{guidance}",
            &input[tok.start..tok.end]
        )));
    }
    if !parsed.saw_separator {
        return Ok(parsed
            .rows
            .pop()
            .and_then(|mut r| r.pop())
            .unwrap_or_else(|| MathNode::Row(vec![])));
    }
    Ok(MathNode::Aligned { rows: parsed.rows })
}

#[cfg(test)]
#[path = "parser_tests.rs"]
mod tests;
