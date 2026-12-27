//! Column lookup context for references in authored DAX expressions.
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    ops::Range,
};

use super::{Binding, RawRef, Token, TokenKind as K, bind, refs, tokenize, unescape_name};
use crate::{DaxExpressionKind as Kind, DaxExpressionRef, ModelIndex, TabularDatabase};

mod arguments;
mod visual;
pub use arguments::{ArgumentKind, ExpectedArgument, InvalidColumnArgument};
pub(crate) use visual::{visual_errors, visual_only};

/// Bind the references in a model or report expression, in source order. The
/// containing table identifies the owner. An iterator can establish a different
/// row table, and calculation-group expressions have no implicit column table.
#[must_use]
pub fn bind_expression<'a>(
    db: &TabularDatabase,
    index: &ModelIndex,
    expression: &DaxExpressionRef<'a>,
) -> Vec<Binding<'a>> {
    analyze(db, index, expression, None).0
}

/// Bind fields and validate built-in calls for an authored DAX artifact.
pub(crate) fn analyze<'s>(
    db: &TabularDatabase,
    index: &ModelIndex,
    expression: &DaxExpressionRef<'s>,
    report_measures: Option<&HashSet<String>>,
) -> (Vec<Binding<'s>>, Vec<InvalidColumnArgument>) {
    let default_table = match expression.kind {
        Kind::CalculationItem
        | Kind::CalculationItemFormatString
        | Kind::CalculationGroupNoSelection
        | Kind::CalculationGroupNoSelectionFormatString
        | Kind::CalculationGroupMultipleOrEmptySelection
        | Kind::CalculationGroupMultipleOrEmptySelectionFormatString => None,
        _ => expression.home_table,
    };
    analyze_text(
        db,
        index,
        expression.text,
        default_table,
        Some(expression.kind),
        report_measures,
    )
}

/// A query has no home table, but its iterators still introduce row scopes.
pub(crate) fn bind_query<'s>(
    db: &TabularDatabase,
    index: &ModelIndex,
    text: &'s str,
) -> Vec<Binding<'s>> {
    analyze_text(db, index, text, None, None, None).0
}

