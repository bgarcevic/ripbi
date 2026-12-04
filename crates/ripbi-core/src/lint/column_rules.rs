//! Microsoft best-practice rules whose entire TOM scope consists of columns.
use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::predicate::{Fact, Field};
use super::{CoverageStatus, Evaluation, Predicate, Profile, Rule, Scope, Severity, model_hit};
use crate::dax::{self, RawRef, TokenKind};
use crate::model::{
    BpaObject, Cardinality, ColumnKind, CrossFilter, DaxExpressionKind, MetadataPermission,
};
use crate::{Column, ModelIndex, NameKey, ObjectId, Relationship, Table, TabularDatabase};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ColumnField {
    FloatingPoint,
    UnusedMdxAttribute,
    BidirectionalHighCardinality,
    ManyLongValues,
    TimeInDate,
    CalculatedWithRelated,
    RedundantRelatedColumn,
    MissingSourceColumn,
    RequiredMdxAttributeDisabled,
    UnusedHiddenColumn,
    FlagNeedsValueFormat,
    DateNeedsFormat,
    MonthNeedsFormat,
    VisibleNumericSummarized,
    NonintegerRelationshipKey,
    MissingGeographyCategory,
    VisibleForeignKey,
    UnmarkedPrimaryKey,
    VisibleFactColumn,
    UnsortedMonthName,
}

pub(super) fn catalog() -> Vec<Rule> {
    use ColumnField::*;
    use Profile::{Essential, Full};
    use Severity::{Error, Info, Warning};
    let entries = [
        (
            "AVOID_FLOATING_POINT_DATA_TYPES",
            FloatingPoint,
            Warning,
            Full,
            "Floating-point column",
            "Consider a fixed decimal or whole number if the required precision allows it.",
        ),
        (
            "ISAVAILABLEINMDX_FALSE_NONATTRIBUTE_COLUMNS",
            UnusedMdxAttribute,
            Warning,
            Full,
            "Hidden column exposes an MDX attribute",
            "Consider turning off IsAvailableInMDX for this hidden column after checking Excel consumers.",
        ),
        (
            "AVOID_BI-DIRECTIONAL_RELATIONSHIPS_AGAINST_HIGH-CARDINALITY_COLUMNS",
            BidirectionalHighCardinality,
            Warning,
            Full,
            "Bidirectional relationship uses a high-cardinality column",
            "Review bidirectional filtering on this column with more than 100,000 distinct values.",
        ),
        (
            "REDUCE_USAGE_OF_LONG-LENGTH_COLUMNS_WITH_HIGH_CARDINALITY",
            ManyLongValues,
            Warning,
            Full,
            "Column has many long values",
            "Review whether this column needs all the long values identified by the LongLengthRowCount annotation.",
        ),
        (
            "SPLIT_DATE_AND_TIME",
            TimeInDate,
            Warning,
            Full,
            "Date column includes time values",
            "Consider separating the date and time components.",
        ),
        (
            "REDUCE_USAGE_OF_CALCULATED_COLUMNS_THAT_USE_THE_RELATED_FUNCTION",
            CalculatedWithRelated,
            Warning,
            Full,
            "Calculated column calls RELATED",
            "Consider retrieving this value in the data source or Power Query.",
        ),
        (
            "REMOVE_REDUNDANT_COLUMNS_IN_RELATED_TABLES",
            RedundantRelatedColumn,
            Warning,
            Full,
            "Related table contains a column with the same name",
            "Review whether both copies of this non-key column are needed.",
        ),
        (
            "DATA_COLUMNS_MUST_HAVE_A_SOURCE_COLUMN",
            MissingSourceColumn,
            Error,
            Essential,
            "Data column has no source column",
            "Set the source column name to the field returned by the partition.",
        ),
        (
            "SET_ISAVAILABLEINMDX_TO_TRUE_ON_NECESSARY_COLUMNS",
            RequiredMdxAttributeDisabled,
            Error,
            Essential,
            "Column needed by MDX has its attribute disabled",
            "Enable IsAvailableInMDX for this hierarchy, sort or variation column.",
        ),
        (
            "UNNECESSARY_COLUMNS",
            UnusedHiddenColumn,
            Warning,
            Full,
            "Hidden column has no model dependencies",
            "Check report and external consumers before removing this hidden column.",
        ),
        (
            "FORMAT_FLAG_COLUMNS_AS_YES/NO_VALUE_STRINGS",
            FlagNeedsValueFormat,
            Info,
            Full,
            "Flag column has a non-text value",
            "Consider a Yes/No display format for this visible flag column.",
        ),
        (
            "DATECOLUMN_FORMATSTRING",
            DateNeedsFormat,
            Info,
            Full,
            "Date column uses a different date format",
            "Review the format of this date column against the mm/dd/yyyy convention.",
        ),
        (
            "MONTHCOLUMN_FORMATSTRING",
            MonthNeedsFormat,
            Info,
            Full,
            "Month column uses a different month format",
            "Review the format of this month column against the MMMM yyyy convention.",
        ),
        (
            "NUMERIC_COLUMN_SUMMARIZE_BY",
            VisibleNumericSummarized,
            Error,
            Full,
            "Visible numeric column has default summarization",
            "Set Summarize by to None if users should aggregate this column through explicit measures.",
        ),
        (
            "RELATIONSHIP_COLUMNS_SHOULD_BE_OF_INTEGER_DATA_TYPE",
            NonintegerRelationshipKey,
            Info,
            Full,
            "Relationship key uses a non-integer type",
            "Consider whole-number keys for this relationship.",
        ),
        (
            "ADD_DATA_CATEGORY_FOR_COLUMNS",
            MissingGeographyCategory,
            Info,
            Full,
            "Geographic column has no data category",
            "Set the matching geographic data category for this column.",
        ),
        (
            "HIDE_FOREIGN_KEYS",
            VisibleForeignKey,
            Warning,
            Full,
            "Visible foreign key",
            "Hide this relationship key if report authors should use dimension attributes instead.",
        ),
        (
            "MARK_PRIMARY_KEYS",
            UnmarkedPrimaryKey,
            Info,
            Full,
            "Primary relationship key is unmarked",
            "Consider marking the one-side relationship column as a key.",
        ),
        (
            "HIDE_FACT_TABLE_COLUMNS",
            VisibleFactColumn,
            Warning,
            Full,
            "Visible numeric column is aggregated by a measure",
            "Consider hiding the underlying column so report authors use the measure.",
        ),
        (
            "MONTH_(AS_A_STRING)_MUST_BE_SORTED",
            UnsortedMonthName,
            Warning,
            Full,
            "Month name has no sort column",
            "Assign a month number as the sort column so month names sort chronologically.",
        ),
    ];
    entries
        .into_iter()
        .map(|(id, field, severity, profile, title, message)| {
            Rule::bundled(
                (
                    id,
                    title,
                    Scope::Column,
                    severity,
                    Predicate::boolean(Field::Column(field), true),
                    message,
                    super::rules::MICROSOFT_BPA,
                ),
                profile,
            )
        })
        .collect()
}

