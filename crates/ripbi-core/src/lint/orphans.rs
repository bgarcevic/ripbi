//! Model-internal references, independent of report reachability.
use super::{CoverageStatus, Evaluation, Fact, Field, Owner, Rule, model_hit};
use crate::{DependencyGraph, ObjectId, TabularDatabase};
use std::collections::BTreeMap;

pub(super) fn evaluate(rule: &Rule, db: &TabularDatabase, inputs_complete: bool) -> Evaluation {
    let complete = inputs_complete && !super::expression_rules::has_unreadable_expression(db);
    let graph = DependencyGraph::build(db, &[]);
    let objects: BTreeMap<_, _> = db.bpa_objects.values().map(|o| (o.owner(), o)).collect();
    let mut result = Evaluation::new(CoverageStatus::Evaluated);
    for id in graph.object_ids() {
        // A role is itself a security root. A keep annotation declares a known consumer.
        if matches!(id, ObjectId::Role { .. }) || graph.kept_by(id).is_some() {
            continue;
        }
        let object = objects.get(&Owner::Model(id.clone()));
        let matched = rule.when.evaluate(&|field| match field {
            Field::Name => object.map(|o| Fact::Text(&o.name)),
            Field::NoInternalReferences => {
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
    result
}
