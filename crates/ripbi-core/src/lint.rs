//! Offline model and report linting over normalized, scoped facts.
//!
//! Pack predicates describe violations. The same predicate evaluator handles
//! built-in rules and local packs. An unknown fact stays unknown under negation.

mod bpa;
pub use bpa::{BpaDefinition, import_bpa};
mod column_rules;
mod duplicates;
pub use duplicates::{DuplicateEvaluation, evaluate_duplicate_measures};
mod expression_rules;
mod model_rules;
mod object_rules;
mod orphans;
mod predicate;
mod profile;
mod report_eval;
mod report_rules;
pub use report_eval::evaluate_report;
mod rules;
#[cfg(test)]
mod tests;

use std::fmt;

pub use predicate::Predicate;
pub use profile::Profile;
pub use rules::{Rule, RulePack, Scope, Severity, curated_rules};

use crate::{NameKey, ObjectId, TabularDatabase};
use predicate::{Fact, Field};
use serde::Serialize;

/// What the reader could establish for a particular rule and input.
#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageStatus {
    /// Every candidate could be checked, including an empty set of candidates.
    Evaluated,
    /// At least one candidate lacked a fact required to decide the rule.
    Incomplete,
    /// This rule has no meaning for the input artifact.
    Inapplicable,
}

/// Finding identity within one artifact. The app supplies its artifact path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    /// Semantic object used by the source location index.
    Model(ObjectId),
    /// Model metadata outside the dependency graph, with a scope-qualified identity.
    Semantic(String),
    /// The report itself.
    Report,
    /// A measure declared by the report in reportExtensions.json.
    ReportMeasure(NameKey),
    /// One desktop canvas page, keyed by its internal ID.
    Page(NameKey),
    /// A desktop visual identified by both authored IDs.
    Visual {
        /// Containing page ID.
        page: NameKey,
        /// Visual ID within the page.
        visual: NameKey,
    },
    /// One projected field, keyed by its well and expression rather than its array index.
    Projection {
        /// Containing page ID.
        page: NameKey,
        /// Visual ID within the page.
        visual: NameKey,
        /// Stable role and field description.
        field: String,
        /// Location relative to the visual container.
        pointer: String,
    },
    /// A report's declared public custom visual identifier.
    CustomVisual(NameKey),
}

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(id) => id.fmt(f),
            Self::Semantic(id) => f.write_str(id),
            Self::Report => f.write_str("report"),
            Self::ReportMeasure(name) => write!(f, "report measure {}", name.quoted()),
            Self::Page(id) | Self::CustomVisual(id) => f.write_str(id.as_str()),
            Self::Projection {
                page,
                visual,
                field,
                ..
            } => write!(f, "{}/{}/{field}", page.as_str(), visual.as_str()),
            Self::Visual { page, visual } => write!(f, "{}/{}", page.as_str(), visual.as_str()),
        }
    }
}

impl crate::model::BpaObject {
    /// Identity shared by lint evaluation and source location resolution.
    pub fn owner(&self) -> Owner {
        let name = NameKey::new(&self.name);
        let table = NameKey::new(self.parent.as_deref().unwrap_or_default());
        let id = match self.kind.as_str() {
            "Measure" => ObjectId::Measure {
                table,
                measure: name,
            },
            "Column" => ObjectId::Column {
                table,
                column: name,
            },
            "Table" => ObjectId::Table { table: name },
            "Partition" => ObjectId::Partition {
                table,
                partition: name,
            },
            "ModelRole" => ObjectId::Role { role: name },
            "Hierarchy" => ObjectId::Hierarchy {
                table,
                hierarchy: name,
            },
            "CalculationItem" => ObjectId::CalculationItem { table, item: name },
            "NamedExpression" => ObjectId::Expression { name },
            _ => {
                return Owner::Semantic(match &self.parent {
                    Some(parent) => format!(
                        "{} {}[{}]",
                        self.kind,
                        NameKey::new(parent).quoted(),
                        self.name
                    ),
                    None => format!("{} {}", self.kind, name.quoted()),
                });
            }
        };
        Owner::Model(id)
    }
}

/// One matched object for a single rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Stable owner within the input artifact.
    pub owner: Owner,
    /// Author-facing name for rendering; distinct from a page's opaque ID.
    pub label: String,
    /// Applicable Tabular Editor annotation sources; app adds external policy.
    pub suppressions: Vec<String>,
    /// Index into the project-wide duplicate groups for a duplicate measure.
    pub duplicate_group: Option<usize>,
}

/// The result for one rule on one model or one report.
#[derive(Debug, Clone)]
pub struct Evaluation {
    /// Objects for which the violation predicate returned true, including ignored ones.
    pub findings: Vec<Hit>,
    /// Coverage for this rule on the selected input.
    pub status: CoverageStatus,
    /// Specific reason supplied by the imported rule evaluator.
    pub reason: Option<String>,
    /// Number of owners for which the predicate yielded a definite result.
    pub checked: usize,
    /// Number of owners for which the available facts were insufficient.
    pub unknown: usize,
}

