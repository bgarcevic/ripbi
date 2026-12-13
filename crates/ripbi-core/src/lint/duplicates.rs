use std::collections::{HashMap, HashSet};

use super::{CoverageStatus, Evaluation, Hit, Owner, Rule, model_hit};
use crate::dax::duplicates::duplicate_groups;
use crate::report::ReportKind;
use crate::{DuplicateGroup, ObjectId, ReportModel, TabularDatabase};

pub(super) const RULE_ID: &str = "AVOID_DUPLICATE_MEASURES";

pub(super) fn model_member_ids(db: &TabularDatabase) -> HashSet<ObjectId> {
    duplicate_groups(Some(db), &[])
        .into_iter()
        .flat_map(|group| group.members.into_iter().map(|member| member.id))
        .collect()
}

pub(super) fn expression_known(
    db: &TabularDatabase,
    table: &str,
    measure: &crate::Measure,
) -> bool {
    !measure.incomplete_expression
        && db
            .bpa_object("Measure", Some(table), &measure.name)
            .and_then(|object| object.properties.get("expression"))
            .is_none_or(serde_json::Value::is_string)
}

impl Rule {
    /// The bundled measure comparison spans a model and all its supplied reports.
    #[must_use]
    pub fn checks_duplicate_measures(&self) -> bool {
        self.source().is_some() && self.id == RULE_ID
    }
}

/// Shared DAX groups and the individual owners to which lint policy applies.
#[derive(Debug)]
pub struct DuplicateEvaluation {
    /// Groups in model and report declaration order.
    pub groups: Vec<DuplicateGroup>,
    /// Model findings and coverage (inapplicable when no model was supplied).
    pub model: Evaluation,
    /// Findings and coverage in the order the reports were supplied.
    pub reports: Vec<Evaluation>,
}

/// Compares measures across all supplied artifacts using the same DAX fingerprints
/// as the scan. Each matching owner keeps its own location and suppressions.
#[must_use]
pub fn evaluate_duplicate_measures(
    rule: &Rule,
    model: Option<&TabularDatabase>,
    reports: &[&ReportModel],
) -> DuplicateEvaluation {
    let groups = duplicate_groups(model, reports);
    // Report-local names are unique only within their report.
    let mut membership = HashMap::new();
    for (group_index, group) in groups.iter().enumerate() {
        for member in &group.members {
            membership.insert((member.report_index, &member.id), group_index);
        }
    }
    let model = model.map_or_else(
        || Evaluation::new(CoverageStatus::Inapplicable),
        |db| {
            let mut result = Evaluation::new(CoverageStatus::Evaluated);
            for table in &db.tables {
                for measure in &table.measures {
                    let id = ObjectId::Measure {
                        table: table.name.as_str().into(),
                        measure: measure.name.as_str().into(),
                    };
                    let group = membership.get(&(None, &id)).copied();
                    result.record(
                        expression_known(db, &table.name, measure).then_some(group.is_some()),
                        || {
                            let mut hit = model_hit(
                                id,
                                rule,
                                &db.bpa_ignored_rules,
                                &measure.bpa_ignored_rules,
                            );
                            hit.duplicate_group = group;
                            hit
                        },
                    );
                }
            }
            result
        },
    );
    let reports = reports
        .iter()
        .enumerate()
        .map(|(index, report)| {
            if report.stub
                || matches!(
                    report.kind,
                    ReportKind::Paginated
                        | ReportKind::Workbook
                        | ReportKind::FabricApp
                        | ReportKind::DataAgent
                )
            {
                return Evaluation::new(CoverageStatus::Inapplicable);
            }
            let mut result = Evaluation::new(CoverageStatus::Evaluated);
            if report.kind == ReportKind::Legacy {
                // Layout ingestion cannot enumerate report-local measure declarations.
                result.status = CoverageStatus::Incomplete;
                result.unknown = 1;
            }
            for measure in &report.measures {
                let id = ObjectId::ReportMeasure {
                    measure: measure.name.clone(),
                };
                let group = membership.get(&(Some(index), &id)).copied();
                result.record(Some(group.is_some()), || Hit {
                    owner: Owner::ReportMeasure(measure.name.clone()),
                    label: measure.name.as_str().into(),
                    suppressions: Vec::new(),
                    duplicate_group: group,
                });
            }
            result
        })
        .collect();
    DuplicateEvaluation {
        groups,
        model,
        reports,
    }
}