// False short-circuits conjunction even when another fact wasn't available.
fn all<const N: usize>(values: [Option<bool>; N]) -> Option<bool> {
    if values.contains(&Some(false)) {
        Some(false)
    } else if values.contains(&None) {
        None
    } else {
        Some(true)
    }
}

fn any(values: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut complete = true;
    for value in values {
        match value {
            Some(true) => return Some(true),
            None => complete = false,
            Some(false) => {}
        }
    }
    complete.then_some(false)
}

fn column_id(table: &str, column: &str) -> ObjectId {
    ObjectId::Column {
        table: NameKey::new(table),
        column: NameKey::new(column),
    }
}

/// Which side(s) of a relationship use this particular qualified column.
fn endpoints(t: &Table, c: &Column, r: &Relationship) -> (bool, bool) {
    (
        r.from_table.eq_ignore_ascii_case(&t.name) && r.from_column.eq_ignore_ascii_case(&c.name),
        r.to_table.eq_ignore_ascii_case(&t.name) && r.to_column.eq_ignore_ascii_case(&c.name),
    )
}

#[derive(Default)]
struct DaxUses {
    referenced: HashSet<ObjectId>,
    aggregated: HashSet<ObjectId>,
    unreadable_expression: bool,
}

impl DaxUses {
    fn read(db: &TabularDatabase) -> Self {
        let mut uses = Self {
            unreadable_expression: super::expression_rules::has_unreadable_expression(db),
            ..Self::default()
        };
        let index = ModelIndex::build(db);
        for expression in db.dax_expressions() {
            let mut tokens = dax::tokenize(expression.text);
            tokens.retain(|t| t.kind != TokenKind::Comment);
            let row_tables = iterator_contexts(&tokens);
            for raw in dax::references(expression.text) {
                if let RawRef::Field { ref span, .. } = raw {
                    let row_table = row_tables
                        .get(&span.start)
                        .map(|name| dax::unescape_name(name));
                    let home = row_table.as_deref().or(expression.home_table);
                    let bound = dax::bind(db, &index, home, raw);
                    uses.referenced.extend(bound.targets().iter().cloned());
                }
            }
            if expression.kind != DaxExpressionKind::Measure {
                continue;
            }
            for window in tokens.windows(5) {
                let [function, open, table, column, close] = window else {
                    continue;
                };
                if function.kind == TokenKind::Identifier
                    && open.kind == TokenKind::OpenParen
                    && matches!(table.kind, TokenKind::Identifier | TokenKind::QuotedTable)
                    && column.kind == TokenKind::BracketName
                    && close.kind == TokenKind::CloseParen
                    && [
                        "COUNT",
                        "COUNTBLANK",
                        "SUM",
                        "AVERAGE",
                        "VALUES",
                        "DISTINCT",
                        "DISTINCTCOUNT",
                        "MIN",
                        "MAX",
                        "COUNTA",
                        "AVERAGEA",
                        "MAXA",
                        "MINA",
                    ]
                    .iter()
                    .any(|k| function.text.eq_ignore_ascii_case(k))
                {
                    let written = &expression.text[table.start..column.end()];
                    if let Some(field) = dax::references(written)
                        .first()
                        .and_then(RawRef::to_field_ref)
                        && let Some(table) = field.table
                    {
                        uses.aggregated.insert(ObjectId::Column {
                            table,
                            column: field.name,
                        });
                    }
                }
            }
        }
        uses
    }
}