impl Evaluation {
    fn new(status: CoverageStatus) -> Self {
        Self {
            findings: vec![],
            status,
            reason: None,
            checked: 0,
            unknown: 0,
        }
    }

    fn record(&mut self, matched: Option<bool>, make_hit: impl FnOnce() -> Hit) {
        match matched {
            Some(matched) => {
                self.checked += 1;
                if matched {
                    self.findings.push(make_hit());
                }
            }
            None => {
                self.unknown += 1;
                self.status = CoverageStatus::Incomplete;
            }
        }
    }
}

fn model_hit(
    owner: ObjectId,
    rule: &Rule,
    model_ignores: &[String],
    object_ignores: &[String],
) -> Hit {
    semantic_hit(Owner::Model(owner), rule, model_ignores, object_ignores)
}

fn semantic_hit(
    owner: Owner,
    rule: &Rule,
    model_ignores: &[String],
    object_ignores: &[String],
) -> Hit {
    let mut suppressions = Vec::new();
    for (source, ids) in [
        ("model annotation", model_ignores),
        ("object annotation", object_ignores),
    ] {
        if ids.iter().any(|id| id.eq_ignore_ascii_case(&rule.id)) {
            suppressions.push(source.to_string());
        }
    }
    Hit {
        label: owner.to_string(),
        owner,
        suppressions,
        duplicate_group: None,
    }
}

/// Evaluate with reader diagnostics. A skipped model subtree may contain references
/// to any object, so it prevents conclusions based on their absence.
#[must_use]
pub fn evaluate_ingested_model(
    rule: &Rule,
    input: &crate::ingest::Ingested<TabularDatabase>,
) -> Evaluation {
    use crate::ingest::SkipKind;
    if rule.scope == Scope::GraphObject {
        let complete = !input
            .skips
            .iter()
            .any(|s| matches!(s.kind, SkipKind::UnknownObject | SkipKind::MalformedValue));
        return orphans::evaluate(rule, &input.value, complete);
    }
    evaluate_model(rule, &input.value)
}

/// Evaluate a model rule over the normalized model. Use
/// [`crate::ingest::semantic_model_for_lint`] to retain authored properties
/// and source evidence for the full catalog. Report rules are inapplicable here.
#[must_use]
pub fn evaluate_model(rule: &Rule, model: &TabularDatabase) -> Evaluation {
    if let Some(result) = bpa::evaluate(rule, model) {
        return result;
    }
    if rule.checks_duplicate_measures() {
        return evaluate_duplicate_measures(rule, Some(model), &[]).model;
    }
    if rule.scope == Scope::GraphObject {
        return orphans::evaluate(rule, model, true);
    }
    if rule.scope == Scope::Object {
        return object_rules::evaluate(rule, model);
    }
    if !rule.scope.is_model() {
        return Evaluation::new(CoverageStatus::Inapplicable);
    }
    if rule.scope == Scope::DaxObject {
        return expression_rules::evaluate(rule, model);
    }
    if rule.scope == Scope::Column {
        return column_rules::evaluate(rule, model);
    }
    if !matches!(rule.scope, Scope::Measure | Scope::CalculationGroup) {
        return model_rules::evaluate(rule, model);
    }
    let duplicate_measures = std::cell::OnceCell::new();
    let mut result = Evaluation::new(CoverageStatus::Evaluated);
    for table in &model.tables {
        match rule.scope {
            Scope::Measure => {
                for measure in &table.measures {
                    let id = || ObjectId::Measure {
                        table: NameKey::new(&table.name),
                        measure: NameKey::new(&measure.name),
                    };
                    let matched = rule.when.evaluate(&|field| match field {
                        Field::Name => Some(Fact::Text(&measure.name)),
                        Field::Hidden => measure.lint_hidden(table).map(Fact::Boolean),
                        Field::Expression => measure.lint_expression().map(Fact::Text),
                        Field::DaxCheck(expression_rules::Check::DuplicateMeasure) => {
                            duplicates::expression_known(model, &table.name, measure).then(|| {
                                let members = duplicate_measures
                                    .get_or_init(|| duplicates::model_member_ids(model));
                                Fact::Boolean(members.contains(&id()))
                            })
                        }
                        _ => None,
                    });
                    result.record(matched, || {
                        model_hit(
                            id(),
                            rule,
                            &model.bpa_ignored_rules,
                            &measure.bpa_ignored_rules,
                        )
                    });
                }
            }
            Scope::CalculationGroup => {
                if let Some(group) = &table.calculation_group {
                    let matched = rule.when.evaluate(&|field| match field {
                        Field::Name => Some(Fact::Text(&table.name)),
                        Field::Hidden => table.lint_hidden().map(Fact::Boolean),
                        Field::ItemCount => group.lint_item_count().map(Fact::Count),
                        _ => None,
                    });
                    result.record(matched, || {
                        model_hit(
                            ObjectId::Table {
                                table: NameKey::new(&table.name),
                            },
                            rule,
                            &model.bpa_ignored_rules,
                            &table.bpa_ignored_rules,
                        )
                    });
                }
            }
            _ => {}
        }
    }
    result
}
