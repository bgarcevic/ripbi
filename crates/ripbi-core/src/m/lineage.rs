//! Column provenance through a deliberately small, static subset of M.
//!
//! Start at the data column's sourceColumn and work backwards. A column's
//! identity is local to its input, never a global name match. Reverse the
//! recorded hops for display. This index contributes no reachability edges.
mod plan;
#[cfg(test)]
mod tests;

use serde::{Serialize, Serializer};

use super::TokenKind as K;
use super::sources::{self, PhysicalSource};
use super::syntax::{Tokens, group, identifier, literal, significant};
use crate::{ColumnKind, NameKey, ObjectId, PartitionSource, TabularDatabase};
use plan::{Plan, call, list, names, pairs};

/// One static transformation, in data flow order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hop {
    /// Query containing the step.
    pub query: String,
    /// Local let binding, or the query name for an inline expression.
    pub step: String,
    /// Supported operator or the operation at the unresolved boundary.
    pub operation: String,
    /// Name on the input side, absent at an unresolved boundary.
    pub input: Option<String>,
    /// Name on the output side, absent for removed columns.
    pub output: Option<String>,
}

/// A single origin for a model column, or an explicitly dropped field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Trace {
    /// Table containing the partition.
    pub table: String,
    /// Partition receiving the result.
    pub partition: String,
    /// Mapped data column, absent for a dropped field.
    #[serde(serialize_with = "write_id")]
    pub model_column: Option<ObjectId>,
    /// Name of the originating query step, qualified by query.
    pub origin: Option<String>,
    /// Literal SQL path where available.
    pub source: Option<PhysicalSource>,
    /// Column name at the earliest verified source.
    pub source_column: Option<String>,
    /// Transformations ordered from source to output.
    pub steps: Vec<Hop>,
    /// A visible boundary when an earlier name cannot safely be inferred.
    pub stopped: Option<String>,
}

fn write_id<S: Serializer>(id: &Option<ObjectId>, serializer: S) -> Result<S::Ok, S::Error> {
    id.as_ref().map(ToString::to_string).serialize(serializer)
}

/// Extract each M partition once. Link to shared queries and unambiguous
/// single-partition staging tables only. Calculated fields are graph objects.
#[must_use]
pub fn traces(model: &TabularDatabase) -> Vec<Trace> {
    let mut inputs = Vec::new();
    for table in &model.tables {
        for partition in &table.partitions {
            if let PartitionSource::M { expression } = &partition.source {
                inputs.push((
                    table.name.as_str(),
                    expression.as_str(),
                    significant(expression),
                    Some((table, partition)),
                ));
            }
        }
    }
    for shared in &model.expressions {
        inputs.push((
            shared.name.as_str(),
            shared.expression.as_str(),
            significant(&shared.expression),
            None,
        ));
    }
    let plans: Vec<_> = inputs
        .iter()
        .map(|(name, text, tokens, _)| Plan::parse(name, text, tokens))
        .collect();
    let mut results = Vec::new();
    for (plan, (_, _, _, owner)) in plans.iter().zip(&inputs) {
        let Some((table, partition)) = owner else {
            continue;
        };
        let base = Trace {
            table: table.name.clone(),
            partition: partition.name.clone(),
            model_column: None,
            source: None,
            origin: None,
            source_column: None,
            steps: Vec::new(),
            stopped: None,
        };
        for column in &table.columns {
            if column.kind != ColumnKind::Data {
                continue;
            }
            let mut trace = base.clone();
            trace.model_column = Some(ObjectId::Column {
                table: NameKey::new(&table.name),
                column: NameKey::new(&column.name),
            });
            let field = column
                .source_column
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&column.name);
            let mut cursor = Cursor::new(plan, plan.output, field, trace);
            if field != column.name {
                cursor.hop("sourceColumn", Some(field), Some(&column.name));
            }
            walk(&plans, cursor, &mut results);
        }
        // Explicit removals have no model target. Keep their source evidence
        // visible without connecting them to any same-named model column.
        for (step, expr) in plan
            .steps
            .iter()
            .map(|(name, t)| (name.as_str(), *t))
            .chain([(plan.name, plan.output)])
        {
            if let Some(("Table.RemoveColumns", args)) = call(expr)
                && let [input, fields, ..] = args.as_slice()
                && let Some(fields) = names(fields)
            {
                for field in fields {
                    let mut cursor = Cursor::new(plan, input, &field, base.clone());
                    cursor.step = step.to_owned();
                    cursor.hop("Table.RemoveColumns", Some(&field), None);
                    walk(&plans, cursor, &mut results);
                }
            }
        }
    }
    results
}

