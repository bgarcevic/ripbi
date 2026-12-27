//! TMSL (`model.bim` and archive `DataModelSchema`) to the shared model AST.

mod catalog;
mod catalog_extra;

use std::path::Path;

use serde_json::Value;

use crate::ingest::{SkipKind, SkipNotice};
use crate::model::{
    CalculationGroup, CalculationItem, Calendar, Column, ColumnKind, ColumnPermission, Function,
    Hierarchy, HierarchyLevel, HierarchyRef, Kpi, Measure, MetadataPermission,
    ParameterValuesColumn, Partition, PartitionMode, PartitionSource, RefreshPolicy, Relationship,
    Role, SecurityFilter, SharedExpression, Table, TablePermission, TabularDatabase, Variation,
};
use crate::{Error, Result};

fn partition_mode(value: &Value) -> PartitionMode {
    PartitionMode::from_metadata(value.as_str().unwrap_or_default())
}

pub(super) fn load(
    bytes: &[u8],
    path: &Path,
    skips: &mut Vec<SkipNotice>,
    lint: bool,
) -> Result<TabularDatabase> {
    let root: Value = serde_json::from_str(&super::decode_json_text(bytes, "TMSL JSON")?)?;
    let (database, model_pointer) = root
        .pointer("/createOrReplace/database")
        .map_or((&root, "/model"), |db| {
            (db, "/createOrReplace/database/model")
        });
    let model = database.get("model").ok_or_else(|| {
        Error::UnsupportedFormat(format!("{} has no TMSL model object", path.display()))
    })?;
    let mut result = TabularDatabase {
        default_mode: model
            .get("defaultMode")
            .map(partition_mode)
            .unwrap_or(PartitionMode::Import),
        bpa_ignored_rules: bpa_ignores(model, path, || model_pointer.to_string(), "model", skips),
        name: string(database, "name"),
        ..Default::default()
    };
    if lint {
        result.compatibility_level = database["compatibilityLevel"]
            .as_u64()
            .and_then(|v| v.try_into().ok());
        catalog::capture(&mut result, model, path, model_pointer, skips);
    }
    if !model.is_object() || model.get("tables").is_some_and(|v| !v.is_array()) {
        skips.push(SkipNotice {
            path: path.to_path_buf(),
            location: Some(model_pointer.to_owned()),
            kind: SkipKind::MalformedValue,
            detail: "model or table collection could not be enumerated".into(),
        });
    }
    for (index, item) in array(model, "tables").iter().enumerate() {
        if let Some(table) = table(item, path, skips, index, model_pointer) {
            result.tables.push(table);
        }
    }
    for item in array(model, "relationships") {
        let setting = |key| item.get(key).map(|v| v.as_str().unwrap_or_default());
        result.relationships.push(Relationship {
            name: string(item, "name"),
            from_table: string(item, "fromTable").unwrap_or_default(),
            from_column: string(item, "fromColumn").unwrap_or_default(),
            to_table: string(item, "toTable").unwrap_or_default(),
            to_column: string(item, "toColumn").unwrap_or_default(),
            is_active: item
                .get("isActive")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            security_filter: setting("securityFilteringBehavior")
                .map(SecurityFilter::from_metadata)
                .unwrap_or_default(),
            rely_on_referential_integrity: item["relyOnReferentialIntegrity"]
                .as_bool()
                .unwrap_or(false),
            filtering: crate::model::RelationshipFiltering::from_metadata(
                setting("crossFilteringBehavior"),
                setting("fromCardinality"),
                setting("toCardinality"),
            ),
            storage: None,
            keep: keep(item),
        });
    }
    for item in array(model, "roles") {
        let Some(name) = string(item, "name") else {
            continue;
        };
        let mut role = Role {
            name,
            ..Default::default()
        };
        for permission in array(item, "tablePermissions") {
            let Some(table) = string(permission, "name") else {
                continue;
            };
            role.table_permissions.push(TablePermission {
                table: table.clone(),
                filter_expression: expression(permission, "filterExpression"),
            });
            for column in array(permission, "columnPermissions") {
                if let Some(name) = string(column, "name") {
                    role.column_permissions.push(ColumnPermission {
                        table: table.clone(),
                        column: name,
                        metadata_permission: metadata_permission(column),
                    });
                }
            }
        }
        result.roles.push(role);
    }
    for item in array(model, "expressions") {
        if let Some(name) = string(item, "name") {
            let parameter_values_column = item
                .get("parameterValuesColumn")
                .and_then(parse_qualified_column);
            result.expressions.push(SharedExpression {
                name,
                expression: expression(item, "expression").unwrap_or_default(),
                parameter_values_column,
                keep: keep(item),
            });
        }
    }
    for item in array(model, "functions") {
        if let Some(name) = string(item, "name") {
            result.functions.push(Function {
                name,
                expression: expression(item, "expression").unwrap_or_default(),
                is_hidden: bool_value(item, "isHidden"),
                keep: keep(item),
            });
        }
    }
    Ok(result)
}

