//! Small, non-evaluating views into M tokens shared by supply-side queries.
//! Delimiter errors abandon the current shape instead of joining adjacent calls.
use super::{Token, TokenKind as K, tokenize, unescape_name};

pub(super) type Tokens<'a> = &'a [Token<'a>];

pub(super) fn significant(expression: &str) -> Vec<Token<'_>> {
    tokenize(expression)
        .into_iter()
        .filter(|t| !matches!(t.kind, K::Comment | K::Eof))
        .collect()
}

fn closing(kind: K) -> Option<K> {
    match kind {
        K::OpenBracket => Some(K::CloseBracket),
        K::OpenParen => Some(K::CloseParen),
        K::OpenBrace => Some(K::CloseBrace),
        _ => None,
    }
}

/// Split the first parenthesized argument list, record or list from its suffix.
pub(super) fn group(tokens: Tokens<'_>) -> Option<(Vec<Tokens<'_>>, Tokens<'_>)> {
    let mut stack = vec![closing(tokens.first()?.kind)?];
    let mut parts = Vec::new();
    let mut start = 1;
    for (i, t) in tokens.iter().enumerate().skip(1) {
        if let Some(close) = closing(t.kind) {
            stack.push(close);
        } else if matches!(t.kind, K::CloseBracket | K::CloseBrace | K::CloseParen) {
            if stack.pop()? != t.kind {
                return None;
            }
            if stack.is_empty() {
                if i > start || !parts.is_empty() {
                    parts.push(&tokens[start..i]);
                }
                return Some((parts, &tokens[i + 1..]));
            }
        } else if t.kind == K::Comma && stack.len() == 1 {
            parts.push(&tokens[start..i]);
            start = i + 1;
        }
    }
    None
}

pub(super) fn literal(tokens: Tokens<'_>) -> Option<String> {
    let [token] = tokens else { return None };
    if token.kind != K::String {
        return None;
    }
    let raw = token.text.strip_prefix('"')?.strip_suffix('"')?;
    // Only decode well-known spacing escapes. Don't guess an identifier
    // containing an unknown M character escape or an unfinished quote.
    let text = raw
        .replace("\"\"", "\"")
        .replace("#(lf)", "\n")
        .replace("#(cr)", "\r")
        .replace("#(cr,lf)", "\r\n")
        .replace("#(tab)", "\t");
    if text.contains("#(") || text.is_empty() {
        return None;
    }
    Some(text)
}

pub(super) fn identifier(tokens: Tokens<'_>) -> Option<String> {
    match tokens {
        [t] if matches!(t.kind, K::Identifier | K::QuotedIdentifier) => {
            Some(unescape_name(t.text).into_owned())
        }
        _ => None,
    }
}

pub(super) fn field<'a>(record: &'a [Tokens<'a>], name: &str) -> Option<Tokens<'a>> {
    record.iter().find_map(|tokens| match tokens {
        [key, eq, value @ ..]
            if eq.text == "=" && identifier(std::slice::from_ref(key)).as_deref() == Some(name) =>
        {
            Some(value)
        }
        _ => None,
    })
}
