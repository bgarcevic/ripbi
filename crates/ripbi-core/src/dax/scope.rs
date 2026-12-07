//! Column lookup context for references in authored DAX expressions.
use std::collections::HashMap;

use super::{Binding, RawRef, Token, TokenKind, bind, refs, tokenize, unescape_name};
use crate::{DaxExpressionKind as Kind, DaxExpressionRef, ModelIndex, TabularDatabase};

/// Bind the references in a model or report expression, in source order. The
/// containing table identifies the owner. An iterator can establish a different
/// row table, and calculation-group expressions have no implicit column table.
#[must_use]
pub fn bind_expression<'a>(
    db: &TabularDatabase,
    index: &ModelIndex,
    expression: &DaxExpressionRef<'a>,
) -> Vec<Binding<'a>> {
    let default_table = match expression.kind {
        Kind::CalculationItem
        | Kind::CalculationItemFormatString
        | Kind::CalculationGroupNoSelection
        | Kind::CalculationGroupNoSelectionFormatString
        | Kind::CalculationGroupMultipleOrEmptySelection
        | Kind::CalculationGroupMultipleOrEmptySelectionFormatString => None,
        _ => expression.home_table,
    };
    let mut tokens = tokenize(expression.text);
    tokens.retain(|t| t.kind != TokenKind::Comment);
    let contexts = iterator_contexts(&tokens);
    refs::extract(&tokens)
        .into_iter()
        .map(|raw| {
            if let RawRef::Field {
                table: None,
                ref span,
                ..
            } = raw
                && let Some(table) = contexts.get(&span.start)
            {
                let table = unescape_name(table);
                if index.resolve_table(&table).is_some() {
                    return bind(db, index, Some(&table), raw);
                }
            }
            bind(db, index, default_table, raw)
        })
        .collect()
}

#[derive(Clone, Copy)]
enum IteratorArgs {
    Second,
    AddedColumns,
    Concatenate,
}

impl IteratorArgs {
    fn for_function(name: &str) -> Option<Self> {
        match name.to_ascii_uppercase().as_str() {
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" | "PRODUCTX"
            | "FILTER" | "RANKX" | "GENERATE" | "GENERATEALL" | "MEDIANX" | "PERCENTILEX.INC"
            | "PERCENTILEX.EXC" | "STDEVX.P" | "STDEVX.S" | "VARX.P" | "VARX.S" => {
                Some(Self::Second)
            }
            "ADDCOLUMNS" | "SELECTCOLUMNS" => Some(Self::AddedColumns),
            "CONCATENATEX" => Some(Self::Concatenate),
            _ => None,
        }
    }

    fn evaluates_row(self, arg: usize) -> bool {
        match self {
            Self::Second => arg == 1,
            Self::AddedColumns => arg >= 2 && arg.is_multiple_of(2),
            Self::Concatenate => arg % 2 == 1,
        }
    }
}

/// Map bracket tokens to a named iterator input when its table is known.
fn iterator_contexts<'a>(tokens: &[Token<'a>]) -> HashMap<usize, &'a str> {
    let mut contexts = HashMap::new();
    let mut stack = Vec::new();
    let mut current = None;
    for (i, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::OpenParen | TokenKind::OpenBrace => {
                let iterator = if token.kind == TokenKind::OpenParen {
                    i.checked_sub(1)
                        .and_then(|j| IteratorArgs::for_function(tokens[j].text))
                } else {
                    None
                };
                let table = match tokens.get(i + 1..i + 3) {
                    Some([t, sep])
                        if matches!(sep.kind, TokenKind::Comma | TokenKind::Semicolon) =>
                    {
                        match t.kind {
                            TokenKind::QuotedTable => {
                                t.text.strip_prefix('\'').and_then(|s| s.strip_suffix('\''))
                            }
                            TokenKind::Identifier => Some(t.text),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                stack.push((current, iterator, table, 0usize));
            }
            TokenKind::Comma | TokenKind::Semicolon => {
                if let Some((outer, iterator, table, arg)) = stack.last_mut() {
                    *arg += 1;
                    current = if iterator.is_some_and(|it| it.evaluates_row(*arg)) {
                        *table
                    } else {
                        *outer
                    };
                }
            }
            TokenKind::CloseParen | TokenKind::CloseBrace => {
                current = stack.pop().and_then(|(outer, _, _, _)| outer);
            }
            TokenKind::BracketName => {
                if let Some(table) = current {
                    contexts.insert(token.start, table);
                }
            }
            _ => {}
        }
    }
    contexts
}
