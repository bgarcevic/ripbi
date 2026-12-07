//! Model-internal references, independent of report reachability.
use super::object_rules::object_hidden;
use super::{CoverageStatus, Evaluation, Fact, Field, Owner, Rule, model_hit};
use crate::model::BpaObject;
use crate::{DependencyGraph, ObjectId, TabularDatabase};
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashSet};

/// A hidden table is a cleanup candidate only when its members are also unused.
/// Owning a column or partition is routine structure, not evidence of use.
fn tables_with_uses(graph: &DependencyGraph) -> HashSet<&crate::NameKey> {
    graph
        .object_ids()
        .filter_map(|id| {
            let table = id.owning_table()?;
            (graph.has_non_ownership_reference(id)
                || !graph.named_by_m(id).is_empty()
                || graph.kept_by(id).is_some())
            .then_some(table)
        })
        .collect()
}

fn effectively_hidden(
    id: &ObjectId,
    obj: Option<&BpaObject>,
    db: &TabularDatabase,
) -> Option<bool> {
    let own = obj.and_then(object_hidden);
    match id {
        ObjectId::Table { .. } => own,
        ObjectId::Column { table, .. } | ObjectId::Measure { table, .. } => {
            let parent = db
                .bpa_object("Table", None, table.as_str())
                .and_then(object_hidden);
            match (parent, own) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            }
        }
        _ => Some(false),
    }
}

pub(super) fn evaluate(rule: &Rule, db: &TabularDatabase, inputs_complete: bool) -> Evaluation {
    let complete = inputs_complete && !super::expression_rules::has_unreadable_expression(db);
    let graph = DependencyGraph::build(db, &[]);
    let objects: BTreeMap<_, _> = db.bpa_objects.values().map(|o| (o.owner(), o)).collect();
    let mut result = Evaluation::new(CoverageStatus::Evaluated);
    let uncertain: HashSet<_> = graph
        .unknown_row_sources()
        .iter()
        .flat_map(|s| &s.candidates)
        .collect();
    let uncertain_tables: HashSet<_> = uncertain
        .iter()
        .filter_map(|id| id.owning_table())
        .collect();
    let used_tables = OnceCell::new();
    for id in graph.object_ids() {
        // A role is itself a security root. A keep annotation declares a known consumer.
        if matches!(id, ObjectId::Role { .. }) || graph.kept_by(id).is_some() {
            continue;
        }
        let object = objects.get(&Owner::Model(id.clone()));
        let matched = rule.when.evaluate(&|field| match field {
            Field::Name => object.map(|o| Fact::Text(&o.name)),
            Field::HiddenWithoutInternalReferences => {
                let hidden = effectively_hidden(id, object.copied(), db);
                if hidden == Some(false) {
                    return Some(Fact::Boolean(false));
                }
                if uncertain.contains(id)
                    || matches!(id, ObjectId::Table{table} if uncertain_tables.contains(table))
                {
                    return None;
                }
                let used = match id {
                    ObjectId::Table { table } => used_tables
                        .get_or_init(|| tables_with_uses(&graph))
                        .contains(table),
                    _ => graph.has_incoming_reference(id) || !graph.named_by_m(id).is_empty(),
                };
                if used {
                    Some(Fact::Boolean(false))
                } else {
                    hidden.filter(|_| complete).map(Fact::Boolean)
                }
            }
            Field::NoInternalReferences => {
                if uncertain.contains(id) {
                    return None;
                }
                if graph.has_incoming_reference(id) || !graph.named_by_m(id).is_empty() {
                    Some(Fact::Boolean(false))
                } else {
                    complete.then_some(Fact::Boolean(true))
                }
            }
            _ => None,
        });
        result.record(matched, || {
            model_hit(
                id.clone(),
                rule,
                &db.bpa_ignored_rules,
                object.map_or(&[][..], |o| &o.ignores),
            )
        });
    }
    if let Some(source) = graph.unknown_row_sources().first() {
        result.status = CoverageStatus::Incomplete;
        result.reason = Some(format!(
            "Row source of {} in {} could not be determined.",
            source.field, source.owner
        ));
    }
    result
}