fn table(
    item: &Value,
    path: &Path,
    skips: &mut Vec<SkipNotice>,
    index: usize,
    model_pointer: &str,
) -> Option<Table> {
    let Some(name) = string(item, "name") else {
        skips.push(SkipNotice {
            path: path.to_path_buf(),
            location: Some(format!("{model_pointer}/tables/{index}/name")),
            kind: SkipKind::MalformedValue,
            detail: "table has no name".to_string(),
        });
        return None;
    };
    let mut table = Table {
        lineage: lineage_tags(item),
        unknown_visibility: item.get("isHidden").is_some_and(|v| !v.is_boolean()),
        bpa_ignored_rules: bpa_ignores(
            item,
            path,
            || format!("{model_pointer}/tables/{index}"),
            &name,
            skips,
        ),
        is_hidden: bool_value(item, "isHidden"),
        is_private: bool_value(item, "isPrivate"),
        is_local_date_table: name.starts_with("LocalDateTable_")
            || has_annotation(item, "__PBI_LocalDateTable"),
        is_template_date_table: name.starts_with("DateTableTemplate_")
            || has_annotation(item, "__PBI_TemplateDateTable"),
        detail_rows_expression: item
            .get("defaultDetailRowsDefinition")
            .and_then(|v| expression(v, "expression")),
        keep: keep(item),
        name,
        ..Default::default()
    };
    for column in array(item, "columns") {
        if let Some(name) = string(column, "name") {
            let kind = match column.get("type").and_then(Value::as_str).unwrap_or("data") {
                "calculated" => ColumnKind::Calculated {
                    expression: expression(column, "expression").unwrap_or_default(),
                },
                "calculatedTableColumn" => ColumnKind::CalculatedTableColumn,
                _ => ColumnKind::Data,
            };
            table.columns.push(Column {
                lineage: lineage_tags(column),
                name,
                kind,
                is_hidden: bool_value(column, "isHidden"),
                is_key: bool_value(column, "isKey"),
                is_default_label: bool_value(column, "isDefaultLabel"),
                storage: None,
                source_column: string(column, "sourceColumn"),
                sort_by_column: string(column, "sortByColumn"),
                group_by_columns: column
                    .get("relatedColumnDetails")
                    .map(|details| array(details, "groupByColumns"))
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|v| string(v, "groupingColumn"))
                    .collect(),
                variations: array(column, "variations")
                    .iter()
                    .map(|v| Variation {
                        name: string(v, "name").unwrap_or_default(),
                        is_default: bool_value(v, "isDefault"),
                        relationship: string(v, "relationship"),
                        default_hierarchy: v.get("defaultHierarchy").and_then(parse_hierarchy_ref),
                    })
                    .collect(),
                keep: keep(column),
            });
        }
    }
    if item.get("measures").is_some_and(|v| !v.is_array()) {
        skips.push(SkipNotice {
            path: path.to_path_buf(),
            location: Some(format!("{model_pointer}/tables/{index}/measures")),
            kind: SkipKind::MalformedValue,
            detail: format!(
                "measure collection could not be enumerated on '{}'",
                table.name
            ),
        });
    }
    for (measure_index, measure) in array(item, "measures").iter().enumerate() {
        if let Some(name) = string(measure, "name") {
            table.measures.push(Measure {
                lineage: lineage_tags(measure),
                unknown_visibility: measure.get("isHidden").is_some_and(|v| !v.is_boolean()),
                bpa_ignored_rules: bpa_ignores(
                    measure,
                    path,
                    || format!("{model_pointer}/tables/{index}/measures/{measure_index}"),
                    &name,
                    skips,
                ),
                name,
                incomplete_expression: measure
                    .get("expression")
                    .and_then(Value::as_array)
                    .is_some_and(|lines| lines.iter().any(|line| !line.is_string())),
                expression: expression(measure, "expression").unwrap_or_default(),
                is_hidden: bool_value(measure, "isHidden"),
                is_change_detection_measure: array(measure, "extendedProperties").iter().any(
                    |property| {
                        property.get("name").and_then(Value::as_str)
                            == Some(super::CHANGE_DETECTION_METADATA)
                    },
                ),
                format_string_expression: measure
                    .get("formatStringDefinition")
                    .and_then(|v| expression(v, "expression")),
                detail_rows_expression: measure
                    .get("detailRowsDefinition")
                    .and_then(|v| expression(v, "expression")),
                kpi: measure.get("kpi").map(|v| Kpi {
                    target_expression: expression(v, "targetExpression"),
                    status_expression: expression(v, "statusExpression"),
                    trend_expression: expression(v, "trendExpression"),
                }),
                keep: keep(measure),
            });
        } else {
            skips.push(SkipNotice {
                path: path.to_path_buf(),
                location: Some(format!(
                    "{model_pointer}/tables/{index}/measures/{measure_index}"
                )),
                kind: SkipKind::MalformedValue,
                detail: format!("measure has no name on '{}'", table.name),
            });
        }
    }
    for partition in array(item, "partitions") {
        let Some(name) = string(partition, "name") else {
            continue;
        };
        let source = partition.get("source").unwrap_or(&Value::Null);
        let kind = source.get("type").and_then(Value::as_str).unwrap_or("");
        let text = expression(source, "expression").unwrap_or_default();
        let source = match kind {
            "entity"
                if let Some(name) = source
                    .get("expressionSource")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty()) =>
            {
                PartitionSource::Entity {
                    expression_source: name.to_owned(),
                }
            }
            "m" => PartitionSource::M { expression: text },
            "calculated" => PartitionSource::Calculated { expression: text },
            "query" => PartitionSource::Query {
                query: string(source, "query").unwrap_or_default(),
            },
            _ => PartitionSource::Other {
                kind: Some(kind.to_string()),
            },
        };
        table.partitions.push(Partition {
            name,
            source,
            mode: partition
                .get("mode")
                .map(partition_mode)
                .unwrap_or_default(),
        });
    }
    for hierarchy in array(item, "hierarchies") {
        if let Some(name) = string(hierarchy, "name") {
            table.hierarchies.push(Hierarchy {
                name,
                is_hidden: bool_value(hierarchy, "isHidden"),
                levels: array(hierarchy, "levels")
                    .iter()
                    .map(|level| HierarchyLevel {
                        name: string(level, "name").unwrap_or_default(),
                        column: string(level, "column").unwrap_or_default(),
                    })
                    .collect(),
                keep: keep(hierarchy),
            });
        }
    }
    if let Some(group) = item.get("calculationGroup").filter(|v| v.is_object()) {
        table.calculation_group = Some(CalculationGroup {
            incomplete_items: group.get("calculationItems").is_some_and(|v| !v.is_array())
                || array(group, "calculationItems")
                    .iter()
                    .any(|item| item.get("name").and_then(Value::as_str).is_none()),
            items: array(group, "calculationItems")
                .iter()
                .map(|v| CalculationItem {
                    name: string(v, "name").unwrap_or_default(),
                    expression: expression(v, "expression").unwrap_or_default(),
                    format_string_expression: v
                        .get("formatStringDefinition")
                        .and_then(|v| expression(v, "expression")),
                    keep: keep(v),
                })
                .collect(),
            no_selection_expression: group
                .get("noSelectionExpression")
                .and_then(|v| expression(v, "expression")),
            no_selection_format_string_expression: group
                .get("noSelectionExpression")
                .and_then(|v| v.get("formatStringDefinition"))
                .and_then(|v| expression(v, "expression")),
            multiple_or_empty_selection_expression: group
                .get("multipleOrEmptySelectionExpression")
                .and_then(|v| expression(v, "expression")),
            multiple_or_empty_selection_format_string_expression: group
                .get("multipleOrEmptySelectionExpression")
                .and_then(|v| v.get("formatStringDefinition"))
                .and_then(|v| expression(v, "expression")),
        });
    } else if item.get("calculationGroup").is_some() {
        skips.push(SkipNotice {
            path: path.to_path_buf(),
            location: Some(format!("{model_pointer}/tables/{index}/calculationGroup")),
            kind: SkipKind::MalformedValue,
            detail: format!("calculation group on '{}' is not an object", table.name),
        });
    }
    if let Some(policy) = item.get("refreshPolicy") {
        table.refresh_policy = Some(RefreshPolicy {
            policy_type: string(policy, "policyType"),
            source_expression: expression(policy, "sourceExpression"),
            change_detection: expression(policy, "pollingExpression"),
        });
    }
    table.calendars = array(item, "calendars")
        .iter()
        .filter_map(parse_calendar)
        .collect();
    Some(table)
}

