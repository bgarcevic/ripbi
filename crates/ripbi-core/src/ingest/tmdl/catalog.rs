use super::{
    Node, SkipNotice, TabularDatabase, bpa_ignores, catalog_extra, parse_column_ref, unquote,
};
use crate::model::BpaObject;
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn capture(
    db: &mut TabularDatabase,
    roots: &[Node],
    path: &Path,
    skips: &mut Vec<SkipNotice>,
) {
    for node in roots {
        capture_node(db, node, None, None, path, skips);
    }
    if roots.iter().any(|r| r.key == "model")
        && let Some(obj) = db.bpa_objects.values_mut().find(|o| o.kind == "Model")
    {
        annotations(obj, roots);
    }
}

fn annotations(obj: &mut BpaObject, nodes: &[Node]) {
    for a in nodes.iter().filter(|n| n.key == "annotation") {
        if let Some(name) = &a.name
            && super::super::bpa::is_lint_annotation(name)
        {
            obj.properties["annotations"][unquote(name)] = a.text().unwrap_or_default().into();
        }
    }
}

fn capture_node(
    db: &mut TabularDatabase,
    node: &Node,
    parent: Option<&str>,
    table: Option<&str>,
    path: &Path,
    skips: &mut Vec<SkipNotice>,
) {
    let kind = match node.key.as_str() {
        "model" => "Model",
        "table" => "Table",
        "column" => "Column",
        "measure" => "Measure",
        "relationship" => "Relationship",
        "role" => "ModelRole",
        "tablePermission" => "TablePermission",
        "dataSource" => "DataSource",
        "perspective" => "Perspective",
        "hierarchy" => "Hierarchy",
        "level" => "Level",
        "partition" => "Partition",
        "calculationGroup" => "CalculationGroup",
        "calculationItem" => "CalculationItem",
        "kpi" => "KPI",
        "expression" if parent.is_none() => "NamedExpression",
        _ => return,
    };
    let Some(name) = node.name.as_deref().map(unquote).or_else(|| {
        matches!(kind, "CalculationGroup" | "KPI").then(|| parent.unwrap_or_default().to_owned())
    }) else {
        return;
    };
    let owner_parent = match kind {
        "Table" | "Model" | "ModelRole" | "Perspective" | "NamedExpression" | "DataSource"
        | "Relationship" => None,
        "Level" => Some(format!(
            "{}[{}]",
            table.unwrap_or_default(),
            parent.unwrap_or_default()
        )),
        "KPI" | "CalculationItem" => table.map(str::to_owned),
        _ => parent.map(str::to_owned),
    };
    let mut obj = BpaObject {
        kind: kind.into(),
        name: name.clone(),
        parent: owner_parent,
        path: path.into(),
        line: Some(node.line),
        ..Default::default()
    };
    if let Some(description) = &node.description {
        obj.properties["description"] = description.as_str().into();
    }
    for c in &node.children {
        let key = c.key.as_str();
        match key {
            "dataType"
            | "formatString"
            | "summarizeBy"
            | "sourceColumn"
            | "description"
            | "dataCategory"
            | "mode"
            | "defaultMode"
            | "defaultPowerBIDataSourceVersion"
            | "metadataPermission" => {
                obj.properties[key] = c.text().into();
            }
            "isKey" | "isAvailableInMdx" | "isHidden" => {
                obj.properties[key] = match c.text() {
                    None => true.into(),
                    Some(v) => v.parse::<bool>().ok().into(),
                };
            }
            _ => {}
        }
    }
    if kind == "Column" {
        obj.properties["variationDefaults"] = node
            .children
            .iter()
            .filter(|c| c.key == "variation")
            .flat_map(|v| v.children.iter())
            .filter(|c| c.key == "defaultColumn")
            .map(|c| {
                c.text().and_then(parse_column_ref).map_or(
                    Value::Null,
                    |(t, column)| json!({"table":t.as_deref().or(table),"column":column}),
                )
            })
            .collect();
    }
    annotations(&mut obj, &node.children);
    // The main mapper already reports malformed annotations on these owners.
    let mut discarded = Vec::new();
    let sink = if matches!(kind, "Table" | "Measure" | "Model") {
        &mut discarded
    } else {
        &mut *skips
    };
    obj.ignores = bpa_ignores(node.children.iter(), path, &name, sink);
    catalog_extra::supplement(&mut obj, node);
    db.insert_bpa_object(obj);
    let home = if kind == "Table" {
        Some(name.as_str())
    } else {
        table
    };
    for child in &node.children {
        capture_node(db, child, Some(&name), home, path, skips);
    }
}
