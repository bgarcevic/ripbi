//! DAX column parameters whose namespace is the projected visual matrix.
use super::{K, RowContexts, Token, direct_argument};
use crate::dax::{refs, tokenize, unescape_name};
use crate::report::{VisualCalculations, VisualFieldRole};
use crate::{DaxExpressionKind, NameKey};

pub(crate) fn visual_only(name: &str) -> bool {
    matches!(
        name,
        "LOOKUP"
            | "LOOKUPWITHTOTALS"
            | "ISATLEVEL"
            | "FIRST"
            | "LAST"
            | "NEXT"
            | "PREVIOUS"
            | "MOVINGAVERAGE"
            | "RUNNINGSUM"
            | "RANGE"
            | "EXPAND"
            | "EXPANDALL"
            | "COLLAPSE"
            | "COLLAPSEALL"
    )
}

/// An axis can traverse multiple directions, e.g. ROWS COLUMNS ROWPAGES.
fn is_axis(tokens: &[Token<'_>]) -> bool {
    !tokens.is_empty()
        && tokens.iter().all(|t| {
            ["ROWS", "COLUMNS", "ROWPAGES"]
                .iter()
                .any(|axis| t.text.eq_ignore_ascii_case(axis))
        })
}

/// A direct reference in a column slot is resolved against this visual's
/// projections, independently of same-named fields in the model.
pub(crate) fn visual_errors(expression: &str, shape: &VisualCalculations) -> Vec<String> {
    let mut tokens = tokenize(expression);
    tokens.retain(|t| t.kind != K::Comment);
    if super::super::tokens_structural_error(&tokens).is_some() {
        return Vec::new();
    }
    let syntax = RowContexts::new(&tokens, DaxExpressionKind::ReportMeasure);
    let mut errors = Vec::new();
    for call in syntax.calls.values().filter(|c| visual_only(&c.name)) {
        let arity = call.args.len();
        if call.name == "ISATLEVEL" && arity > 1 {
            errors.push("ISATLEVEL requires exactly one grouping column.".into());
            continue;
        }
        if call.name == "MOVINGAVERAGE" && arity < 2 {
            errors.push("MOVINGAVERAGE requires a visual column and a window size.".into());
            continue;
        }
        for (i, range) in call.args.iter().enumerate() {
            if range.is_empty() {
                if i == 0 {
                    errors.push(format!("{} requires a first argument.", call.name));
                } else if matches!(call.name.as_str(), "LOOKUP" | "LOOKUPWITHTOTALS") {
                    errors.push(format!(
                        "{} argument {} is missing from its coordinate/value pair.",
                        call.name,
                        i + 1
                    ));
                }
                continue;
            }
            let direct = direct_argument(&tokens, &syntax.calls, range.clone());
            let arg = &tokens[direct];
            let bare = match arg {
                [t] if t.kind == K::BracketName => Some(unescape_name(refs::quoted_inner(t.text))),
                _ => None,
            };
            let dimension = match call.name.as_str() {
                "ISATLEVEL" if i == 0 => true,
                "LOOKUP" | "LOOKUPWITHTOTALS" if i == 0 && bare.is_some() => false,
                "LOOKUP" | "LOOKUPWITHTOTALS" if i % 2 == 1 => {
                    if i + 1 == call.args.len() {
                        if call.name == "LOOKUP"
                            && matches!(arg, [t] if t.text.eq_ignore_ascii_case("INFERRED") || t.text.eq_ignore_ascii_case("EXPLICIT"))
                        {
                            continue;
                        }
                        errors.push(format!(
                            "{} argument {} requires a coordinate and its lookup value.",
                            call.name,
                            i + 1
                        ));
                        continue;
                    }
                    false
                }
                "MOVINGAVERAGE" | "RUNNINGSUM" | "FIRST" | "LAST" | "NEXT" | "PREVIOUS"
                    if i == 0 =>
                {
                    false
                }
                // Optional navigation parameters also accept keywords and numbers.
                // A direct field here selects a grouping level.
                "COLLAPSE" | "EXPAND"
                    if arity == 1 || i == 1 && !is_axis(&tokens[call.args[0].clone()]) =>
                {
                    if is_axis(arg) {
                        continue;
                    }
                    true
                }
                "COLLAPSE" | "EXPAND" if i > 1 && bare.is_some() => true,
                "FIRST" | "LAST" | "RUNNINGSUM" | "RANGE" | "NEXT" | "PREVIOUS"
                    if i > 0 && bare.is_some() =>
                {
                    true
                }
                "MOVINGAVERAGE" if i >= 2 && bare.is_some() => true,
                "EXPANDALL" | "COLLAPSEALL" if (arity == 1 || i == 1) && !is_axis(arg) => {
                    errors.push(format!(
                        "{} argument {} requires a visual axis.",
                        call.name,
                        i + 1
                    ));
                    continue;
                }
                _ => continue,
            };
            let written = &expression[tokens[range.start].start..tokens[range.end - 1].end()];
            let message = if let Some(name) = bare {
                match shape.fields.get(&NameKey::new(name.as_ref())) {
                    Some(VisualFieldRole::Value) if dimension => {
                        Some("is a value rather than a grouping level")
                    }
                    None if shape.complete => Some("is absent from this visual"),
                    _ => None,
                }
            } else if dimension {
                Some("must be an unqualified visual grouping column")
            } else {
                Some("must be an unqualified visual column")
            };
            if let Some(message) = message {
                errors.push(format!(
                    "{} argument {} ({written}) {message}.",
                    call.name,
                    i + 1
                ));
            }
        }
    }
    errors.sort();
    errors.dedup();
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_visual_columns_and_grouping_levels_in_their_argument_positions() {
        let mut shape = VisualCalculations {
            fields: [
                (NameKey::new("Year"), VisualFieldRole::Grouping),
                (NameKey::new("Sales"), VisualFieldRole::Value),
            ]
            .into(),
            complete: true,
            ..Default::default()
        };
        for expression in [
            "ISATLEVEL(+([year]))",
            "LOOKUP([Sales])",
            "LOOKUP([Sales],[Sales],10)",
            "LOOKUP(SUM([Sales]),[Year],2024,[Year],2024,INFERRED)",
            "LOOKUPWITHTOTALS([Sales],[Year],2024)",
            "FIRST(([Sales]))",
            "LAST([Sales],[Year])",
            "NEXT([Sales],1,ROWS)",
            "PREVIOUS([Sales],1,[Year])",
            "MOVINGAVERAGE([Sales],2)",
            "RUNNINGSUM([Sales],ROWS,ORDERBY([Year]))",
            "COUNTROWS(RANGE(1,[Year]))",
            "CALCULATE(SUM([Sales]),COLLAPSE(ROWS,2))",
            "EXPANDALL(SUM([Sales]),ROWS COLUMNS)",
            "CALCULATE(SUM([Sales]),COLLAPSE([Year]))",
            "CALCULATE(SUM([Sales]),EXPANDALL(ROWS))",
            "COLLAPSE(SUM([Sales]),[Year])",
            "COLLAPSEALL(SUM([Sales]),COLUMNS)",
            "EXPAND(SUM([Sales]),[Year])",
            "EXPANDALL(SUM([Sales]),ROWS)",
        ] {
            assert!(visual_errors(expression, &shape).is_empty(), "{expression}");
        }
        for expression in [
            "ISATLEVEL()",
            "ISATLEVEL([Year],[Year])",
            "LOOKUP([Sales],[Year],)",
            "LOOKUP([Sales],,2024)",
            "CALCULATE(SUM([Sales]),COLLAPSE([Sales]))",
            "CALCULATE(SUM([Sales]),EXPANDALL([Year]))",
            "COLLAPSE(SUM([Sales]),'Grid'[Year])",
            "COLLAPSE(SUM([Sales]),[Year]+0)",
            "MOVINGAVERAGE([Sales])",
            "ISATLEVEL([Sales])",
            "ISATLEVEL('Grid'[Year])",
            "ISATLEVEL([Gone])",
            "LOOKUP([Sales],[Year])",
            "LOOKUP([Sales],[Year]+0,2024)",
            "LOOKUP([Gone],[Year],2024)",
            "LOOKUPWITHTOTALS([Sales],[Year],2024,INFERRED)",
            "FIRST([Sales]+1)",
            "LAST([Sales]+1)",
            "NEXT([Sales],[Sales])",
            "PREVIOUS([Sales],1,[Sales])",
            "MOVINGAVERAGE([Sales],2,TRUE(),[Sales])",
            "RUNNINGSUM([Sales],[Sales])",
            "COUNTROWS(RANGE(1,TRUE(),[Sales]))",
            "COLLAPSE(SUM([Sales]),[Sales])",
            "COLLAPSEALL(SUM([Sales]),[Year])",
            "EXPAND(SUM([Sales]),[Sales])",
            "EXPANDALL(SUM([Sales]),[Year])",
        ] {
            assert_eq!(visual_errors(expression, &shape).len(), 1, "{expression}");
        }
        shape.complete = false;
        assert!(visual_errors("ISATLEVEL([Runtime level])", &shape).is_empty());
        assert_eq!(visual_errors("ISATLEVEL(1+2)", &shape).len(), 1);
    }
}
