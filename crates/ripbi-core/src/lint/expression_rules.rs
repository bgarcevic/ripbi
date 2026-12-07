//! Microsoft's model BPA expression rules. Each check carries its TOM owner
//! scope; KPI properties and calculated-table partitions map to their TOM owner.

mod syntax;

use super::predicate::{Fact, Field};
use super::{
    CoverageStatus, Evaluation, Owner, Predicate, Profile, Rule, Scope, Severity, semantic_hit,
};
use crate::dax::{self, RawRef};
use crate::model::BpaObject;
use crate::{
    DaxExpressionKind as Kind, DaxExpressionRef, ExpressionOwner, ModelIndex, NameKey, ObjectId,
    Resolved, TabularDatabase,
};
use serde::{Deserialize, Serialize};
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Check {
    TimeIntelligenceDirectQuery,
    UnqualifiedColumn,
    QualifiedMeasure,
    DuplicateMeasure,
    UnusedVariable,
    IntersectCall,
    DivisionOperator,
    IferrorCall,
    DirectMeasureReference,
    TableFilterOnColumn,
    TableFilterOnMeasure,
    OffsetRatio,
    MissingExpression,
    UnreferencedHiddenMeasure,
    MissingMeasureFormat,
    PercentageFormat,
    IntegerFormat,
}

use Check::*;

const RULES: &[(Check, &str, &str, Severity, Profile, &str)] = &[
    (
        TimeIntelligenceDirectQuery,
        "MEASURES_USING_TIME_INTELLIGENCE_AND_MODEL_IS_USING_DIRECT_QUERY",
        "Time intelligence in a DirectQuery model",
        Severity::Warning,
        Profile::Full,
        "Review time intelligence functions in this DirectQuery model.",
    ),
    (
        UnqualifiedColumn,
        "DAX_COLUMNS_FULLY_QUALIFIED",
        "Unqualified column reference",
        Severity::Error,
        Profile::Essential,
        "Qualify the column with its table name.",
    ),
    (
        QualifiedMeasure,
        "DAX_MEASURES_UNQUALIFIED",
        "Table-qualified measure reference",
        Severity::Error,
        Profile::Essential,
        "Refer to the measure by its bracketed name.",
    ),
    (
        DuplicateMeasure,
        super::duplicates::RULE_ID,
        "Duplicate measures",
        Severity::Warning,
        Profile::Essential,
        "Review the shared DAX and consolidate measures that serve the same purpose.",
    ),
    (
        UnusedVariable,
        "RIPBI_UNUSED_DAX_VARIABLE",
        "Unused DAX variable",
        Severity::Warning,
        Profile::Full,
        "Remove the unused VAR declaration or reference it in the expression.",
    ),
    (
        IntersectCall,
        "USE_THE_TREATAS_FUNCTION_INSTEAD_OF_INTERSECT",
        "INTERSECT in a measure or calculation item",
        Severity::Warning,
        Profile::Full,
        "Review whether TREATAS can express the intended filtering.",
    ),
    (
        DivisionOperator,
        "USE_THE_DIVIDE_FUNCTION_FOR_DIVISION",
        "Division following a field or parenthesized expression",
        Severity::Warning,
        Profile::Full,
        "Review DIVIDE for denominators that can be zero or blank.",
    ),
    (
        IferrorCall,
        "AVOID_USING_THE_IFERROR_FUNCTION",
        "IFERROR in a measure or calculated column",
        Severity::Warning,
        Profile::Full,
        "Review the expression and handle predictable error conditions directly.",
    ),
    (
        DirectMeasureReference,
        "MEASURES_SHOULD_NOT_BE_DIRECT_REFERENCES_OF_OTHER_MEASURES",
        "Measure directly references another measure",
        Severity::Warning,
        Profile::Full,
        "Review whether the referenced measure can be used directly.",
    ),
    (
        TableFilterOnColumn,
        "FILTER_COLUMN_VALUES",
        "Whole-table filter on column values",
        Severity::Warning,
        Profile::Full,
        "Review the CALCULATE filter and filter the target column where appropriate.",
    ),
    (
        TableFilterOnMeasure,
        "FILTER_MEASURE_VALUES_BY_COLUMNS",
        "Whole-table filter on measure values",
        Severity::Warning,
        Profile::Full,
        "Review filtering the required columns when evaluating the measure.",
    ),
    (
        OffsetRatio,
        "AVOID_USING_'1-(X/Y)'_SYNTAX",
        "Ratio added to or subtracted from a constant",
        Severity::Warning,
        Profile::Full,
        "Review the ratio expression and its behavior for blank denominators.",
    ),
    (
        MissingExpression,
        "EXPRESSION_RELIANT_OBJECTS_MUST_HAVE_AN_EXPRESSION",
        "Calculated object has an empty expression",
        Severity::Error,
        Profile::Essential,
        "Provide the required DAX expression.",
    ),
    (
        UnreferencedHiddenMeasure,
        "UNNECESSARY_MEASURES",
        "Hidden measure without model references",
        Severity::Warning,
        Profile::Full,
        "Review this measure's use in reports and other clients before removing it.",
    ),
    (
        MissingMeasureFormat,
        "PROVIDE_FORMAT_STRING_FOR_MEASURES",
        "Visible measure has no format string",
        Severity::Error,
        Profile::Essential,
        "Set a static format string or a dynamic format string expression.",
    ),
    (
        PercentageFormat,
        "PERCENTAGE_FORMATTING",
        "Percentage measure uses a different format",
        Severity::Warning,
        Profile::Full,
        "Review the percentage format against the team's formatting convention.",
    ),
    (
        IntegerFormat,
        "INTEGER_FORMATTING",
        "Measure has a nonstandard numeric format",
        Severity::Warning,
        Profile::Full,
        "Review the numeric format against the team's formatting convention.",
    ),
];

