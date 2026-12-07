//! Argument positions in built-in DAX overloads that require a column.
//! Some similar-looking functions (including MAXA and MEDIAN) accept a measure.
use super::{Binding, K, ModelIndex, Range, RawRef, RowContexts};
use crate::{ObjectId, identity::fold_name};
use std::collections::{HashMap, HashSet};
use std::fmt;

/// The supplied argument type when a column reference was required.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArgumentKind {
    /// A named model or report measure.
    Measure,
    /// Another expression, such as a literal, VAR, or scalar calculation.
    Expression,
}

/// A proven mismatch at a column-only argument in an authored expression.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct InvalidColumnArgument {
    /// Built-in function name.
    pub function: String,
    /// One-based argument position.
    pub position: usize,
    /// Argument text as written.
    pub argument: String,
    /// Type of the supplied argument.
    pub actual: ArgumentKind,
}

impl fmt::Display for InvalidColumnArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} argument {} requires a column reference. ",
            self.function, self.position
        )?;
        if self.actual == ArgumentKind::Measure {
            write!(f, "{} is a measure.", self.argument)
        } else {
            write!(f, "Received {}.", self.argument)
        }
    }
}

/// Arity selects the overload, then the position selects its parameter.
/// Scalar alternatives and search values can themselves contain measures.
fn requires_column(name: &str, arity: usize, i: usize) -> bool {
    match name {
        "MAX"
        | "MIN"
        | "SUM"
        | "AVERAGE"
        | "COUNT"
        | "COUNTA"
        | "COUNTBLANK"
        | "DISTINCTCOUNT"
        | "DISTINCTCOUNTNOBLANK"
        | "PRODUCT"
        | "STDEV.P"
        | "STDEV.S"
        | "GEOMEAN"
        | "VAR.P"
        | "VAR.S"
        | "HASONEVALUE"
        | "HASONEFILTER"
        | "ISINSCOPE"
        | "FILTERS" => arity == 1,
        "SELECTEDVALUE" => i == 0 && arity <= 2,
        "LOOKUPVALUE" => arity >= 3 && (i == 0 || (i % 2 == 1 && i + 1 < arity)),
        "CONTAINS" => arity >= 3 && arity % 2 == 1 && i % 2 == 1,
        "RANK.EQ" => (2..=3).contains(&arity) && i == 1,
        "TREATAS" => i > 0,
        _ => false,
    }
}

impl RowContexts<'_, '_> {
    pub(super) fn invalid_arguments(
        &self,
        text: &str,
        index: &ModelIndex,
        bindings: &[Binding<'_>],
        report_measures: &HashSet<String>,
    ) -> Vec<InvalidColumnArgument> {
        if super::super::tokens_structural_error(self.tokens).is_some() {
            return Vec::new();
        }
        let fields: HashMap<_, _> = bindings
            .iter()
            .filter_map(|b| match b.raw() {
                RawRef::Field { span, .. } => Some((span.start, b)),
                _ => None,
            })
            .collect();
        let mut errors = Vec::new();
        for (open, call) in &self.calls {
            if self.tokens[*open].kind != K::OpenParen {
                continue;
            }
            for (i, arg) in call.args.iter().enumerate() {
                if !requires_column(&call.name, call.args.len(), i)
                    || index.resolve_function(&call.name).is_some()
                {
                    continue;
                }
                let Some(actual) = self.non_column(arg.clone(), index, &fields, report_measures)
                else {
                    continue;
                };
                let tokens = &self.tokens[arg.clone()];
                if let Some((first, last)) = tokens.first().zip(tokens.last()) {
                    errors.push(InvalidColumnArgument {
                        function: call.name.clone(),
                        position: i + 1,
                        argument: text[first.start..last.end()].into(),
                        actual,
                    });
                }
            }
        }
        errors
    }

    /// None means a column is possible or the reference already has a missing-field
    /// diagnostic. Grouping and unary plus preserve a column reference in DAX.
    fn non_column(
        &self,
        range: Range<usize>,
        index: &ModelIndex,
        fields: &HashMap<usize, &Binding<'_>>,
        report_measures: &HashSet<String>,
    ) -> Option<ArgumentKind> {
        let range = super::direct_argument(self.tokens, &self.calls, range);
        let arg = &self.tokens[range.clone()];
        let first = arg.first()?;
        if let Some(binding) = fields.get(&first.start)
            && let RawRef::Field { table, name, span } = binding.raw()
            && Some(span.end) == arg.last().map(|t| t.end())
        {
            return match binding {
                Binding::Bound { targets, .. }
                    if targets
                        .iter()
                        .all(|id| matches!(id, ObjectId::Measure { .. })) =>
                {
                    Some(ArgumentKind::Measure)
                }
                Binding::Unresolved { .. }
                    if table.is_none() && report_measures.contains(&fold_name(name)) =>
                {
                    Some(ArgumentKind::Measure)
                }
                _ => None,
            };
        }
        // A bare identifier may be a column-reference parameter of a model
        // function. A lexical VAR or a known model table cannot be one.
        if arg.len() == 1 && first.kind == K::Identifier {
            return (self.vars.contains_key(&range.start)
                || index.resolve_table(first.text).is_some())
            .then_some(ArgumentKind::Expression);
        }
        if arg
            .iter()
            .any(|t| matches!(t.kind, K::Unknown | K::QueryParameter))
        {
            return None;
        }
        Some(ArgumentKind::Expression)
    }
}
