//! Argument positions in built-in DAX overloads that require a column.
//! Some similar-looking functions (including MAXA and MEDIAN) accept a measure.
use super::super::date_args::DateFunction;
use super::{Binding, Call, K, ModelIndex, Range, RawRef, RowContexts, Token};
use crate::{ObjectId, identity::fold_name, model::WeeklyGrain};
use std::collections::{HashMap, HashSet};
use std::fmt;

/// The supplied argument type when a column reference was required.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArgumentKind {
    /// A named model or report measure.
    Measure,
    /// A named calendar whose primary category assignments are insufficient.
    Calendar,
    /// Another expression, such as a literal, VAR, or scalar calculation.
    Expression,
}

/// The alternatives accepted at this argument position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpectedArgument {
    /// A column reference.
    Column,
    /// A column or a table, depending on the overload.
    ColumnOrTable,
    /// A named TOM calendar.
    Calendar,
    /// A calendar with primary categories that uniquely identify a week.
    CalendarWithWeek,
    /// A week calendar with a day-level category.
    CalendarWithDay,
    /// A week calendar with the Date category itself assigned.
    CalendarWithDate,
}

impl ExpectedArgument {
    fn is_column(&self) -> bool {
        *self == Self::Column
    }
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
    /// Permitted input. The original JSON schema implies a column when omitted.
    #[serde(skip_serializing_if = "ExpectedArgument::is_column")]
    pub expected: ExpectedArgument,
    /// Type of the supplied argument.
    pub actual: ArgumentKind,
}

impl fmt::Display for InvalidColumnArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} argument {} requires {}. ",
            self.function,
            self.position,
            match self.expected {
                ExpectedArgument::Column => "a column reference",
                ExpectedArgument::ColumnOrTable => "a column or table",
                ExpectedArgument::Calendar => "a named calendar",
                ExpectedArgument::CalendarWithWeek =>
                    "a calendar that identifies a unique week (for example, Week or Year plus Week of Year)",
                ExpectedArgument::CalendarWithDay =>
                    "a week calendar with a primary day category (for example, Date or Day of Week)",
                ExpectedArgument::CalendarWithDate =>
                    "a week calendar with a primary column assigned to Date",
            }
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
        | "APPROXIMATEDISTINCTCOUNT"
        | "EARLIEST"
        | "RELATED"
        | "ISSUBTOTAL" => arity == 1,
        "EARLIER" => i == 0 && arity <= 2,
        "USERELATIONSHIP" | "PATH" => arity == 2,
        "CROSSFILTER" => arity == 3 && i < 2,
        "PARTITIONBY" | "MATCHBY" | "ROLLUPGROUP" => true,
        "ALL" | "ALLSELECTED" | "REMOVEFILTERS" | "ALLNOBLANKROW" => arity > 1,
        "SELECTEDVALUE" => i == 0 && arity <= 2,
        "LOOKUPVALUE" => arity >= 3 && (i == 0 || (i % 2 == 1 && i + 1 < arity)),
        "CONTAINS" => arity >= 3 && arity % 2 == 1 && i % 2 == 1,
        "RANK.EQ" => (2..=3).contains(&arity) && i == 1,
        "TREATAS" | "DEPENDON" | "ALLSELECTEDREMOVE" => i > 0,
        _ => false,
    }
}

impl Call {
    /// These functions return their first argument's column when given a direct
    /// column reference. Other overloads can return several calendar columns.
    pub(super) fn projected_column_input(&self) -> Option<ExpectedArgument> {
        match self.name.as_str() {
            "FILTERS" if self.args.len() == 1 => Some(ExpectedArgument::Column),
            "FIRSTNONBLANK" | "LASTNONBLANK" | "FIRSTDATE" | "LASTDATE" | "DATESMTD"
            | "DATESQTD" | "DATESYTD" | "STARTOFMONTH" | "STARTOFQUARTER" | "STARTOFYEAR"
            | "ENDOFMONTH" | "ENDOFQUARTER" | "ENDOFYEAR" | "NEXTDAY" | "NEXTMONTH"
            | "NEXTQUARTER" | "NEXTYEAR" | "PREVIOUSDAY" | "PREVIOUSMONTH" | "PREVIOUSQUARTER"
            | "PREVIOUSYEAR" | "SAMEPERIODLASTYEAR" | "DATEADD" | "DATESINPERIOD"
            | "DATESBETWEEN" | "PARALLELPERIOD" => Some(ExpectedArgument::ColumnOrTable),
            _ => None,
        }
    }