pub(super) fn catalog() -> Vec<Rule> {
    RULES
        .iter()
        .map(|&(field, id, title, severity, profile, message)| {
            Rule::bundled(
                (
                    id,
                    title,
                    if field == DuplicateMeasure {
                        Scope::Measure
                    } else {
                        Scope::DaxObject
                    },
                    severity,
                    Predicate::boolean(Field::DaxCheck(field), true),
                    message,
                    if field == UnusedVariable {
                        "ripbi"
                    } else {
                        super::rules::MICROSOFT_BPA
                    },
                ),
                profile,
            )
        })
        .collect()
}

impl Check {
    fn applies(self, k: Kind) -> bool {
        match self {
            // Tabular Editor's DependsOn leaves bare column names unresolved on calculation items.
            UnqualifiedColumn => matches!(
                k,
                Kind::Measure
                    | Kind::MeasureFormatString
                    | Kind::KpiTarget
                    | Kind::KpiTrend
                    | Kind::KpiStatus
                    | Kind::RlsFilter
            ),
            UnusedVariable => matches!(
                k,
                Kind::Measure
                    | Kind::CalculationItem
                    | Kind::CalculatedColumn
                    | Kind::CalculatedTable
            ),
            QualifiedMeasure => matches!(
                k,
                Kind::Measure
                    | Kind::MeasureFormatString
                    | Kind::CalculationItem
                    | Kind::CalculationItemFormatString
                    | Kind::CalculatedColumn
                    | Kind::CalculatedTable
                    | Kind::KpiTarget
                    | Kind::KpiTrend
                    | Kind::KpiStatus
            ),
            IntersectCall | TimeIntelligenceDirectQuery => {
                matches!(k, Kind::Measure | Kind::CalculationItem)
            }
            IferrorCall => matches!(k, Kind::Measure | Kind::CalculatedColumn),
            DivisionOperator | TableFilterOnMeasure | TableFilterOnColumn | OffsetRatio
            | MissingExpression => matches!(
                k,
                Kind::Measure | Kind::CalculationItem | Kind::CalculatedColumn
            ),
            _ => k == Kind::Measure,
        }
    }
}