/// A named table passed directly to a DAX iterator establishes the row context
/// for bare columns, including references inside nested calls and UDF bodies.
fn iterator_contexts<'a>(tokens: &[dax::Token<'a>]) -> HashMap<usize, &'a str> {
    let mut contexts = HashMap::new();
    let mut stack: Vec<Option<&str>> = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::OpenParen => {
                let prev = i.checked_sub(1).and_then(|i| tokens.get(i));
                let iterator = prev.is_some_and(|t| {
                    t.kind == TokenKind::Identifier
                        && [
                            "SUMX",
                            "AVERAGEX",
                            "MINX",
                            "MAXX",
                            "COUNTX",
                            "COUNTAX",
                            "PRODUCTX",
                            "CONCATENATEX",
                            "FILTER",
                            "ADDCOLUMNS",
                            "SELECTCOLUMNS",
                            "RANKX",
                            "GENERATE",
                            "GENERATEALL",
                        ]
                        .iter()
                        .any(|name| t.text.eq_ignore_ascii_case(name))
                });
                let table = if iterator {
                    match tokens.get(i + 1..i + 3) {
                        Some([table, separator])
                            if matches!(
                                separator.kind,
                                TokenKind::Comma | TokenKind::Semicolon
                            ) =>
                        {
                            match table.kind {
                                TokenKind::QuotedTable => table
                                    .text
                                    .strip_prefix('\'')
                                    .and_then(|s| s.strip_suffix('\'')),
                                TokenKind::Identifier => Some(table.text),
                                _ => None,
                            }
                        }
                        _ => None,
                    }
                } else {
                    stack.last().copied().flatten()
                };
                stack.push(table);
            }
            TokenKind::CloseParen => {
                stack.pop();
            }
            TokenKind::BracketName => {
                if let Some(Some(table)) = stack.last() {
                    contexts.insert(token.start, *table);
                }
            }
            _ => {}
        }
    }
    contexts
}

struct Inputs<'a> {
    db: &'a TabularDatabase,
    table: &'a Table,
    column: &'a Column,
    obj: Option<&'a BpaObject>,
    dax: &'a OnceCell<DaxUses>,
    variations: &'a OnceCell<VariationTargets>,
}

