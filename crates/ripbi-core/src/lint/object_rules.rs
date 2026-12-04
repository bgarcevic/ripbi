use super::predicate::{Fact, Field};
use super::{CoverageStatus, Evaluation, Predicate, Profile, Rule, Scope, Severity, semantic_hit};
use crate::model::{BpaObject, ColumnKind};
use crate::{ModelIndex, TabularDatabase};
use serde::{Deserialize, Serialize};

/// Naming and description tests operate on several distinct TOM object types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ObjectField {
    InvalidNameCharacters,
    InvalidDescriptionCharacters,
    MissingDescription,
    NameContainsLineBreakOrTab,
    NameHasOuterSpaces,
    NameStartsLowercase,
}

const INVALID: &[&str] = &[
    "Table",
    "CalculatedTable",
    "Measure",
    "Hierarchy",
    "Level",
    "Perspective",
    "Partition",
    "DataColumn",
    "CalculatedColumn",
    "CalculatedTableColumn",
    "KPI",
    "ModelRole",
    "CalculationGroup",
    "CalculationItem",
];
const TRIM: &[&str] = &[
    "Model",
    "Table",
    "CalculatedTable",
    "Measure",
    "Hierarchy",
    "Level",
    "Perspective",
    "Partition",
    "DataSource",
    "DataColumn",
    "CalculatedColumn",
    "CalculatedTableColumn",
    "NamedExpression",
    "ModelRole",
    "CalculationGroup",
    "CalculationItem",
];
const SPECIAL: &[&str] = &[
    "Model",
    "Table",
    "CalculatedTable",
    "Measure",
    "Hierarchy",
    "Perspective",
    "Partition",
    "DataColumn",
    "CalculatedColumn",
    "CalculatedTableColumn",
    "CalculationGroup",
    "CalculationItem",
];
const SPACES: &[&str] = &[
    "Model",
    "Table",
    "Measure",
    "Hierarchy",
    "Perspective",
    "Partition",
    "DataColumn",
    "CalculatedColumn",
];
const CAPITAL: &[&str] = &[
    "Table",
    "Measure",
    "Hierarchy",
    "CalculatedColumn",
    "CalculatedTable",
    "CalculatedTableColumn",
    "CalculationGroup",
];
const DESCRIPTION: &[&str] = &[
    "Table",
    "CalculatedTable",
    "Measure",
    "DataColumn",
    "CalculatedColumn",
    "CalculatedTableColumn",
    "CalculationGroup",
];

struct Definition {
    id: &'static str,
    title: &'static str,
    severity: Severity,
    field: ObjectField,
    kinds: &'static [&'static str],
    fix: &'static str,
}

const RULES: &[Definition] = &[
    Definition {
        id: "AVOID_INVALID_NAME_CHARACTERS",
        title: "Name contains a control character",
        severity: Severity::Error,
        field: ObjectField::InvalidNameCharacters,
        kinds: INVALID,
        fix: "Remove the control character from the object name.",
    },
    Definition {
        id: "AVOID_INVALID_DESCRIPTION_CHARACTERS",
        title: "Description contains a control character",
        severity: Severity::Error,
        field: ObjectField::InvalidDescriptionCharacters,
        kinds: INVALID,
        fix: "Remove the control character from the description.",
    },
    Definition {
        id: "OBJECTS_WITH_NO_DESCRIPTION",
        title: "Visible object has no description",
        severity: Severity::Info,
        field: ObjectField::MissingDescription,
        kinds: DESCRIPTION,
        fix: "Add a description that explains the object to report authors.",
    },
    Definition {
        id: "SPECIAL_CHARS_IN_OBJECT_NAMES",
        title: "Name contains a tab or line break",
        severity: Severity::Warning,
        field: ObjectField::NameContainsLineBreakOrTab,
        kinds: SPECIAL,
        fix: "Replace tabs and line breaks in the object name with ordinary spaces.",
    },
    Definition {
        id: "TRIM_OBJECT_NAMES",
        title: "Object name has surrounding spaces",
        severity: Severity::Info,
        field: ObjectField::NameHasOuterSpaces,
        kinds: TRIM,
        fix: "Trim leading and trailing spaces from the object name.",
    },
    Definition {
        id: "OBJECTS_SHOULD_NOT_START_OR_END_WITH_A_SPACE",
        title: "Name begins or ends with a space",
        severity: Severity::Error,
        field: ObjectField::NameHasOuterSpaces,
        kinds: SPACES,
        fix: "Remove leading and trailing spaces from the object name.",
    },
    Definition {
        id: "FIRST_LETTER_OF_OBJECTS_MUST_BE_CAPITALIZED",
        title: "Object name starts with a lowercase letter",
        severity: Severity::Info,
        field: ObjectField::NameStartsLowercase,
        kinds: CAPITAL,
        fix: "Capitalize the first letter of the object name.",
    },
];