struct Target<'a> {
    object: Option<&'a BpaObject>,
    owner: Owner,
    name: &'a str,
    expr: DaxExpressionRef<'a>,
}

impl<'a> Target<'a> {
    fn new(db: &'a TabularDatabase, expr: DaxExpressionRef<'a>) -> Option<Self> {
        let (kind, parent, name) = match (expr.kind, expr.owner) {
            (
                Kind::Measure | Kind::MeasureFormatString,
                ExpressionOwner::Measure { table, measure },
            ) => ("Measure", Some(table), measure),
            (
                Kind::KpiTarget | Kind::KpiStatus | Kind::KpiTrend,
                ExpressionOwner::Measure { table, measure },
            ) => ("KPI", Some(table), measure),
            (Kind::RlsFilter, ExpressionOwner::Role { role }) => {
                ("TablePermission", Some(role), expr.home_table?)
            }
            (
                Kind::CalculationItem | Kind::CalculationItemFormatString,
                ExpressionOwner::CalculationItem { table, item },
            ) => ("CalculationItem", Some(table), item),
            (Kind::CalculatedColumn, ExpressionOwner::Column { table, column }) => {
                ("Column", Some(table), column)
            }
            (Kind::CalculatedTable, ExpressionOwner::Partition { table, .. }) => {
                ("Table", None, table)
            }
            _ => return None,
        };
        let object = db.bpa_object(kind, parent, name);
        let owner = object.map(BpaObject::owner).unwrap_or_else(|| match kind {
            "Table" => Owner::Model(ObjectId::Table {
                table: NameKey::new(name),
            }),
            "KPI" | "TablePermission" => Owner::Semantic(format!(
                "{kind} {}[{}]",
                NameKey::new(parent.unwrap_or_default()).quoted(),
                name
            )),
            _ => Owner::Model(expr.owner.to_object_id()),
        });
        Some(Self {
            object,
            owner,
            name,
            expr,
        })
    }

    fn text(&self) -> Option<&'a str> {
        let key = match self.expr.kind {
            Kind::KpiTarget => "targetExpression",
            Kind::KpiTrend => "trendExpression",
            Kind::KpiStatus => "statusExpression",
            Kind::RlsFilter => "filterExpression",
            Kind::MeasureFormatString | Kind::CalculationItemFormatString => {
                return Some(self.expr.text);
            }
            _ => "expression",
        };
        if self
            .object
            .and_then(|o| o.properties.get(key))
            .is_some_and(|v| !v.is_string())
        {
            return None;
        }
        Some(self.expr.text)
    }
}

fn optional_text<'a>(object: &'a BpaObject, key: &str, default: &'a str) -> Option<&'a str> {
    if object.properties.get(key).is_none() {
        Some(default)
    } else {
        object.text(key)
    }
}

fn direct_query(db: &TabularDatabase) -> Option<bool> {
    let model = db.bpa_objects.values().find(|o| o.kind == "Model");
    let mut result = Some(false);
    for table in &db.tables {
        for p in &table.partitions {
            let mode = db
                .bpa_object("Partition", Some(&table.name), &p.name)
                .and_then(|o| optional_text(o, "mode", "default"))
                .and_then(|mode| {
                    if mode.eq_ignore_ascii_case("default") {
                        optional_text(model?, "defaultMode", "import")
                    } else {
                        Some(mode)
                    }
                });
            match mode {
                Some(s) if s.eq_ignore_ascii_case("directQuery") => return Some(true),
                None => result = None,
                _ => {}
            }
        }
    }
    result
}

