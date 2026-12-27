//! Borrow query fragments from one token buffer. Only let bindings with
//! a simple, unique name form a plan. Never evaluate an expression.
use std::collections::BTreeMap;

use super::super::TokenKind as K;
use super::super::syntax::{Tokens, group, identifier, literal};

pub(super) struct Plan<'a> {
    pub name: &'a str,
    pub text: &'a str,
    pub steps: BTreeMap<String, Tokens<'a>>,
    pub output: Tokens<'a>,
}

impl<'a> Plan<'a> {
    pub fn parse(name: &'a str, text: &'a str, tokens: Tokens<'a>) -> Self {
        let mut plan = Plan {
            name,
            text,
            steps: BTreeMap::new(),
            output: tokens,
        };
        if tokens.first().is_some_and(|t| t.text == "let") {
            plan.output = plan.bind(&tokens[1..]).unwrap_or_default();
        }
        plan
    }

    fn bind(&mut self, mut tokens: Tokens<'a>) -> Option<Tokens<'a>> {
        loop {
            let [name, eq, rest @ ..] = tokens else {
                return None;
            };
            if eq.text != "=" {
                return None;
            }
            let key = identifier(std::slice::from_ref(name))?;
            let mut tail = rest;
            while let Some(t) = tail.first() {
                if t.kind == K::Comma || t.text == "in" {
                    break;
                }
                if t.text == "let" {
                    return None;
                }
                tail = match t.kind {
                    K::OpenBracket | K::OpenBrace | K::OpenParen => group(tail)?.1,
                    _ => &tail[1..],
                };
            }
            let value = &rest[..rest.len() - tail.len()];
            if value.is_empty() || self.steps.insert(key, value).is_some() {
                return None;
            }
            let end = tail.first()?;
            tokens = &tail[1..];
            if end.text == "in" {
                return Some(tokens);
            }
        }
    }

    pub fn expression(&self, tokens: Tokens<'_>) -> &str {
        match (tokens.first(), tokens.last()) {
            (Some(start), Some(end)) => self.text.get(start.start..end.end()).unwrap_or_default(),
            _ => "",
        }
    }

    /// Literal projections can disambiguate a flat join. A lack of schema
    /// evidence must never make an input look empty.
    pub fn contains(&self, mut tokens: Tokens<'a>, name: &str) -> Option<bool> {
        for _ in 0..32 {
            if let Some(key) = identifier(tokens) {
                tokens = self.steps.get(&key)?;
                continue;
            }
            let (operation, args) = call(tokens)?;
            let columns = match operation {
                "Table.SelectColumns" => names(args.get(1)?)?,
                "#table" => names(args.first()?)?,
                _ => return None,
            };
            return Some(columns.iter().any(|c| c == name));
        }
        None
    }
}

pub(super) fn call(tokens: Tokens<'_>) -> Option<(&str, Vec<Tokens<'_>>)> {
    let [name, rest @ ..] = tokens else {
        return None;
    };
    if name.kind != K::Identifier || rest.first()?.kind != K::OpenParen {
        return None;
    }
    let (args, tail) = group(rest)?;
    tail.is_empty().then_some((name.text, args))
}

pub(super) fn list(tokens: Tokens<'_>) -> Option<Vec<Tokens<'_>>> {
    if tokens.first()?.kind != K::OpenBrace {
        return None;
    }
    let (parts, tail) = group(tokens)?;
    tail.is_empty().then_some(parts)
}

pub(super) fn names(tokens: Tokens<'_>) -> Option<Vec<String>> {
    if let Some(single) = literal(tokens) {
        return Some(vec![single]);
    }
    list(tokens)?.into_iter().map(literal).collect()
}

pub(super) fn pairs(tokens: Tokens<'_>) -> Option<Vec<(String, String)>> {
    let pair = |pair: Tokens<'_>| {
        let values = list(pair)?;
        let [a, b] = values.as_slice() else {
            return None;
        };
        Some((literal(a)?, literal(b)?))
    };
    if let Some(one) = pair(tokens) {
        return Some(vec![one]);
    }
    list(tokens)?.into_iter().map(pair).collect()
}
