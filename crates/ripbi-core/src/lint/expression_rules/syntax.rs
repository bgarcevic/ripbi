//! DAX token and pattern checks shared across TOM object scopes.

use super::Check;
use crate::ModelIndex;
use crate::dax::{self, RawRef, TokenKind};
use regex::Regex;
use std::sync::LazyLock;

pub(super) const TIME_FUNCTIONS: &[&str] = &[
    "CLOSINGBALANCEMONTH",
    "CLOSINGBALANCEQUARTER",
    "CLOSINGBALANCEYEAR",
    "DATEADD",
    "DATESBETWEEN",
    "DATESINPERIOD",
    "DATESMTD",
    "DATESQTD",
    "DATESYTD",
    "ENDOFMONTH",
    "ENDOFQUARTER",
    "ENDOFYEAR",
    "FIRSTDATE",
    "FIRSTNONBLANK",
    "FIRSTNONBLANKVALUE",
    "LASTDATE",
    "LASTNONBLANK",
    "LASTNONBLANKVALUE",
    "NEXTDAY",
    "NEXTMONTH",
    "NEXTQUARTER",
    "NEXTYEAR",
    "OPENINGBALANCEMONTH",
    "OPENINGBALANCEQUARTER",
    "OPENINGBALANCEYEAR",
    "PARALLELPERIOD",
    "PREVIOUSDAY",
    "PREVIOUSMONTH",
    "PREVIOUSQUARTER",
    "PREVIOUSYEAR",
    "SAMEPERIODLASTYEAR",
    "STARTOFMONTH",
    "STARTOFQUARTER",
    "STARTOFYEAR",
    "TOTALMTD",
    "TOTALQTD",
    "TOTALYTD",
];

pub(super) fn calls(text: &str, names: &[&str]) -> bool {
    dax::references(text)
        .iter()
        .any(|reference| match reference {
            RawRef::Function { name, .. } => names
                .iter()
                .any(|function| name.eq_ignore_ascii_case(function)),
            _ => false,
        })
}

pub(super) fn direct_measure_reference(text: &str, index: &ModelIndex) -> bool {
    let references = dax::references(text);
    let [
        RawRef::Field {
            table: None,
            name,
            span,
        },
    ] = references.as_slice()
    else {
        return false;
    };
    span.start == 0
        && span.end == text.len()
        && index.resolve_unqualified(name, None).measure.is_some()
}

/// A virtual column name becomes visible after the call that defines it.
/// Track the name arguments separately from string-valued expressions.
pub(super) fn extension_columns(text: &str) -> Vec<(String, usize)> {
    if !text.contains('"') {
        return Vec::new();
    }
    struct Call {
        next_name: Option<usize>,
        summarize: bool,
        argument: usize,
        names: Vec<String>,
    }
    let mut names = Vec::new();
    let mut calls: Vec<Call> = Vec::new();
    let mut previous = "";
    let mut argument_start = false;
    for token in dax::tokenize(text)
        .into_iter()
        .filter(|t| t.kind != TokenKind::Comment)
    {
        match token.kind {
            TokenKind::OpenParen => {
                let (next_name, summarize) = match previous.to_ascii_uppercase().as_str() {
                    "ADDCOLUMNS" | "SELECTCOLUMNS" => (Some(1), false),
                    "ROW" | "DATATABLE" => (Some(0), false),
                    "SUMMARIZE" | "SUMMARIZECOLUMNS" => (None, true),
                    _ => (None, false),
                };
                calls.push(Call {
                    next_name,
                    summarize,
                    argument: 0,
                    names: Vec::new(),
                });
            }
            TokenKind::Comma | TokenKind::Semicolon => {
                if let Some(call) = calls.last_mut() {
                    call.argument += 1;
                }
            }
            TokenKind::String if argument_start => {
                if let Some(call) = calls.last_mut()
                    && (call.next_name == Some(call.argument)
                        || (call.summarize && call.next_name.is_none()))
                    && let Some(literal) = token
                        .text
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                {
                    call.names.push(literal.replace(r#""""#, "\""));
                    call.next_name = Some(call.argument + 2);
                }
            }
            TokenKind::CloseParen => {
                if let Some(call) = calls.pop() {
                    names.extend(call.names.into_iter().map(|name| (name, token.end())));
                }
            }
            _ => {}
        }
        argument_start = matches!(
            token.kind,
            TokenKind::Comma | TokenKind::Semicolon | TokenKind::OpenParen
        );
        previous = token.text;
    }
    names
}

// The published rules recognize specific CALCULATE/FILTER and ratio patterns.
// Mask comments and quoted literals while retaining table names and field tokens.
fn expression_code(expr: &str) -> String {
    let mut out = String::from(expr);
    for token in dax::tokenize(expr).into_iter().rev() {
        if matches!(
            token.kind,
            TokenKind::Comment | TokenKind::String | TokenKind::DateTime
        ) {
            out.replace_range(token.start..token.end(), " ");
        }
    }
    out
}

static FILTER_COLUMN: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)CALCULATE(?:TABLE)?\s*\(\s*[^,]+,\s*FILTER\s*\(\s*'*[A-Z0-9 _]+'*\s*,\s*'*[A-Z0-9 _]+'*\[[A-Z0-9 _]+\]",
    )
});
static FILTER_MEASURE: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)CALCULATE(?:TABLE)?\s*\(\s*[^,]+,\s*FILTER\s*\(\s*'*[A-Z0-9 _]+'*\s*,\s*\[[^\]]+\]",
    )
});
static OFFSET_RATIO: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)[0-9]+\s*[-+]\s*(?:\(*\s*SUM\s*\(\s*'*[A-Z0-9 _]+'*\s*\[[A-Z0-9 _]+\]\s*\)\s*/|DIVIDE\s*\()",
    )
});

pub(super) fn division_operator(text: &str) -> bool {
    let mut previous = TokenKind::Eof;
    for token in dax::tokenize(text)
        .into_iter()
        .filter(|t| t.kind != TokenKind::Comment)
    {
        if token.text == "/" && matches!(previous, TokenKind::BracketName | TokenKind::CloseParen) {
            return true;
        }
        previous = token.kind;
    }
    false
}

pub(super) fn pattern(check: Check, text: &str) -> Option<bool> {
    let regex = match check {
        Check::OffsetRatio => &OFFSET_RATIO,
        Check::TableFilterOnColumn => &FILTER_COLUMN,
        Check::TableFilterOnMeasure => &FILTER_MEASURE,
        _ => return None,
    };
    Some(regex.as_ref().ok()?.is_match(&expression_code(text)))
}