#[derive(Clone)]
struct Cursor<'a> {
    plan: &'a Plan<'a>,
    expr: Tokens<'a>,
    step: String,
    field: String,
    /// An expansion selects a field inside a nested join's named column.
    nested: Option<String>,
    navigation: Option<Tokens<'a>>,
    trace: Trace,
}

impl<'a> Cursor<'a> {
    fn new(plan: &'a Plan<'a>, expr: Tokens<'a>, field: &str, trace: Trace) -> Self {
        Self {
            plan,
            expr,
            step: plan.name.to_owned(),
            field: field.to_owned(),
            nested: None,
            navigation: None,
            trace,
        }
    }

    fn hop(&mut self, operation: &str, input: Option<&str>, output: Option<&str>) {
        self.trace.steps.push(Hop {
            query: self.plan.name.to_owned(),
            step: self.step.clone(),
            operation: operation.into(),
            input: input.map(str::to_owned),
            output: output.map(str::to_owned),
        });
    }

    fn stop(&mut self, reason: &str) {
        self.trace.stopped = Some(format!("{} / {} — {reason}", self.plan.name, self.step));
        let field = self.field.clone();
        let operation = self
            .expr
            .first()
            .filter(|t| t.kind == K::Identifier)
            .map_or("Unresolved", |t| t.text);
        self.hop(operation, None, Some(&field));
    }

    fn source(&mut self, operation: &str, path: Option<PhysicalSource>) {
        if self.nested.is_some() {
            self.stop("The nested table input could not be resolved");
            return;
        }
        let field = self.field.clone();
        self.trace.source_column = Some(field.clone());
        self.trace.origin = Some(format!("{} / {}", self.plan.name, self.step));
        self.trace.source = path;
        self.hop(operation, Some(&field), Some(&field));
    }