/// MEASURE declarations in the DEFINE block override model measures for
/// this query alone. Reuse the extractor's decoded identities so comments,
/// quoted table names and doubled brackets have the usual meaning.
fn query_measures(
    tokens: &[Token<'_>],
    refs: &[RawRef<'_>],
    index: &ModelIndex,
) -> HashSet<crate::FieldRef> {
    let declarations: HashSet<_> = tokens
        .windows(4)
        .take_while(|w| !w[0].text.eq_ignore_ascii_case("EVALUATE"))
        .filter(|w| {
            w[0].text.eq_ignore_ascii_case("MEASURE")
                && matches!(w[1].kind, K::Identifier | K::QuotedTable)
                && w[2].kind == K::BracketName
                && w[3].text == "="
        })
        .map(|w| w[1].start)
        .collect();
    let mut locals = HashSet::new();
    for raw in refs {
        if let RawRef::Field {
            table: Some(table),
            span,
            ..
        } = raw
            && declarations.contains(&span.start)
            && index.resolve_table(&unescape_name(table)).is_some()
            && let Some(field) = raw.to_field_ref()
        {
            locals.insert(crate::FieldRef {
                name: field.name.clone(),
                table: None,
            });
            locals.insert(field);
        }
    }
    locals
}

fn analyze_text<'s>(
    db: &TabularDatabase,
    index: &ModelIndex,
    text: &'s str,
    default_table: Option<&str>,
    kind: Option<Kind>,
    report_measures: Option<&HashSet<String>>,
) -> (Vec<Binding<'s>>, Vec<InvalidColumnArgument>) {
    let mut tokens = tokenize(text);
    tokens.retain(|t| t.kind != K::Comment);
    let refs = refs::extract(&tokens);
    let locals = if kind.is_none()
        && tokens
            .first()
            .is_some_and(|t| t.text.eq_ignore_ascii_case("DEFINE"))
    {
        query_measures(&tokens, &refs, index)
    } else {
        HashSet::new()
    };
    if report_measures.is_none()
        && locals.is_empty()
        && !refs
            .iter()
            .any(|r| matches!(r, RawRef::Field { table: None, .. }))
    {
        return (
            refs.into_iter()
                .map(|r| bind(db, index, default_table, r))
                .collect(),
            Vec::new(),
        );
    }
    let syntax = RowContexts::new(
        &tokens,
        matches!(kind, Some(Kind::CalculatedColumn | Kind::RlsFilter)),
    );
    let mut bindings: Vec<_> =
        refs.into_iter()
            .map(|raw| {
                if let RawRef::Field {
                    table: None,
                    name,
                    ref span,
                } = raw
                    && let Some(input) = syntax.at_field.get(&span.start)
                {
                    match syntax.column(input.clone(), name, index, 0, &Cell::new(0)) {
                        Column::Table(table) => {
                            return bind(db, index, Some(&unescape_name(table)), raw);
                        }
                        Column::Local => return Binding::Local { raw },
                        Column::Unknown => {
                            let mut candidates =
                                bind(db, index, None, raw.clone()).targets().to_vec();
                            candidates.extend(index.resolve_columns(name).into_iter().filter_map(
                                |column| db.object_id(crate::Resolved::Column(column)),
                            ));
                            // UNION aligns by position. In later inputs even a differently
                            // named column may supply this field.
                            for table in syntax.positional_tables(input.clone(), index) {
                                if let Some(table) = db.tables.get(table.0) {
                                    candidates.extend(table.columns.iter().map(|column| {
                                        crate::ObjectId::Column {
                                            table: table.name.as_str().into(),
                                            column: column.name.as_str().into(),
                                        }
                                    }));
                                }
                            }
                            candidates.sort();
                            candidates.dedup();
                            return Binding::UnknownRow { raw, candidates };
                        }
                        Column::Absent => return bind(db, index, None, raw),
                    }
                }
                bind(db, index, default_table, raw)
            })
            .collect();
    if !locals.is_empty() {
        for binding in &mut bindings {
            if binding
                .raw()
                .to_field_ref()
                .is_some_and(|field| locals.contains(&field))
            {
                // In an iterator a real row column can still be a candidate.
                // Keep those candidates when the measure name is shadowed.
                match binding {
                    Binding::Bound { targets, .. }
                    | Binding::UnknownRow {
                        candidates: targets,
                        ..
                    } => {
                        targets.retain(|id| !matches!(id, crate::ObjectId::Measure { .. }));
                    }
                    Binding::Unresolved { .. } | Binding::Local { .. } => {}
                }
                if binding.targets().is_empty() {
                    *binding = Binding::Local {
                        raw: binding.raw().clone(),
                    };
                }
            }
        }
    }
    let invalid = report_measures.map_or_else(Vec::new, |measures| {
        syntax.invalid_arguments(
            text,
            index,
            &bindings,
            measures,
            kind == Some(Kind::Function),
        )
    });
    (bindings, invalid)
}

enum Column<'a> {
    Table(&'a str),
    /// A projected value. Its defining expression supplies its dependencies.
    Local,
    Absent,
    Unknown,
}

/// Each call owns its delimited argument ranges. Row contexts point to the
/// table argument, so nested calls and lexical variables use the same lookup.
struct Call {
    name: String,
    args: Vec<Range<usize>>,
    first_extension: usize,
    end: usize,
}

impl Call {
    /// Argument supplying the unchanged output columns. The function can
    /// filter, sort, deduplicate or navigate the rows.
    fn preserved_input(&self) -> Option<&Range<usize>> {
        let arg = match self.name.as_str() {
            "FILTER" | "CALCULATETABLE" | "KEEPFILTERS" | "DISTINCT" | "VALUES" | "EXCEPT"
            | "INTERSECT" | "EVALUATEANDLOG" => 0,
            "TOPN" | "SAMPLE" | "INDEX" | "OFFSET" => 1,
            "TOPNSKIP" => 2,
            "WINDOW" => 4,
            _ => return None,
        };
        self.args.get(arg)
    }

    fn field_input(
        &self,
        arg: usize,
        tokens: &[Token<'_>],
        calls: &HashMap<usize, Call>,
    ) -> Option<Range<usize>> {
        // LOOKUPVALUE's bare search columns use the result column's table.
        // Its search values and optional alternate result stay in the caller's context.
        if self.name == "LOOKUPVALUE" && arg % 2 == 1 && arg + 1 < self.args.len() {
            let result = direct_argument(tokens, calls, self.args.first()?.clone());
            if let [table, column] = &tokens[result.clone()]
                && matches!(table.kind, K::QuotedTable | K::Identifier)
                && column.kind == K::BracketName
            {
                return Some(result.start..result.start + 1);
            }
        }

        // A subtotal flag such as [IsTotal] is a column of the grouped
        // table passed to ADDMISSINGITEMS, even when a model measure shares its name.
        if self.name == "ADDMISSINGITEMS"
            && let Some(clause) = self.args.get(arg)
            && tokens
                .get(clause.start)
                .is_some_and(|t| t.text.eq_ignore_ascii_case("ROLLUPISSUBTOTAL"))
        {
            return Some(
                self.args[..arg]
                    .iter()
                    .find(|r| {
                        tokens[r.start]
                            .text
                            .eq_ignore_ascii_case("SUMMARIZECOLUMNS")
                    })
                    .cloned()
                    .unwrap_or(clause.start..clause.start),
            );
        }

        // A window clause can refer to an extension column in its relation.
        // An omitted or implicit relation leaves that lineage unknown.
        if let Some(clause) = self.args.get(arg)
            && matches!(&tokens[clause.clone()], [name, open, ..] if open.kind == K::OpenParen
                && ["MATCHBY", "PARTITIONBY", "ORDERBY"].iter().any(|n| name.text.eq_ignore_ascii_case(n)))
        {
            let relation = match self.name.as_str() {
                "INDEX" | "OFFSET" | "RANK" => Some(1),
                "WINDOW" => Some(4),
                "ROWNUMBER" => Some(0),
                _ => None,
            };
            if let Some(i) = relation {
                return Some(
                    self.args
                        .get(i)
                        .filter(|r| r.start < clause.start)
                        .cloned()
                        .unwrap_or(clause.start..clause.start),
                );
            }
        }

        let input = match self.name.as_str() {
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" | "PRODUCTX"
            | "FILTER" | "RANKX" | "GENERATE" | "GENERATEALL" | "MEDIANX" | "PERCENTILEX.INC"
            | "PERCENTILEX.EXC" | "STDEVX.P" | "STDEVX.S" | "VARX.P" | "VARX.S" | "GEOMEANX"
                if arg == 1 =>
            {
                0
            }
            "ADDCOLUMNS" | "SELECTCOLUMNS" if arg >= 1 => 0,
            "CONTAINS" if arg % 2 == 1 => 0,
            "SAMPLEAXISWITHLOCALMINMAX" if self.sampling_column(arg, tokens) => 1,
            "GROUPBY" | "SUMMARIZE" if arg > 0 && arg < self.first_extension => 0,
            "CONCATENATEX" if arg % 2 == 1 => 0,
            "TOPN" | "SAMPLE" if arg >= 2 && arg.is_multiple_of(2) => 1,
            "TOPNSKIP" if arg >= 3 && arg % 2 == 1 => 2,
            "XIRR" | "XNPV" if matches!(arg, 1 | 2) => 0,
            _ => return None,
        };
        self.args.get(input).cloned()
    }
}

/// Grouping and unary plus preserve a direct column reference in DAX.
fn direct_argument(
    tokens: &[Token<'_>],
    calls: &HashMap<usize, Call>,
    mut range: Range<usize>,
) -> Range<usize> {
    while !range.is_empty() {
        let first = tokens[range.start];
        if first.text == "+" {
            range.start += 1;
        } else if first.kind == K::OpenParen
            && calls.get(&range.start).is_some_and(|c| c.end == range.end)
        {
            range.start += 1;
            range.end -= 1;
        } else {
            break;
        }
    }
    range
}

struct RowContexts<'t, 's> {
    tokens: &'t [Token<'s>],
    /// Indexed by the opening parenthesis (also includes grouping parentheses).
    calls: HashMap<usize, Call>,
    vars: HashMap<usize, Range<usize>>,
    at_field: HashMap<usize, Range<usize>>,
    groups: HashMap<usize, Range<usize>>,
}

impl<'t, 's> RowContexts<'t, 's> {
    fn new(tokens: &'t [Token<'s>], has_outer_row: bool) -> Self {
        let mut calls = HashMap::new();
        let mut stack = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            match t.kind {
                K::OpenParen | K::OpenBrace => stack.push((i, i + 1, Vec::new())),
                K::Comma | K::Semicolon => {
                    if let Some((_, start, args)) = stack.last_mut() {
                        args.push(*start..i);
                        *start = i + 1;
                    }
                }
                K::CloseParen | K::CloseBrace => {
                    if let Some((open, start, mut args)) = stack.pop() {
                        args.push(start..i);
                        let name = open
                            .checked_sub(1)
                            .and_then(|j| tokens.get(j))
                            .filter(|t| t.kind == K::Identifier)
                            .map_or_else(String::new, |t| t.text.to_ascii_uppercase());
                        calls.insert(
                            open,
                            Call {
                                first_extension: args.iter().position(|a| matches!(&tokens[a.clone()], [t] if t.kind == K::String)).unwrap_or(args.len()),
                                name,
                                args,
                                end: i + 1,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        let mut starts = HashMap::new();
        let mut group_starts = HashMap::new();
        let mut earlier_fields = HashMap::new();
        for call in calls.values() {
            if matches!(call.name.as_str(), "EARLIER" | "EARLIEST")
                && let Some(arg) = call.args.first()
            {
                let field = direct_argument(tokens, &calls, arg.clone());
                if matches!(&tokens[field.clone()], [t] if t.kind == K::BracketName) {
                    earlier_fields.insert(field.start, call);
                }
            }
            if call.name == "GROUPBY"
                && let Some(input) = call.args.first()
            {
                group_starts.insert(input.start, (call.end, input));
            }
            for (i, arg) in call.args.iter().enumerate() {
                if let Some(input) = call.field_input(i, tokens, &calls)
                    && !arg.is_empty()
                {
                    starts.insert(arg.start, (arg.end, input));
                }
            }
        }
        let mut active: Vec<(usize, Range<usize>)> = Vec::new();
        let mut at_field = HashMap::new();
        let mut groups = HashMap::new();
        let mut active_groups: Vec<(usize, &Range<usize>)> = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            while active_groups.last().is_some_and(|(end, _)| *end <= i) {
                active_groups.pop();
            }
            if let Some(&entry) = group_starts.get(&i) {
                active_groups.push(entry);
            }
            if t.kind == K::Identifier
                && t.text.eq_ignore_ascii_case("CURRENTGROUP")
                && let Some((_, input)) = active_groups.last()
            {
                groups.insert(i, (*input).clone());
            }
            while active.last().is_some_and(|(end, _)| *end <= i) {
                active.pop();
            }
            if let Some(entry) = starts.remove(&i) {
                active.push(entry);
            }
            if t.kind != K::BracketName {
                continue;
            }
            // EARLIER skips row contexts from the inside out. With no
            // enclosing iterator left, normal binding uses the owner's row.
            let source = match earlier_fields.get(&i) {
                Some(call) if call.name == "EARLIEST" && has_outer_row => None,
                Some(call) if call.name == "EARLIEST" => {
                    active.first().filter(|_| active.len() > 1)
                }
                Some(call) => {
                    let offset =
                        call.args
                            .get(1)
                            .map_or(Some(1), |arg| match &tokens[arg.clone()] {
                                [n] if n.kind == K::Number => n.text.parse::<usize>().ok(),
                                _ => None,
                            });
                    if let Some(n) = offset {
                        active.iter().rev().nth(n)
                    } else {
                        at_field.insert(t.start, i..i);
                        continue;
                    }
                }
                None => active.last(),
            };
            if let Some((_, source)) = source {
                at_field.insert(t.start, source.clone());
            }
        }
        Self {
            tokens,
            calls,
            at_field,
            groups,
            vars: super::variables::sources(tokens),
        }
    }

    /// Discover model tables that may contribute differently named positional
    /// columns. Follow lexical initializers even outside the iterator argument.
    fn positional_tables(
        &self,
        input: Range<usize>,
        index: &ModelIndex,
    ) -> HashSet<crate::model::index::TableHandle> {
        let mut tables = HashSet::new();
        let mut pending = vec![(input, false)];
        let mut visited = HashSet::new();
        while let Some((range, positional)) = pending.pop() {
            for i in range {
                if !visited.insert((i, positional)) {
                    continue;
                }
                if let Some(init) = self.vars.get(&i) {
                    pending.push((init.clone(), positional));
                }
                if let Some(call) = self.calls.get(&i)
                    && call.name == "UNION"
                {
                    pending.extend(call.args.iter().skip(1).map(|r| (r.clone(), true)));
                }
                let t = self.tokens[i];
                if positional && matches!(t.kind, K::Identifier | K::QuotedTable) {
                    let name = if t.kind == K::QuotedTable {
                        refs::quoted_inner(t.text)
                    } else {
                        t.text
                    };
                    if let Some(table) = index.resolve_table(&unescape_name(name)) {
                        tables.insert(table);
                    }
                }
            }
        }
        tables
    }

    /// UNION's positional alignment is unambiguous when every branch retains
    /// the complete schema of the same model table.
    fn whole_table(
        &self,
        mut range: Range<usize>,
        index: &ModelIndex,
    ) -> Option<crate::model::index::TableHandle> {
        for _ in 0..96 {
            let tokens = &self.tokens[range.clone()];
            if let Some(source) = self.vars.get(&range.start) {
                range = source.clone();
                continue;
            }
            if let [table] = tokens {
                let name = match table.kind {
                    K::Identifier => table.text,
                    K::QuotedTable => refs::quoted_inner(table.text),
                    _ => return None,
                };
                return index.resolve_table(&unescape_name(name));
            }
            let grouped = tokens.first()?.kind == K::OpenParen;
            let call = self
                .calls
                .get(&(range.start + usize::from(!grouped)))
                .filter(|c| c.end == range.end)?;
            range = if grouped {
                call.args.first()?
            } else {
                call.preserved_input()?
            }
            .clone();
        }
        None
    }

    fn column(
        &self,
        range: Range<usize>,
        field: &str,
        index: &ModelIndex,
        depth: usize,
        steps: &Cell<usize>,
    ) -> Column<'s> {
        if depth > 96 || steps.get() >= 512 {
            return Column::Unknown;
        }
        steps.set(steps.get() + 1);
        let tokens = &self.tokens[range.clone()];
        let from =
            |input: &Range<usize>| self.column(input.clone(), field, index, depth + 1, steps);
        if let Some(source) = self.vars.get(&range.start)
            && (tokens.len() == 1
                || tokens
                    .first()
                    .is_some_and(|t| t.text.eq_ignore_ascii_case("VAR")))
        {
            return from(source);
        }
        if let [table] = tokens
            && matches!(table.kind, K::Identifier | K::QuotedTable)
        {
            let name = table
                .text
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
                .unwrap_or(table.text);
            return if index.resolve_column(&unescape_name(name), field).is_some() {
                Column::Table(name)
            } else if index.resolve_table(&unescape_name(name)).is_some() {
                Column::Absent
            } else {
                Column::Unknown
            };
        }
        if let [table, column] = tokens
            && matches!(table.kind, K::Identifier | K::QuotedTable)
            && column.kind == K::BracketName
        {
            return if same_name(refs::quoted_inner(column.text), field) {
                self.column(range.start..range.start + 1, field, index, depth + 1, steps)
            } else {
                Column::Absent
            };
        }
        if tokens.first().is_some_and(|t| t.kind == K::OpenBrace) {
            return if field.eq_ignore_ascii_case("Value")
                || field
                    .get(..5)
                    .is_some_and(|s| s.eq_ignore_ascii_case("Value"))
                    && field.get(5..).is_some_and(|s| s.parse::<usize>().is_ok())
            {
                Column::Local
            } else {
                Column::Absent
            };
        }
        let grouped = tokens.first().is_some_and(|t| t.kind == K::OpenParen);
        let Some(call) = self
            .calls
            .get(&(range.start + usize::from(!grouped)))
            .filter(|c| c.end == range.end)
        else {
            return Column::Unknown;
        };
        let Some(first) = call.args.first() else {
            return Column::Unknown;
        };
        if grouped {
            return from(first);
        }
        if let Some(input) = call.preserved_input() {
            return from(input);
        }
        if call.projected_column_input().is_some() {
            let input = direct_argument(self.tokens, &self.calls, first.clone());
            return match &self.tokens[input.clone()] {
                [table, column]
                    if matches!(table.kind, K::Identifier | K::QuotedTable)
                        && column.kind == K::BracketName =>
                {
                    from(&input)
                }
                _ => Column::Unknown,
            };
        }
        let named = |arg: &Range<usize>| {
            let [token] = &self.tokens[arg.clone()] else {
                return false;
            };
            token.kind == K::String && same_name(&refs::string_inner(token.text), field)
        };
        let projected = |found| if found { Column::Local } else { Column::Absent };
        match call.name.as_str() {
            "UNION" => {
                let Some(base) = self.whole_table(first.clone(), index) else {
                    return Column::Unknown;
                };
                if call.args[1..]
                    .iter()
                    .all(|arg| self.whole_table(arg.clone(), index) == Some(base))
                {
                    from(first)
                } else {
                    Column::Unknown
                }
            }
            "ALLEXCEPT" => {
                let excluded = call.args[1..].iter().any(|arg| {
                    let [_, column] = &self.tokens[arg.clone()] else {
                        return false;
                    };
                    column.kind == K::BracketName
                        && same_name(refs::quoted_inner(column.text), field)
                });
                if excluded {
                    Column::Absent
                } else {
                    from(first)
                }
            }
            "ALL" | "ALLSELECTED" | "ALLNOBLANKROW" => {
                for arg in &call.args {
                    let source = from(arg);
                    if !matches!(source, Column::Absent) {
                        return source;
                    }
                }
                Column::Absent
            }
            "CROSSJOIN"
            | "GENERATE"
            | "GENERATEALL"
            | "NATURALINNERJOIN"
            | "NATURALLEFTOUTERJOIN" => {
                let mut found = Column::Absent;
                for arg in &call.args {
                    match from(arg) {
                        Column::Absent => {}
                        source if matches!(found, Column::Absent) => found = source,
                        _ => return Column::Unknown,
                    }
                }
                found
            }
            "CURRENTGROUP" => self.groups.get(&range.start).map_or(Column::Unknown, from),
            "ADDCOLUMNS" => {
                if call.args.iter().skip(1).step_by(2).any(named) {
                    Column::Local
                } else {
                    from(first)
                }
            }
            "ROW" => projected(call.args.iter().step_by(2).any(named)),
            "SELECTCOLUMNS" | "SUMMARIZE" | "SUMMARIZECOLUMNS" | "GROUPBY" => {
                // Both grouping columns and expressions are read at their declaration sites.
                let start = usize::from(call.name != "SUMMARIZECOLUMNS");
                let mut args = call.args.iter().skip(start);
                while let Some(arg) = args.next() {
                    let tokens = &self.tokens[arg.clone()];
                    if matches!(tokens, [t] if t.kind == K::String) {
                        if named(arg) {
                            return Column::Local;
                        }
                        args.next();
                    } else if matches!(tokens, [t, ..] if t.text.eq_ignore_ascii_case("ROLLUPADDISSUBTOTAL"))
                        && let Some(rollup) = self.calls.get(&(arg.start + 1))
                        && rollup.args.iter().any(|r| named(r) || matches!(self.tokens[r.clone()].last(), Some(t) if t.kind == K::BracketName && same_name(refs::quoted_inner(t.text), field)))
                    {
                        return Column::Local;
                    } else if let Some(t) = tokens.last()
                        && t.kind == K::BracketName
                        && same_name(refs::quoted_inner(t.text), field)
                    {
                        return Column::Local;
                    }
                }
                Column::Absent
            }
            "CALENDAR" | "CALENDARAUTO" => projected(same_name(field, "Date")),
            "GENERATESERIES" => projected(same_name(field, "Value")),
            "DATATABLE" => projected(call.args.iter().step_by(2).any(named)),
            // Navigation, joins, set operations by position and table-valued
            // functions can change the origin of a column. Preserve uncertainty.
            _ => Column::Unknown,
        }
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
        || (!a.is_ascii() && crate::identity::fold_name(a) == crate::identity::fold_name(b))
}