fn lineage_tags(value: &Value) -> crate::model::LineageTags {
    crate::model::LineageTags {
        tag: string(value, "lineageTag").filter(|s| !s.is_empty()),
        source: string(value, "sourceLineageTag").filter(|s| !s.is_empty()),
    }
}

fn parse_calendar(calendar: &Value) -> Option<Calendar> {
    let mut parsed = Calendar {
        name: string(calendar, "name")?,
        ..Default::default()
    };
    if calendar
        .get("calendarColumnGroups")
        .is_some_and(|g| !g.is_array())
    {
        parsed.primary_time_units.push("unknown".into());
    }
    for group in array(calendar, "calendarColumnGroups") {
        if group
            .get("primaryColumn")
            .and_then(Value::as_str)
            .is_some_and(|c| !c.trim().is_empty())
        {
            parsed
                .primary_time_units
                .push(string(group, "timeUnit").unwrap_or_else(|| "unknown".into()));
        } else if !group.is_object()
            || group
                .get("primaryColumn")
                .is_some_and(|v| !v.is_string() && !v.is_null())
        {
            parsed.primary_time_units.push("unknown".into());
        }
        for key in [
            "columns",
            "primaryColumn",
            "associatedColumn",
            "associatedColumns",
        ] {
            if let Some(value) = group.get(key) {
                if let Some(name) = value.as_str() {
                    parsed.columns.push(name.to_string());
                }
                if let Some(values) = value.as_array() {
                    parsed
                        .columns
                        .extend(values.iter().filter_map(Value::as_str).map(str::to_string));
                }
            }
        }
    }
    Some(parsed)
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

fn bool_value(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn expression(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(text) => Some(text.clone()),
        Value::Array(lines) => Some(
            lines
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    }
}

fn bpa_ignores(
    object: &Value,
    path: &Path,
    pointer: impl FnOnce() -> String,
    owner: &str,
    skips: &mut Vec<SkipNotice>,
) -> Vec<String> {
    let selected = array(object, "annotations")
        .iter()
        .enumerate()
        .filter_map(|(index, a)| Some((super::bpa::priority(a.get("name")?.as_str()?)?, index, a)))
        .max_by_key(|(priority, _, _)| *priority);
    selected.map_or_else(Vec::new, |(_, index, annotation)| {
        let raw = match annotation.get("value") {
            Some(value @ Value::Object(_)) => value.to_string(),
            _ => expression(annotation, "value").unwrap_or_default(),
        };
        super::bpa::decode(
            &raw,
            path,
            format!("{}/annotations/{index}/value", pointer()),
            owner,
            skips,
        )
    })
}

fn has_annotation(value: &Value, name: &str) -> bool {
    array(value, "annotations")
        .iter()
        .any(|v| v.get("name").and_then(Value::as_str) == Some(name))
}

/// The reason of a [`KEEP_ANNOTATION`](crate::model::KEEP_ANNOTATION) on the object,
/// when it carries one. TMSL writes an annotation value as a string or, when
/// it spans lines, as an array of them.
fn keep(value: &Value) -> Option<String> {
    let annotation = array(value, "annotations").iter().find(|v| {
        v.get("name")
            .and_then(Value::as_str)
            .is_some_and(crate::model::is_keep_annotation)
    })?;
    Some(expression(annotation, "value").unwrap_or_default())
}

fn metadata_permission(value: &Value) -> Option<MetadataPermission> {
    match value.get("metadataPermission")?.as_str()? {
        "none" => Some(MetadataPermission::Denied),
        "read" => Some(MetadataPermission::Granted),
        _ => None,
    }
}

fn parse_qualified_column(value: &Value) -> Option<ParameterValuesColumn> {
    if value.is_object() {
        return Some(ParameterValuesColumn {
            table: string(value, "table")?,
            column: string(value, "column")?,
        });
    }
    let text = value.as_str()?;
    let (table, column) = text.rsplit_once('.')?;
    Some(ParameterValuesColumn {
        table: table.trim_matches('\'').to_string(),
        column: column.trim_matches('\'').to_string(),
    })
}

fn parse_hierarchy_ref(value: &Value) -> Option<HierarchyRef> {
    if let Some(text) = value.as_str() {
        let (table, hierarchy) = text.rsplit_once('.')?;
        return Some(HierarchyRef {
            table: table.trim_matches('\'').to_string(),
            hierarchy: hierarchy.trim_matches('\'').to_string(),
        });
    }
    Some(HierarchyRef {
        table: string(value, "table")?,
        hierarchy: string(value, "hierarchy").or_else(|| string(value, "name"))?,
    })
}
