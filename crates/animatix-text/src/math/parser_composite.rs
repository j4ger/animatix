//! Composite AsciiMath AST builders: aligned rows, matrices, braces, and stacks.

use animatix_core::error::RenderError;

use super::ast::{MathClass, MathNode};
use super::lexer::{Delim, MathToken, err};
use super::parser::{ParenArgs, Parser, RowBreakMode, simplify_row, split_top_level_punct};

pub(super) struct ParsedRows {
    pub rows: Vec<Vec<MathNode>>,
    pub saw_separator: bool,
}

fn is_empty_node(node: &MathNode) -> bool {
    matches!(node, MathNode::Row(items) if items.is_empty())
}

pub(super) fn try_into_tuple_matrix(
    left: Option<char>,
    right: Option<char>,
    items: &[MathNode],
) -> Option<MathNode> {
    let groups = split_top_level_punct(items, ",");
    if groups.len() < 2 {
        return None;
    }
    let (mut rows, mut delims, mut cols_len) = (Vec::with_capacity(groups.len()), None, None);
    for group in groups {
        if group.len() != 1 {
            return None;
        }
        let MathNode::Delimited {
            left: sl,
            body,
            right: sr,
        } = &group[0]
        else {
            return None;
        };
        if !matches!((*sl, *sr), (Some('('), Some(')')) | (Some('['), Some(']')))
            || *delims.get_or_insert((*sl, *sr)) != (*sl, *sr)
        {
            return None;
        }
        let cols: Vec<MathNode> = match body.as_ref() {
            MathNode::Row(inner) => {
                split_top_level_punct(inner, ",").into_iter().map(simplify_row).collect()
            },
            single => vec![single.clone()],
        };
        if *cols_len.get_or_insert(cols.len()) != cols.len() {
            return None;
        }
        rows.push(cols);
    }
    Some(MathNode::Matrix { rows, left, right })
}

impl<'a> Parser<'a> {
    fn is_scope_end(&self, expected: Option<Delim>) -> bool {
        match expected {
            None => self.peek().is_none(),
            Some(delim) => self.is_stop_token(Some(delim), &[], RowBreakMode::None),
        }
    }

    fn peek_is_semicolon(&self) -> bool {
        matches!(
            self.peek_kind(),
            Some(MathToken::Atom(MathNode::Symbol {
                text,
                class: MathClass::Punct,
                ..
            })) if text == ";"
        )
    }

    pub(super) fn parse_aligned_rows(
        &mut self,
        expected: Option<Delim>,
        mode: RowBreakMode,
    ) -> Result<ParsedRows, RenderError> {
        self.with_depth(|this| this.parse_aligned_rows_inner(expected, mode))
    }

    fn parse_aligned_rows_inner(
        &mut self,
        expected: Option<Delim>,
        mode: RowBreakMode,
    ) -> Result<ParsedRows, RenderError> {
        let mut rows = Vec::new();
        let mut saw_separator = false;

        loop {
            let mut cells = Vec::new();
            loop {
                let items = self.parse_row_items_with_mode(expected, mode)?;
                cells.push(simplify_row(items));
                if matches!(self.peek_kind(), Some(MathToken::AlignTab)) {
                    saw_separator = true;
                    self.advance();
                    continue;
                }
                break;
            }
            rows.push(cells);

            let is_row_break = matches!(self.peek_kind(), Some(MathToken::RowBreak))
                || (mode == RowBreakMode::AlignedCmd && self.peek_is_semicolon());
            if is_row_break {
                saw_separator = true;
                self.advance();
                if self.is_scope_end(expected) {
                    break;
                }
                continue;
            }
            break;
        }

        Ok(ParsedRows {
            rows,
            saw_separator,
        })
    }