pub(super) fn has_unreadable_expression(db: &TabularDatabase) -> bool {
    db.bpa_objects.values().any(|o| {
        [
            "expression",
            "formatStringDefinition",
            "targetExpression",
            "trendExpression",
            "statusExpression",
            "filterExpression",
        ]
        .iter()
        .any(|key| {
            o.properties
                .get(key)
                .is_some_and(serde_json::Value::is_null)
        })
    })
}

#[derive(Default)]
struct MeasureUses {
    confirmed: HashSet<ObjectId>,
    possible: HashSet<ObjectId>,
    unreadable: bool,
}

struct Context<'a> {
    db: &'a TabularDatabase,
    index: OnceCell<ModelIndex>,
    duplicates: OnceCell<HashSet<ObjectId>>,
    referenced: OnceCell<MeasureUses>,
    direct_query: OnceCell<Option<bool>>,
}
impl<'a> Context<'a> {
    fn index(&self) -> &ModelIndex {
        self.index.get_or_init(|| ModelIndex::build(self.db))
    }
    fn duplicate(&self, target: &Target<'_>) -> Option<bool> {
        target.text()?;
        let ids = self
            .duplicates
            .get_or_init(|| super::duplicates::model_member_ids(self.db));
        Some(ids.contains(&target.expr.owner.to_object_id()))
    }
    fn referenced(&self) -> &MeasureUses {
        self.referenced.get_or_init(|| {
            let mut uses = MeasureUses {
                unreadable: has_unreadable_expression(self.db),
                ..Default::default()
            };
            for expr in self.db.dax_expressions() {
                for binding in dax::bind_expression(self.db, self.index(), &expr) {
                    if matches!(binding.raw(), RawRef::Field { .. }) {
                        let used = if matches!(binding, dax::Binding::UnknownRow { .. }) {
                            &mut uses.possible
                        } else {
                            &mut uses.confirmed
                        };
                        for target in binding.targets() {
                            if matches!(target, ObjectId::Measure { .. }) {
                                used.insert(target.clone());
                            }
                        }
                    }
                }
            }
            uses
        })
    }

    fn qualification(&self, check: Check, text: &str) -> bool {
        let index = self.index();
        let extensions = OnceCell::new();
        dax::references(text).into_iter().any(|raw| {
            let RawRef::Field { table, name, span } = raw else {
                return false;
            };
            match table {
                Some(table) if check == QualifiedMeasure => {
                    let table = dax::unescape_name(table);
                    matches!(index.resolve_qualified(&table,name), Some(Resolved::Measure(m))
                        if index.resolve_table(&table).is_some_and(|home| home.0 == m.table))
                }
                None if check == UnqualifiedColumn => {
                    !text[..span.start].trim_end().ends_with('.')
                        && index.resolve_unqualified(name, None).measure.is_none()
                        && !index.resolve_columns(name).is_empty()
                        && !extensions
                            .get_or_init(|| syntax::extension_columns(text))
                            .iter()
                            .any(|(alias, end)| {
                                *end <= span.start && alias.eq_ignore_ascii_case(name)
                            })
                }
                _ => false,
            }
        })
    }