    // The series list follows MinResolution. In the six-argument form a
    // literal resolution makes the sixth argument unambiguously a series.
    pub(super) fn sampling_column(&self, i: usize, tokens: &[Token<'_>]) -> bool {
        self.args.len() >= 5
            && (matches!(i, 2 | 3)
                || (i == 5
                    && self.args.len() == 6
                    && matches!(&tokens[self.args[4].clone()], [t] if t.kind == K::Number)))
    }

    fn expected_argument(
        &self,
        i: usize,
        tokens: &[Token<'_>],
        direct: &[Token<'_>],
    ) -> Option<ExpectedArgument> {
        use ExpectedArgument::{Column, ColumnOrTable};
        let arity = self.args.len();
        let calendar = match self.name.as_str() {
            "STARTOFWEEK" | "ENDOFWEEK" | "DATESWTD" | "PREVIOUSWEEK" | "NEXTWEEK" => i == 0,
            "TOTALWTD" | "OPENINGBALANCEWEEK" | "CLOSINGBALANCEWEEK" => i == 1,
            name if i == 0 => DateFunction::named(name)
                .filter(|f| *f != DateFunction::DateDiff)
                .and_then(|f| self.args.get(f.interval_position()))
                .is_some_and(|r| matches!(&tokens[r.clone()], [t] if t.kind == K::Identifier && t.text.eq_ignore_ascii_case("WEEK"))),
            _ => false,
        };
        if calendar {
            return Some(ExpectedArgument::Calendar);
        }
        if i == 0
            && let Some(input) = self.projected_column_input()
        {
            return Some(input);
        }
        if requires_column(&self.name, arity, i) {
            return Some(Column);
        }
        let arg = &tokens[self.args[i].clone()];
        let rollup = matches!(arg, [name, open, ..] if open.kind == K::OpenParen && (name.text.eq_ignore_ascii_case("ROLLUPGROUP") || name.text.eq_ignore_ascii_case("ROLLUP")));
        let bare_field = matches!(direct, [field] if field.kind == K::BracketName);
        let qualified_field = matches!(direct, [table, field] if matches!(table.kind, K::Identifier | K::QuotedTable) && field.kind == K::BracketName);
        match self.name.as_str() {
            "GROUPBY" | "SUMMARIZE" if i > 0 && i < self.first_extension && !rollup => Some(Column),
            "ROLLUP" if !rollup => Some(Column),
            "SAMPLEAXISWITHLOCALMINMAX" if self.sampling_column(i, tokens) => Some(Column),
            "ROLLUPADDISSUBTOTAL"
                if !rollup
                    && self.args.get(i + 1).is_some_and(
                        |next| matches!(&tokens[next.clone()], [t] if t.kind == K::String),
                    ) =>
            {
                Some(Column)
            }
            // The engine accepts a qualified measure in LINEST and a bare
            // measure in the A-aggregates, MEDIAN and percentiles.
            "LINEST"
                if arity >= 2 && !qualified_field && (i < 2 || i + 1 < arity || bare_field) =>
            {
                Some(Column)
            }
            "MEDIAN" | "MAXA" | "MINA" | "AVERAGEA" if arity == 1 && !bare_field => Some(Column),
            "PERCENTILE.INC" | "PERCENTILE.EXC" if i == 0 && arity == 2 && !bare_field => {
                Some(Column)
            }
            "VALUES" | "DISTINCT" | "ISFILTERED" | "ISCROSSFILTERED" | "ALL" | "ALLSELECTED"
            | "ALLNOBLANKROW" | "REMOVEFILTERS"
                if arity == 1 =>
            {
                Some(ColumnOrTable)
            }
            "ALLEXCEPT" if i > 0 => Some(ColumnOrTable),
            "SUMMARIZECOLUMNS" | "GROUPCROSSAPPLY" | "GROUPCROSSAPPLYTABLE" | "FILTERCLUSTER"
                if i < self.first_extension =>
            {
                Some(ColumnOrTable)
            }
            "FIRSTNONBLANKVALUE" | "LASTNONBLANKVALUE" if i == 0 => Some(ColumnOrTable),
            "OPENINGBALANCEMONTH"
            | "OPENINGBALANCEQUARTER"
            | "OPENINGBALANCEYEAR"
            | "CLOSINGBALANCEMONTH"
            | "CLOSINGBALANCEQUARTER"
            | "CLOSINGBALANCEYEAR"
            | "TOTALMTD"
            | "TOTALQTD"
            | "TOTALYTD"
                if i == 1 =>
            {
                Some(ColumnOrTable)
            }
            "ROLLUPISSUBTOTAL" if arity == 2 && !rollup => Some(Column),
            "ADDMISSINGITEMS" | "ROLLUPISSUBTOTAL" => Some(ColumnOrTable),
            _ => None,
        }
    }
}

impl RowContexts<'_, '_> {
    pub(super) fn invalid_arguments(
        &self,
        text: &str,
        index: &ModelIndex,
        bindings: &[Binding<'_>],
        report_measures: &HashSet<String>,
        udf: bool,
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
            if call.name.is_empty()
                || self.tokens[*open].kind != K::OpenParen
                || index.resolve_function(&call.name).is_some()
            {
                continue;
            }
            for (i, arg) in call.args.iter().enumerate() {
                let direct = super::direct_argument(self.tokens, &self.calls, arg.clone());
                let Some(expected) =
                    call.expected_argument(i, self.tokens, &self.tokens[direct.clone()])
                else {
                    continue;
                };
                let actual = self.non_column(direct.clone(), index, &fields, report_measures);
                let (expected, actual) = if expected == ExpectedArgument::Calendar {
                    let Some(mismatch) = self.calendar_mismatch(call, direct, index, udf, actual)
                    else {
                        continue;
                    };
                    mismatch
                } else if let Some(actual) = actual {
                    (expected, actual)
                } else {
                    continue;
                };
                // A resolved measure is scalar. More complex expressions and VARs
                // can produce tables, so leave those mixed overloads to the engine.
                if expected == ExpectedArgument::ColumnOrTable && actual != ArgumentKind::Measure {
                    continue;
                }
                let tokens = &self.tokens[arg.clone()];
                if let Some((first, last)) = tokens.first().zip(tokens.last()) {
                    errors.push(InvalidColumnArgument {
                        function: call.name.clone(),
                        position: i + 1,
                        argument: text[first.start..last.end()].into(),
                        actual,
                        expected,
                    });
                }
            }
        }
        errors
    }

    fn calendar_mismatch(
        &self,
        call: &Call,
        direct: Range<usize>,
        index: &ModelIndex,
        udf: bool,
        actual: Option<ArgumentKind>,
    ) -> Option<(ExpectedArgument, ArgumentKind)> {
        if let [t] = &self.tokens[direct.clone()]
            && matches!(t.kind, K::QuotedTable | K::Identifier)
            && !self.vars.contains_key(&direct.start)
        {
            let name = super::unescape_name(if t.kind == K::QuotedTable {
                super::refs::quoted_inner(t.text)
            } else {
                t.text
            });
            if let Some(grain) = index.weekly_grain(&name) {
                let missing = match (grain, call.name.as_str()) {
                    (WeeklyGrain::NoWeek, _) => ExpectedArgument::CalendarWithWeek,
                    (WeeklyGrain::Week | WeeklyGrain::UniqueDay, "DATESINPERIOD") => {
                        ExpectedArgument::CalendarWithDate
                    }
                    (
                        WeeklyGrain::Week,
                        "STARTOFWEEK" | "ENDOFWEEK" | "OPENINGBALANCEWEEK" | "CLOSINGBALANCEWEEK",
                    ) => ExpectedArgument::CalendarWithDay,
                    _ => return None,
                };
                return Some((missing, ArgumentKind::Calendar));
            }
            if udf && t.kind == K::Identifier && index.resolve_table(&name).is_none() {
                return None;
            }
        }
        Some((
            ExpectedArgument::Calendar,
            actual.unwrap_or(ArgumentKind::Expression),
        ))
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
