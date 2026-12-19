//! Projection evidence for lint. Sorts, filters and display names are never
//! evidence of another implicit measure. Leave the graph bindings untouched.
use std::collections::BTreeMap;

use serde_json::Value;

use crate::identity::NameKey;
use crate::report::{ImplicitAggregation, VisualFacts};

use super::pbir::AGGREGATION_FUNCTIONS;

fn column(aggregation: &Value, aliases: &BTreeMap<NameKey, &str>) -> Option<ImplicitAggregation> {
    let code = usize::try_from(aggregation.get("Function")?.as_u64()?).ok()?;
    let function = *AGGREGATION_FUNCTIONS.get(code)?;
    let col = aggregation.pointer("/Expression/Column")?;
    let source = col.pointer("/Expression/SourceRef")?;
    let table = source.get("Entity").and_then(Value::as_str).or_else(|| {
        aliases
            .get(&NameKey::new(source.get("Source")?.as_str()?))
            .copied()
    })?;
    Some(ImplicitAggregation {
        function,
        table: NameKey::new(table),
        column: NameKey::new(col.get("Property")?.as_str()?),
        role: None,
        pointer: String::new(),
    })
}

fn insert(facts: &mut VisualFacts, value: ImplicitAggregation) {
    // A command may repeat the named prototype selection without a role.
    for other in &mut facts.aggregations {
        if other.function == value.function
            && other.table == value.table
            && other.column == value.column
        {
            if other.role.is_none() && value.role.is_some() {
                *other = value;
                return;
            }
            if value.role.is_none() || other.role == value.role {
                return;
            }
        }
    }
    facts.aggregations.push(value);
}

pub(super) fn pbir(container: &Value, facts: &mut VisualFacts) {
    let Some(state) = container.pointer("/visual/query/queryState") else {
        facts.incomplete_aggregations = container
            .pointer("/visual/query")
            .is_some_and(|q| !q.is_object());
        return;
    };
    let Some(roles) = state.as_object() else {
        facts.incomplete_aggregations = true;
        return;
    };
    for (role, data) in roles {
        let Some(projections) = data.get("projections") else {
            facts.incomplete_aggregations |= !data.is_object();
            continue;
        };
        let Some(projections) = projections.as_array() else {
            facts.incomplete_aggregations = true;
            continue;
        };
        for (index, item) in projections.iter().enumerate() {
            let Some(aggregation) = item.pointer("/field/Aggregation") else {
                facts.incomplete_aggregations |= !item.get("field").is_some_and(Value::is_object);
                continue;
            };
            if let Some(mut value) = column(aggregation, &BTreeMap::new()) {
                value.role = Some(role.clone());
                let key = role.replace('~', "~0").replace('/', "~1");
                value.pointer =
                    format!("/visual/query/queryState/{key}/projections/{index}/field/Aggregation");
                insert(facts, value);
            } else {
                facts.incomplete_aggregations = true;
            }
        }
    }
}

pub(super) fn legacy(inner: &Value, query: &Value) -> VisualFacts {
    let mut facts = VisualFacts::default();
    let mut roles = BTreeMap::<&str, Vec<&str>>::new();
    if let Some(wells) = inner.get("projections").and_then(Value::as_object) {
        for (name, well) in wells {
            for item in well.as_array().into_iter().flatten() {
                if let Some(key) = item.get("queryRef").and_then(Value::as_str) {
                    roles.entry(key).or_default().push(name);
                }
            }
        }
    }
    let prototype = inner.get("prototypeQuery").map(|q| ("config", q));
    let commands = query
        .get("Commands")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|command| {
            command
                .pointer("/SemanticQueryDataShapeCommand/Query")
                .map(|q| ("query", q))
        });
    let mut have_select = false;
    for (source, data) in prototype.into_iter().chain(commands) {
        let Some(select) = data.get("Select").and_then(Value::as_array) else {
            facts.incomplete_aggregations |= data.get("Select").is_some();
            continue;
        };
        have_select = true;
        let aliases: BTreeMap<_, _> = data
            .get("From")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| {
                Some((
                    NameKey::new(item.get("Name")?.as_str()?),
                    item.get("Entity")?.as_str()?,
                ))
            })
            .collect();
        for field in select {
            let Some(aggregation) = field.get("Aggregation") else {
                continue;
            };
            let Some(mut value) = column(aggregation, &aliases) else {
                facts.incomplete_aggregations = true;
                continue;
            };
            // Legacy files store these documents as JSON strings. A JSON
            // pointer into a string would be invalid, so point to the blob.
            value.pointer = format!("/{source}");
            if let Some(wells) = field
                .get("Name")
                .and_then(Value::as_str)
                .and_then(|key| roles.get(key))
            {
                for role in wells {
                    value.role = Some((*role).to_owned());
                    insert(&mut facts, value.clone());
                }
            } else {
                insert(&mut facts, value);
            }
        }
    }
    facts.incomplete_aggregations |= !have_select && (!roles.is_empty() || !query.is_null());
    facts
}
