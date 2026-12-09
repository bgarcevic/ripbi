//! Parse expression boundaries and bind bare names to lexical VAR declarations.
//! Operators all have the same precedence here: their grouping cannot change
//! name resolution. Argument, constructor and VAR/RETURN boundaries can.
use std::{collections::HashMap, ops::Range};

use super::{Token, TokenKind as K, tokenize, tokens_structural_error};

/// Unreferenced declarations in source order. Unsupported syntax has no verdict.
pub(crate) fn unused_variables(source: &str) -> Option<Vec<&str>> {
    let mut tokens = tokenize(source);
    if !tokens
        .iter()
        .any(|t| t.kind == K::Identifier && t.text.eq_ignore_ascii_case("VAR"))
    {
        return Some(Vec::new());
    }
    if tokens_structural_error(&tokens).is_some() {
        return None;
    }
    tokens.retain(|t| t.kind != K::Comment);
    let mut parser = Parser::new(&tokens);
    parser.expression(0)?;
    (parser.current()?.kind == K::Eof).then(|| {
        parser
            .declarations
            .into_iter()
            .filter_map(|(name, used)| (!used).then_some(name))
            .collect()
    })
}

/// Initializer of each lexically bound variable use, plus the result of each
/// VAR/RETURN block. Indices refer to the comment-free token stream.
pub(super) fn sources(tokens: &[Token<'_>]) -> HashMap<usize, Range<usize>> {
    if !tokens.iter().any(|t| t.text.eq_ignore_ascii_case("VAR")) {
        return HashMap::new();
    }
    let mut parser = Parser::new(tokens);
    if parser.expression(0).is_some() && parser.current().is_some_and(|t| t.kind == K::Eof) {
        parser.sources
    } else {
        HashMap::new()
    }
}

struct Parser<'t, 's> {
    tokens: &'t [Token<'s>],
    pos: usize,
    declarations: Vec<(&'s str, bool)>,
    visible: Vec<usize>,
    initializers: Vec<Range<usize>>,
    sources: HashMap<usize, Range<usize>>,
}

impl<'t, 's> Parser<'t, 's> {
    fn new(tokens: &'t [Token<'s>]) -> Self {
        Self {
            tokens,
            pos: 0,
            declarations: Vec::new(),
            visible: Vec::new(),
            initializers: Vec::new(),
            sources: HashMap::new(),
        }
    }
    fn current(&self) -> Option<&Token<'s>> {
        self.tokens.get(self.pos)
    }
    fn keyword(&self, word: &str) -> bool {
        self.current()
            .is_some_and(|t| t.kind == K::Identifier && t.text.eq_ignore_ascii_case(word))
    }
    fn expression(&mut self, depth: usize) -> Option<()> {
        if depth > 96 {
            return None;
        }
        self.operand(depth)?;
        while matches!(
            self.current()?.text,
            "+" | "-"
                | "*"
                | "/"
                | "^"
                | "&"
                | "="
                | "=="
                | "<>"
                | "<"
                | ">"
                | "<="
                | ">="
                | "&&"
                | "||"
        ) || self.keyword("IN")
        {
            self.pos += 1;
            self.operand(depth)?;
        }
        Some(())
    }
    fn operand(&mut self, depth: usize) -> Option<()> {
        while matches!(self.current()?.text, "+" | "-") || self.keyword("NOT") {
            self.pos += 1;
        }
        if self.keyword("VAR") {
            return self.block(depth + 1);
        }
        if self.keyword("RETURN") {
            return None;
        }
        let position = self.pos;
        let token = *self.current()?;
        self.pos += 1;
        match token.kind {
            K::Identifier if self.current()?.kind == K::OpenParen => {
                self.pos += 1;
                self.list(K::CloseParen, depth + 1)
            }
            K::Identifier | K::QuotedTable => {
                if self.current()?.kind == K::BracketName {
                    self.pos += 1;
                }
                if token.kind == K::Identifier
                    && let Some(&id) = self
                        .visible
                        .iter()
                        .rev()
                        .find(|&&id| self.declarations[id].0.eq_ignore_ascii_case(token.text))
                {
                    self.declarations[id].1 = true;
                    self.sources.insert(position, self.initializers[id].clone());
                }
                Some(())
            }
            K::OpenParen => self.list(K::CloseParen, depth + 1),
            K::OpenBrace => self.list(K::CloseBrace, depth + 1),
            K::Number | K::String | K::DateTime | K::BracketName => Some(()),
            _ => None,
        }
    }
    fn list(&mut self, close: K, depth: usize) -> Option<()> {
        if self.current()?.kind != close {
            loop {
                self.expression(depth)?;
                if !matches!(self.current()?.kind, K::Comma | K::Semicolon) {
                    break;
                }
                self.pos += 1;
            }
        }
        if self.current()?.kind != close {
            return None;
        }
        self.pos += 1;
        Some(())
    }
    fn block(&mut self, depth: usize) -> Option<()> {
        let block = self.pos;
        let start = self.visible.len();
        while self.keyword("VAR") {
            self.pos += 1;
            let name = self.current()?;
            if self.keyword("RETURN")
                || self.keyword("VAR")
                || name.kind != K::Identifier
                || !name
                    .text
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                || self.visible[start..]
                    .iter()
                    .any(|&id| self.declarations[id].0.eq_ignore_ascii_case(name.text))
            {
                return None;
            }
            let name = name.text;
            self.pos += 1;
            if self.current()?.text != "=" {
                return None;
            }
            self.pos += 1;
            let id = self.declarations.len();
            self.declarations.push((name, false));
            self.initializers.push(self.pos..self.pos);
            self.expression(depth)?;
            self.initializers[id].end = self.pos;
            self.visible.push(id);
        }
        if !self.keyword("RETURN") {
            return None;
        }
        self.pos += 1;
        let result = self.pos;
        self.expression(depth)?;
        self.sources.insert(block, result..self.pos);
        self.visible.truncate(start);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn references_bind_to_visible_declarations() {
        for (expr, unused) in [
            (
                "VAR x = 1 RETURN IF(TRUE(), VAR x = 2 RETURN x, 0)",
                vec!["x"],
            ),
            (
                "VAR x = 1 RETURN IF(TRUE(), VAR x = x + 1 RETURN X, x)",
                vec![],
            ),
            ("VAR x = 1 VAR y = x + 2 RETURN y", vec![]),
            (
                "VAR x = 1 RETURN CONCATENATE(\"x\", [x]) /* x */",
                vec!["x"],
            ),
            (
                "VAR t = FILTER('Sales', [Net] > 0) RETURN COUNTROWS(t)",
                vec![],
            ),
            ("VAR x = VAR y = 1 RETURN y VAR z = x RETURN z", vec![]),
        ] {
            assert_eq!(unused_variables(expr), Some(unused), "{expr}");
        }
        for expr in [
            "VAR x = 2",
            "VAR x = RETURN 1",
            "VAR x = 3 RETURN (2",
            "VAR x = 1 RETURN @unknown",
            "VAR x = 1 VAR x = 2 RETURN x",
        ] {
            assert!(unused_variables(expr).is_none(), "{expr}");
        }
    }
}