    fn check(&self, check: Check, target: &Target<'_>) -> Option<bool> {
        if !check.applies(target.expr.kind) {
            return Some(false);
        }
        let text = || target.text();
        let measure = || {
            let handle = self
                .index()
                .resolve_unqualified(target.name, None)
                .measure?;
            Some((self.db.tables.get(handle.table)?, self.db.measure(handle)?))
        };
        Some(match check {
            MissingExpression => text()?.trim().is_empty(),
            TimeIntelligenceDirectQuery => {
                syntax::calls(text()?, syntax::TIME_FUNCTIONS)
                    && (*self.direct_query.get_or_init(|| direct_query(self.db)))?
            }
            IferrorCall => syntax::calls(text()?, &["IFERROR"]),
            IntersectCall => syntax::calls(text()?, &["INTERSECT"]),
            OffsetRatio | TableFilterOnColumn | TableFilterOnMeasure => {
                syntax::pattern(check, text()?)?
            }
            DivisionOperator => syntax::division_operator(text()?),
            DuplicateMeasure => self.duplicate(target)?,
            UnusedVariable => !dax::variables::unused_variables(text()?)?.is_empty(),
            DirectMeasureReference => syntax::direct_measure_reference(text()?, self.index()),
            UnqualifiedColumn | QualifiedMeasure => self.qualification(check, text()?),
            UnreferencedHiddenMeasure => {
                let (t, m) = measure()?;
                if !m.lint_hidden(t)? {
                    return Some(false);
                }
                let uses = self.referenced();
                let id = target.expr.owner.to_object_id();
                if uses.confirmed.contains(&id) {
                    return Some(false);
                }
                if uses.unreadable || uses.possible.contains(&id) {
                    return None;
                }
                true
            }
            MissingMeasureFormat | PercentageFormat | IntegerFormat => {
                let (t, m) = measure()?;
                let object = target.object?;
                let format = optional_text(object, "formatString", "")?;
                match check {
                    MissingMeasureFormat => {
                        if m.lint_hidden(t)? || !format.trim().is_empty() {
                            return Some(false);
                        }
                        if object
                            .properties
                            .get("formatStringDefinition")
                            .is_some_and(serde_json::Value::is_null)
                        {
                            return None;
                        }
                        m.format_string_expression
                            .as_deref()
                            .is_none_or(|s| s.trim().is_empty())
                    }
                    PercentageFormat => format.contains('%') && format != "#,0.0%;-#,0.0%;#,0.0%",
                    _ => !format.contains(['$', '%']) && !matches!(format, "#,0" | "#,0.0"),
                }
            }
        })
    }
}

/// Evaluate each expression on the upstream object scopes. Multiple KPI
/// expressions can identify the same failing KPI and yield one diagnostic.
pub(super) fn evaluate(rule: &Rule, db: &TabularDatabase) -> Evaluation {
    let cx = Context {
        db,
        index: OnceCell::new(),
        duplicates: OnceCell::new(),
        referenced: OnceCell::new(),
        direct_query: OnceCell::new(),
    };
    let builtin = rule
        .source()
        .and_then(|_| RULES.iter().find(|r| r.1 == rule.id).map(|r| r.0));
    let mut owners = BTreeMap::new();
    for expr in db.dax_expressions() {
        if builtin.is_some_and(|check| !check.applies(expr.kind)) {
            continue;
        }
        let Some(target) = Target::new(db, expr) else {
            continue;
        };
        let (matched, unused_names) = if builtin == Some(UnusedVariable) {
            let names = target.text().and_then(dax::variables::unused_variables);
            (
                names.as_ref().map(|names| !names.is_empty()),
                names.unwrap_or_default(),
            )
        } else {
            let matched = rule.when.evaluate(&|field| match field {
                Field::Name => Some(Fact::Text(target.name)),
                Field::Expression => target.text().map(Fact::Text),
                Field::DaxCheck(check) => cx.check(check, &target).map(Fact::Boolean),
                _ => None,
            });
            (matched, Vec::new())
        };
        let (status, _, names) = owners.entry(target.owner).or_insert((
            Some(false),
            target.object.map_or(&[][..], |o| o.ignores.as_slice()),
            Vec::new(),
        ));
        names.extend(unused_names);
        if matched == Some(true) || (*status == Some(false) && matched.is_none()) {
            *status = matched;
        }
    }
    let mut result = Evaluation::new(CoverageStatus::Evaluated);
    for (owner, (matched, ignores, names)) in owners {
        result.record(matched, || {
            let mut hit = semantic_hit(owner, rule, &db.bpa_ignored_rules, ignores);
            if !names.is_empty() {
                hit.label = format!("{} · VAR {}", hit.label, names.join(", "));
            }
            hit
        });
    }
    result
}