#[derive(Default)]
struct VariationTargets {
    columns: HashSet<ObjectId>,
    incomplete: bool,
}
impl VariationTargets {
    fn read(db: &TabularDatabase) -> Self {
        let mut out = Self::default();
        for t in &db.tables {
            for c in &t.columns {
                let property = db
                    .bpa_object("Column", Some(&t.name), &c.name)
                    .and_then(|o| o.properties.get("variationDefaults"));
                match property {
                    Some(Value::Array(rows)) => {
                        for row in rows {
                            if let (Some(t), Some(c)) =
                                (row["table"].as_str(), row["column"].as_str())
                            {
                                out.columns.insert(column_id(t, c));
                            } else {
                                out.incomplete = true;
                            }
                        }
                    }
                    Some(_) => out.incomplete = true,
                    None if !c.variations.is_empty() => out.incomplete = true,
                    None => {}
                }
            }
        }
        out
    }
}

impl Inputs<'_> {
    fn text<'a>(&'a self, key: &str, default: &'a str) -> Option<&'a str> {
        let obj = self.obj?;
        obj.properties.get(key).map_or(Some(default), Value::as_str)
    }
    fn boolean(&self, key: &str, default: bool) -> Option<bool> {
        self.obj?
            .properties
            .get(key)
            .map_or(Some(default), Value::as_bool)
    }
    fn typed(&self, types: &[&str]) -> Option<bool> {
        let kind = self.obj?.text("dataType")?;
        Some(types.iter().any(|t| t.eq_ignore_ascii_case(kind)))
    }
    fn numeric(&self) -> Option<bool> {
        self.typed(&["int64", "decimal", "double"])
    }
    fn local_hidden(&self) -> Option<bool> {
        self.boolean("isHidden", self.column.is_hidden)
    }
    fn hidden(&self) -> Option<bool> {
        any([self.local_hidden(), self.table.lint_hidden()])
    }
    fn counter(&self, key: &str) -> Option<u64> {
        let o = self.obj?;
        match o.properties.get("annotations").and_then(|a| a.get(key)) {
            Some(Value::String(v)) => v.trim().parse().ok(),
            Some(v) => v.as_u64(),
            None if key == "Vertipaq_Cardinality" => self.column.storage.as_ref()?.cardinality,
            None => None,
        }
    }
    fn sort_target(&self) -> bool {
        self.table.columns.iter().any(|c| {
            c.sort_by_column
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(&self.column.name))
        })
    }
    fn in_hierarchy(&self) -> bool {
        self.table
            .hierarchies
            .iter()
            .flat_map(|h| &h.levels)
            .any(|l| l.column.eq_ignore_ascii_case(&self.column.name))
    }
    fn mdx_used(&self) -> Option<bool> {
        if self.sort_target() || self.in_hierarchy() || self.column.sort_by_column.is_some() {
            return Some(true);
        }
        let used = self
            .variations
            .get_or_init(|| VariationTargets::read(self.db));
        if used
            .columns
            .contains(&column_id(&self.table.name, &self.column.name))
        {
            Some(true)
        } else {
            (!used.incomplete).then_some(false)
        }
    }
    fn relationships(&self) -> impl Iterator<Item = &Relationship> {
        self.db.relationships.iter().filter(|r| {
            let (from, to) = endpoints(self.table, self.column, r);
            from || to
        })
    }
    fn protected(&self) -> Option<bool> {
        let t = &self.table.name;
        let c = &self.column.name;
        let bare = format!("[{c}]").to_lowercase();
        let qualified = [
            format!("{t}[{c}]").to_lowercase(),
            format!("'{t}'[{c}]").to_lowercase(),
        ];
        let mut unknown = false;
        for role in &self.db.roles {
            if role.column_permissions.iter().any(|p| {
                p.table.eq_ignore_ascii_case(t)
                    && p.column.eq_ignore_ascii_case(c)
                    && p.metadata_permission == Some(MetadataPermission::Denied)
            }) {
                return Some(true);
            }
            for p in &role.table_permissions {
                if let Some(f) = &p.filter_expression {
                    let text = f.to_lowercase();
                    if (p.table.eq_ignore_ascii_case(t) && text.contains(&bare))
                        || qualified.iter().any(|s| text.contains(s))
                    {
                        return Some(true);
                    }
                }
                if p.table.eq_ignore_ascii_case(t) {
                    match self
                        .db
                        .bpa_object("TablePermission", Some(&role.name), t)
                        .and_then(|o| o.properties.get("metadataPermission"))
                    {
                        Some(Value::String(v)) if v.eq_ignore_ascii_case("none") => {
                            return Some(true);
                        }
                        Some(Value::Null) => unknown = true,
                        _ => {}
                    }
                }
            }
        }
        (!unknown).then_some(false)
    }

    fn fact(&self, field: ColumnField) -> Option<bool> {
        use ColumnField::*;
        let column = self.column;
        let name = column.name.to_lowercase();
        match field {
            FloatingPoint => self.typed(&["double"]),
            UnusedMdxAttribute => all([
                self.boolean("isAvailableInMdx", true),
                self.hidden(),
                self.mdx_used().map(|used| !used),
            ]),
            RequiredMdxAttributeDisabled => all([
                self.boolean("isAvailableInMdx", true).map(|enabled| !enabled),
                self.mdx_used(),
            ]),
            BidirectionalHighCardinality => {
                let both = any(self.relationships().map(|r| match r.filtering.cross_filter {
                    CrossFilter::Both => Some(true),
                    CrossFilter::Unknown => None,
                    _ => Some(false),
                }));
                all([
                    both,
                    self.counter("Vertipaq_Cardinality").map(|n| n > 100_000),
                ])
            }
            ManyLongValues => self.counter("LongLengthRowCount").map(|n| n > 500_000),
            TimeInDate => self.counter("DateTimeWithHourMinSec").map(|n| n > 0),
            CalculatedWithRelated => match &column.kind {
                ColumnKind::Calculated { expression } if expression.trim().is_empty() => None,
                ColumnKind::Calculated { expression } => Some(dax::references(expression).iter().any(|r| {
                    matches!(r, RawRef::Function { name, .. } if name.eq_ignore_ascii_case("RELATED"))
                })),
                _ => Some(false),
            },
            RedundantRelatedColumn => Some(self.related_table_has_same_column()),
            MissingSourceColumn if matches!(column.kind, ColumnKind::Data) =>
                self.text("sourceColumn", "").map(|name| name.trim().is_empty()),
            MissingSourceColumn => Some(false),
            UnusedHiddenColumn => self.unused_hidden_column(),
            FlagNeedsValueFormat => {
                let is_flag = all([Some(column.name.starts_with("Is")), self.typed(&["int64"])]);
                let flag_suffix = all([
                    Some(column.name.ends_with(" Flag")),
                    self.typed(&["string"]).map(|text| !text),
                ]);
                all([self.hidden().map(|hidden| !hidden), any([is_flag, flag_suffix])])
            }
            DateNeedsFormat | MonthNeedsFormat => {
                let (needle, format) = if field == DateNeedsFormat {
                    ("date", "mm/dd/yyyy")
                } else {
                    ("month", "MMMM yyyy")
                };
                all([
                    Some(name.contains(needle)),
                    self.typed(&["datetime"]),
                    self.text("formatString", "").map(|s| s != format),
                ])
            }
            VisibleNumericSummarized => all([
                self.numeric(),
                self.hidden().map(|hidden| !hidden),
                self.text("summarizeBy", "default")
                    .map(|s| !s.eq_ignore_ascii_case("none")),
            ]),
            NonintegerRelationshipKey => all([
                Some(self.relationships().next().is_some()),
                self.typed(&["int64"]).map(|integer| !integer),
            ]),
            MissingGeographyCategory => {
                let place = ["country", "continent", "city"].iter().any(|part| name.contains(part));
                let coordinate = matches!(name.as_str(), "latitude" | "longitude");
                let geographic = any([
                    all([Some(place), self.typed(&["string"])]),
                    all([Some(coordinate), self.typed(&["decimal", "double"])]),
                ]);
                all([self.text("dataCategory", "").map(|s| s.trim().is_empty()), geographic])
            }
            VisibleForeignKey => {
                // Upstream compares the from-column name within the linked relationships.
                let foreign = any(
                    self.relationships()
                        .filter(|r| r.from_column.eq_ignore_ascii_case(&column.name))
                        .map(|r| cardinality(r.filtering.from, Cardinality::Many)),
                );
                all([self.local_hidden().map(|hidden| !hidden), foreign])
            }
            UnmarkedPrimaryKey => {
                let category = self.db.bpa_object("Table", None, &self.table.name)
                    .and_then(|obj| obj.properties.get("dataCategory").map_or(Some(""), Value::as_str));
                let primary = any(
                    self.relationships()
                        .filter(|r| endpoints(self.table, column, r).1)
                        .map(|r| cardinality(r.filtering.to, Cardinality::One)),
                );
                all([
                    primary,
                    self.boolean("isKey", false).map(|key| !key),
                    category.map(|s| !s.eq_ignore_ascii_case("Time")),
                ])
            }
            VisibleFactColumn => {
                let visible = self.local_hidden().map(|hidden| !hidden);
                let numeric = self.numeric();
                if visible == Some(false) || numeric == Some(false) {
                    return Some(false);
                }
                let id = column_id(&self.table.name, &column.name);
                let uses = self.dax.get_or_init(|| DaxUses::read(self.db));
                all([visible, numeric, Some(uses.aggregated.contains(&id))])
            }
            UnsortedMonthName => all([
                Some(name.contains("month") && !name.contains("months") && column.sort_by_column.is_none()),
                self.typed(&["string"]),
            ]),
        }
    }

    fn related_table_has_same_column(&self) -> bool {
        if self.relationships().next().is_some() {
            return false;
        }
        self.db
            .relationships
            .iter()
            .filter(|r| {
                r.from_table.eq_ignore_ascii_case(&self.table.name)
                    && !r.to_table.eq_ignore_ascii_case(&self.table.name)
            })
            .any(|r| {
                self.db.tables.iter().any(|t| {
                    t.name.eq_ignore_ascii_case(&r.to_table)
                        && t.columns
                            .iter()
                            .any(|c| c.name.eq_ignore_ascii_case(&self.column.name))
                })
            })
    }

    fn unused_hidden_column(&self) -> Option<bool> {
        if self.hidden() == Some(false)
            || self.relationships().next().is_some()
            || self.in_hierarchy()
            || self.sort_target()
        {
            return Some(false);
        }
        let id = column_id(&self.table.name, &self.column.name);
        let uses = self.dax.get_or_init(|| DaxUses::read(self.db));
        if uses.referenced.contains(&id) {
            return Some(false);
        }
        all([
            self.hidden(),
            self.protected().map(|protected| !protected),
            (!uses.unreadable_expression).then_some(true),
        ])
    }
}