    fn advance(&mut self, plans: &'a [Plan<'a>]) -> Result<Next<'a>, &'static str> {
        if let Some(name) = identifier(self.expr) {
            if let Some(expr) = self.plan.steps.get(&name) {
                self.step = name;
                self.expr = expr;
            } else {
                let mut matches = plans.iter().filter(|p| p.name == name);
                let Some(plan) = matches.next() else {
                    return Err("Unknown query input");
                };
                if matches.next().is_some() {
                    return Err("Ambiguous query input");
                }
                self.plan = plan;
                self.step = name;
                self.expr = plan.output;
            }
            return Ok(Next::Continue);
        }
        // A navigation selector can refer to an earlier database step.
        if let [name, suffix @ ..] = self.expr
            && matches!(name.kind, K::Identifier | K::QuotedIdentifier)
            && suffix.first().is_some_and(|t| t.kind == K::OpenBrace)
        {
            if self.navigation.is_some() || !data_selector(suffix) {
                return Err("Dynamic or ambiguous navigation selector");
            }
            self.navigation = Some(suffix);
            self.expr = std::slice::from_ref(name);
            return Ok(Next::Continue);
        }
        if self
            .expr
            .first()
            .is_some_and(|t| t.text.eq_ignore_ascii_case("Sql.Database"))
        {
            let (_, suffix) = group(&self.expr[1..]).ok_or("Incomplete database input")?;
            if !suffix.is_empty() && (!data_selector(suffix) || self.navigation.is_some()) {
                return Err("Dynamic or ambiguous navigation selector");
            }
            let mut paths = sources::extract(self.plan.expression(self.expr));
            let [path] = paths.as_mut_slice() else {
                return Err("Unknown SQL input");
            };
            if let Some(suffix) = self.navigation.take() {
                sources::navigate(path, suffix);
            }
            if path.uncertainty.is_some() {
                return Err("Dynamic or native SQL input");
            }
            self.source("Sql.Database", Some(path.clone()));
            return Ok(Next::Done);
        }
        let (operation, args) = call(self.expr).ok_or("Unsupported or incomplete expression")?;
        let first = *args.first().ok_or("Missing input")?;
        if operation == "#table" {
            let schema = names(first).ok_or("Dynamic source schema")?;
            if !schema.contains(&self.field) {
                return Err("Field absent from the source");
            }
            self.source(operation, None);
            return Ok(Next::Done);
        }
        let mut input = first;
        let output = self.field.clone();
        let mut field = output.clone();
        let arg = |i| args.get(i).copied().ok_or("Missing argument");
        match operation {
            "Table.RenameColumns" => {
                let pairs = pairs(arg(1)?).ok_or("Dynamic column rename")?;
                let key = self.nested.as_mut().unwrap_or(&mut field);
                for (from, to) in pairs.into_iter().rev() {
                    if *key == to {
                        *key = from;
                    } else if *key == from {
                        return Err("Column no longer exists after rename");
                    }
                }
            }
            "Table.SelectColumns" | "Table.RemoveColumns" => {
                let columns = names(arg(1)?).ok_or("Dynamic column list")?;
                let selected = columns.contains(self.nested.as_ref().unwrap_or(&field));
                if selected != (operation == "Table.SelectColumns") {
                    return Err("Column was removed by this step");
                }
            }
            "Table.NestedJoin" => {
                let alias = literal(arg(4)?).ok_or("Dynamic join output")?;
                if self.nested.as_ref() == Some(&alias) {
                    self.nested = None;
                    input = arg(2)?;
                } else if field == alias {
                    return Err("Nested table was not expanded");
                }
            }
            "Table.ExpandTableColumn" => {
                let alias = literal(arg(1)?).ok_or("Dynamic expansion input")?;
                let from = names(arg(2)?).ok_or("Dynamic expansion columns")?;
                let to = match args.get(3) {
                    Some(cols) => names(cols).ok_or("Dynamic expansion names")?,
                    None => from.clone(),
                };
                if from.len() != to.len() {
                    return Err("Mismatched expansion names");
                }
                if let Some(index) = to.iter().position(|name| name == &field) {
                    if self.nested.is_some() || to.iter().filter(|n| *n == &field).count() != 1 {
                        return Err("Ambiguous expansion");
                    }
                    field = from[index].clone();
                    self.nested = Some(alias);
                }
            }
            "Table.Join" => {
                let right = arg(2)?;
                match (
                    self.plan.contains(first, &field),
                    self.plan.contains(right, &field),
                ) {
                    (Some(true), Some(false)) => {}
                    (Some(false), Some(true)) => input = right,
                    _ => return Err("Ambiguous flat join input"),
                }
            }
            "Table.Combine" => {
                let parts = list(first).ok_or("Dynamic combination inputs")?;
                if let Some(projection) = args.get(1)
                    && !names(projection)
                        .ok_or("Dynamic combination projection")?
                        .contains(&field)
                {
                    return Err("Column excluded by combination");
                }
                let inputs: Vec<_> = parts
                    .into_iter()
                    .filter(|t| self.plan.contains(t, &field) != Some(false))
                    .collect();
                if inputs.is_empty() {
                    return Err("No combination input contains this column");
                }
                self.hop(operation, Some(&field), Some(&output));
                return Ok(Next::Split(inputs));
            }
            "Table.TransformColumnTypes"
            | "Table.ReorderColumns"
            | "Table.SelectRows"
            | "Table.Sort"
            | "Table.Distinct"
            | "Table.Buffer"
            | "Table.FirstN"
            | "Table.Skip" => {}
            "Table.AddColumn" => {
                if literal(arg(1)?).ok_or("Dynamic added column")? == field {
                    return Err("Computed column");
                }
            }
            _ => return Err("Unsupported or dynamic transformation"),
        }
        self.hop(operation, Some(&field), Some(&output));
        self.field = field;
        self.expr = input;
        Ok(Next::Continue)
    }
}

fn data_selector(tokens: Tokens<'_>) -> bool {
    tokens.first().is_some_and(|t| t.kind == K::OpenBrace)
        && matches!(group(tokens),Some((_,[open,name,close])) if open.kind == K::OpenBracket && name.text == "Data" && close.kind == K::CloseBracket)
}

enum Next<'a> {
    Done,
    Continue,
    Split(Vec<Tokens<'a>>),
}

// Bound both chains and branching on corrupt, cyclic or deeply nested M.
// Use a work list rather than recursing on user input.
fn walk<'a>(plans: &'a [Plan<'a>], cursor: Cursor<'a>, results: &mut Vec<Trace>) {
    let mut pending = vec![(cursor, 0)];
    let mut branches = 1;
    while let Some((mut state, mut depth)) = pending.pop() {
        loop {
            depth += 1;
            if depth > 128 {
                state.stop("Cyclic query or step limit reached");
                break;
            }
            match state.advance(plans) {
                Ok(Next::Done) => break,
                Ok(Next::Continue) => {}
                Ok(Next::Split(inputs)) => {
                    branches += inputs.len() - 1;
                    if branches > 128 {
                        state.stop("Combination limit reached");
                        break;
                    }
                    for expr in inputs.iter().skip(1).rev() {
                        pending.push((
                            Cursor {
                                expr,
                                ..state.clone()
                            },
                            depth,
                        ));
                    }
                    state.expr = inputs[0];
                }
                Err(reason) => {
                    state.stop(reason);
                    break;
                }
            }
        }
        state.trace.steps.reverse();
        results.push(state.trace);
    }
}