    pub(super) fn parse_aligned_cmd(&mut self) -> Result<MathNode, RenderError> {
        if !matches!(self.peek_kind(), Some(MathToken::Open(Delim::Paren))) {
            return Err(err("expected '(' after 'aligned'"));
        }
        self.advance();
        if matches!(self.peek_kind(), Some(MathToken::Close(Delim::Paren))) {
            return Err(err("'aligned(...)' cannot be empty"));
        }
        let saved_bars = self.open_bars_in_scope;
        self.open_bars_in_scope = 0;
        let parsed = self.parse_aligned_rows(Some(Delim::Paren), RowBreakMode::AlignedCmd);
        self.open_bars_in_scope = saved_bars;
        let parsed = parsed?;
        if !matches!(self.peek_kind(), Some(MathToken::Close(Delim::Paren))) {
            return Err(err("unclosed '(' in 'aligned(...)'"));
        }
        self.advance();
        if parsed.rows.is_empty()
            || (parsed.rows.len() == 1
                && parsed.rows[0].len() == 1
                && is_empty_node(&parsed.rows[0][0]))
        {
            return Err(err("'aligned(...)' cannot be empty"));
        }
        Ok(MathNode::Aligned { rows: parsed.rows })
    }

    pub(super) fn parse_brace_cmd(&mut self, over: bool) -> Result<MathNode, RenderError> {
        let cmd = if over { "overbrace" } else { "underbrace" };
        let (body, label) = if matches!(self.peek_kind(), Some(MathToken::Open(Delim::Paren))) {
            match self.parse_paren_args(cmd)? {
                ParenArgs::Pair(body, label) => (body, Some(Box::new(label))),
                ParenArgs::Single(body) => (body, None),
            }
        } else {
            (self.parse_unary_arg(cmd)?, None)
        };
        Ok(MathNode::Brace {
            over,
            body: Box::new(body),
            label,
        })
    }

    pub(super) fn parse_stack_cmd(&mut self, is_over: bool) -> Result<MathNode, RenderError> {
        let cmd = if is_over { "overset" } else { "underset" };
        let (arg, base) = if matches!(self.peek_kind(), Some(MathToken::Open(Delim::Paren))) {
            match self.parse_paren_args(cmd)? {
                ParenArgs::Pair(first, second) => (first, second),
                ParenArgs::Single(first) => {
                    if self.peek().is_none() || self.is_delimiter_closer() {
                        return Err(err(format!("'{cmd}' expects two arguments")));
                    }
                    let second = self.parse_unary_arg(cmd)?;
                    (first, second)
                },
            }
        } else {
            if self.peek().is_none() || self.is_delimiter_closer() {
                return Err(err(format!("'{cmd}' expects two arguments")));
            }
            let first = self.parse_unary_arg(cmd)?;
            if self.peek().is_none() || self.is_delimiter_closer() {
                return Err(err(format!("'{cmd}' expects two arguments")));
            }
            let second = self.parse_unary_arg(cmd)?;
            (first, second)
        };
        let (over, under) = if is_over {
            (Some(Box::new(arg)), None)
        } else {
            (None, Some(Box::new(arg)))
        };
        Ok(MathNode::Stack {
            over,
            base: Box::new(base),
            under,
        })
    }

    pub(super) fn parse_matrix_cmd(
        &mut self,
        cmd: &str,
        left: Option<char>,
        right: Option<char>,
        require_rect: bool,
    ) -> Result<MathNode, RenderError> {
        if !matches!(self.peek_kind(), Some(MathToken::Open(Delim::Paren))) {
            return Err(err(format!("expected '(' after '{cmd}'")));
        }
        self.advance();
        let items = self.parse_scoped_items(Some(Delim::Paren))?;
        if !matches!(self.peek_kind(), Some(MathToken::Close(Delim::Paren))) {
            return Err(err(format!("unclosed '(' in '{cmd}(...)'")));
        }
        self.advance();
        if items.is_empty() {
            return Err(err(format!("'{cmd}(...)' cannot be empty")));
        }
        let rows: Vec<Vec<MathNode>> = split_top_level_punct(&items, ";")
            .into_iter()
            .map(|r| split_top_level_punct(&r, ",").into_iter().map(simplify_row).collect())
            .collect();
        if require_rect
            && let Some(first_len) = rows.first().map(Vec::len)
            && rows.iter().any(|r| r.len() != first_len)
        {
            return Err(err(format!(
                "all rows in '{cmd}(...)' must have the same number of columns"
            )));
        }
        Ok(MathNode::Matrix { rows, left, right })
    }
}