pub(super) fn catalog() -> impl Iterator<Item = Rule> {
    RULES.iter().map(|d| {
        let profile = if matches!(
            d.field,
            ObjectField::InvalidNameCharacters | ObjectField::InvalidDescriptionCharacters
        ) {
            Profile::Essential
        } else {
            Profile::Full
        };
        Rule::bundled(
            (
                d.id,
                d.title,
                Scope::Object,
                d.severity,
                Predicate::boolean(Field::Object(d.field), true),
                d.fix,
                super::rules::MICROSOFT_BPA,
            ),
            profile,
        )
    })
}

pub(super) fn tom_kind<'a>(
    obj: &'a BpaObject,
    db: &TabularDatabase,
    index: &ModelIndex,
) -> &'a str {
    match obj.kind.as_str() {
        "Table" => match index.resolve_table(&obj.name).and_then(|h| db.table(h)) {
            Some(table) if table.calculation_group.is_some() => "CalculationGroup",
            Some(table) if table.is_calculated() => "CalculatedTable",
            _ => "Table",
        },
        "Column" => {
            let column = obj
                .parent
                .as_ref()
                .and_then(|table| index.resolve_column(table, &obj.name))
                .and_then(|h| db.column(h));
            match column.map(|c| &c.kind) {
                Some(ColumnKind::Data) => "DataColumn",
                Some(ColumnKind::Calculated { .. }) => "CalculatedColumn",
                Some(ColumnKind::CalculatedTableColumn) => "CalculatedTableColumn",
                None => &obj.kind,
            }
        }
        _ => &obj.kind,
    }
}

pub(super) fn object_hidden(obj: &BpaObject) -> Option<bool> {
    if obj.properties.get("isHidden").is_none() {
        Some(false)
    } else {
        obj.boolean("isHidden")
    }
}
fn description(obj: &BpaObject) -> Option<&str> {
    if obj.properties.get("description").is_none() {
        Some("")
    } else {
        obj.text("description")
    }
}
fn boolean(field: ObjectField, obj: &BpaObject) -> Option<bool> {
    let invalid = |value: &str| value.chars().any(|c| c.is_control() && !c.is_whitespace());
    Some(match field {
        ObjectField::InvalidNameCharacters => invalid(&obj.name),
        ObjectField::InvalidDescriptionCharacters => invalid(description(obj)?),
        ObjectField::MissingDescription => {
            description(obj)?.trim().is_empty() && !object_hidden(obj)?
        }
        ObjectField::NameContainsLineBreakOrTab => obj.name.contains(['\n', '\r', '\t']),
        ObjectField::NameHasOuterSpaces => obj.name.starts_with(' ') || obj.name.ends_with(' '),
        ObjectField::NameStartsLowercase => obj
            .name
            .chars()
            .next()
            .is_some_and(|c| c.to_uppercase().ne(std::iter::once(c))),
    })
}

pub(super) fn evaluate(rule: &Rule, db: &TabularDatabase) -> Evaluation {
    let mut result = Evaluation::new(CoverageStatus::Evaluated);
    if db.bpa_objects.is_empty() {
        result.status = CoverageStatus::Incomplete;
        result.unknown = 1;
        return result;
    }
    let kinds = rule
        .source()
        .and_then(|_| RULES.iter().find(|d| d.id == rule.id))
        .map(|d| d.kinds);
    let index = kinds.map(|_| ModelIndex::build(db));
    // A calculation group is a table subtype in Tabular Editor. Its nested TOM
    // definition supplies items, but is not a second named table.
    for obj in db
        .bpa_objects
        .values()
        .filter(|o| o.kind != "CalculationGroup")
    {
        if let (Some(kinds), Some(index)) = (kinds, index.as_ref())
            && !kinds.contains(&tom_kind(obj, db, index))
        {
            continue;
        }
        let matched = rule.when.evaluate(&|f| match f {
            Field::Name => Some(Fact::Text(&obj.name)),
            Field::Object(f) => boolean(f, obj).map(Fact::Boolean),
            _ => None,
        });
        result.record(matched, || {
            semantic_hit(obj.owner(), rule, &db.bpa_ignored_rules, &obj.ignores)
        });
    }
    result
}