fn cardinality(value: Cardinality, expected: Cardinality) -> Option<bool> {
    (value != Cardinality::Unknown).then_some(value == expected)
}

pub(super) fn evaluate(rule: &Rule, db: &TabularDatabase) -> Evaluation {
    let mut result = Evaluation::new(CoverageStatus::Evaluated);
    let dax = OnceCell::new();
    let variations = OnceCell::new();
    for t in &db.tables {
        for c in &t.columns {
            if rule.source().is_some()
                && ((rule.id == "DATA_COLUMNS_MUST_HAVE_A_SOURCE_COLUMN"
                    && !matches!(c.kind, ColumnKind::Data))
                    || (rule.id
                        == "REDUCE_USAGE_OF_CALCULATED_COLUMNS_THAT_USE_THE_RELATED_FUNCTION"
                        && !matches!(c.kind, ColumnKind::Calculated { .. })))
            {
                continue;
            }
            let obj = db.bpa_object("Column", Some(&t.name), &c.name);
            let input = Inputs {
                db,
                table: t,
                column: c,
                obj,
                dax: &dax,
                variations: &variations,
            };
            let matched = rule.when.evaluate(&|field| match field {
                Field::Column(f) => input.fact(f).map(Fact::Boolean),
                Field::Name => Some(Fact::Text(&c.name)),
                Field::Hidden => input.hidden().map(Fact::Boolean),
                _ => None,
            });
            result.record(matched, || {
                model_hit(
                    column_id(&t.name, &c.name),
                    rule,
                    &db.bpa_ignored_rules,
                    db.bpa_ignores("Column", Some(&t.name), &c.name),
                )
            });
        }
    }
    result
}

#[cfg(test)]
mod tests;
