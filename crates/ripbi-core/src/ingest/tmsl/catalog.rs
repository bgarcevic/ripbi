use super::{SkipNotice, TabularDatabase, Value, array, bpa_ignores, catalog_extra};
use crate::model::BpaObject;
use std::path::Path;

pub(super) fn capture(
    db: &mut TabularDatabase,
    model: &Value,
    path: &Path,
    pointer: &str,
    skips: &mut Vec<SkipNotice>,
) {
    let name = db.name.clone().unwrap_or_else(|| "Model".into());
    let mut reader = Reader { db, path, skips };
    reader.object("Model", &name, None, model, pointer);
    for (key, kind) in [
        ("relationships", "Relationship"),
        ("roles", "ModelRole"),
        ("perspectives", "Perspective"),
        ("dataSources", "DataSource"),
        ("expressions", "NamedExpression"),
        ("tables", "Table"),
    ] {
        for (i, item) in array(model, key).iter().enumerate() {
            let Some(name) = item["name"].as_str() else {
                continue;
            };
            let ptr = format!("{pointer}/{key}/{i}");
            reader.object(kind, name, None, item, &ptr);
            if kind == "ModelRole" {
                reader.children(item, &ptr, "tablePermissions", "TablePermission", name);
            }
            if kind != "Table" {
                continue;
            }
            for (key, child_kind) in [
                ("partitions", "Partition"),
                ("columns", "Column"),
                ("measures", "Measure"),
                ("hierarchies", "Hierarchy"),
            ] {
                reader.children(item, &ptr, key, child_kind, name);
                for (j, child) in array(item, key).iter().enumerate() {
                    let Some(child_name) = child["name"].as_str() else {
                        continue;
                    };
                    let nested = format!("{ptr}/{key}/{j}");
                    if key == "hierarchies" {
                        reader.children(
                            child,
                            &nested,
                            "levels",
                            "Level",
                            &format!("{name}[{child_name}]"),
                        );
                    }
                    if key == "measures"
                        && let Some(kpi) = child.get("kpi").filter(|v| v.is_object())
                    {
                        reader.object("KPI", child_name, Some(name), kpi, &format!("{nested}/kpi"));
                    }
                }
            }
            if let Some(group) = item.get("calculationGroup").filter(|v| v.is_object()) {
                let nested = format!("{ptr}/calculationGroup");
                reader.object("CalculationGroup", name, Some(name), group, &nested);
                reader.children(group, &nested, "calculationItems", "CalculationItem", name);
            }
        }
    }
}

struct Reader<'a> {
    db: &'a mut TabularDatabase,
    path: &'a Path,
    skips: &'a mut Vec<SkipNotice>,
}
impl Reader<'_> {
    fn children(&mut self, item: &Value, pointer: &str, key: &str, kind: &str, parent: &str) {
        for (i, child) in array(item, key).iter().enumerate() {
            if let Some(name) = child["name"].as_str() {
                self.object(
                    kind,
                    name,
                    Some(parent),
                    child,
                    &format!("{pointer}/{key}/{i}"),
                );
            }
        }
    }
    fn object(
        &mut self,
        kind: &str,
        name: &str,
        parent: Option<&str>,
        item: &Value,
        pointer: &str,
    ) {
        let mut obj = BpaObject {
            kind: kind.into(),
            name: name.into(),
            parent: parent.map(str::to_owned),
            path: self.path.into(),
            pointer: Some(pointer.into()),
            ..Default::default()
        };
        for key in [
            "dataType",
            "dataCategory",
            "type",
            "isHidden",
            "isKey",
            "isAvailableInMdx",
            "sourceColumn",
            "summarizeBy",
            "mode",
            "metadataPermission",
            "defaultMode",
            "defaultPowerBIDataSourceVersion",
            "formatString",
            "description",
        ] {
            if let Some(v) = item.get(key) {
                obj.properties[key] = match v {
                    Value::Array(lines) if lines.iter().all(Value::is_string) => {
                        super::expression(item, key).into()
                    }
                    Value::String(_) | Value::Bool(_) => v.clone(),
                    _ => Value::Null,
                };
            }
        }
        // The semantic AST owns expression text. Retain only evidence that an
        // explicitly supplied expression could not be decoded.
        for key in [
            "expression",
            "statusExpression",
            "trendExpression",
            "targetExpression",
            "filterExpression",
        ] {
            if item.get(key).is_some_and(|v| !expression_readable(v)) {
                obj.properties[key] = Value::Null;
            }
        }
        if item.get("formatStringDefinition").is_some_and(|def| {
            def.get("expression")
                .is_none_or(|v| !expression_readable(v))
        }) {
            obj.properties["formatStringDefinition"] = Value::Null;
        }
        if kind == "Column" {
            obj.properties["variationDefaults"] = array(item, "variations")
                .iter()
                .filter_map(|v| v.get("defaultColumn"))
                .cloned()
                .collect();
        }
        for a in array(item, "annotations") {
            if let Some(key) = a["name"].as_str()
                && super::super::bpa::is_lint_annotation(key)
            {
                obj.properties["annotations"][key] = super::expression(a, "value")
                    .or_else(|| a["value"].as_i64().map(|n| n.to_string()))
                    .into();
            }
        }
        let mut discarded = Vec::new();
        let sink = if matches!(kind, "Model" | "Table" | "Measure") {
            &mut discarded
        } else {
            &mut *self.skips
        };
        obj.ignores = bpa_ignores(item, self.path, || pointer.into(), name, sink);
        catalog_extra::supplement(&mut obj, item);
        self.db.insert_bpa_object(obj);
    }
}

fn expression_readable(v: &Value) -> bool {
    v.is_string()
        || v.as_array()
            .is_some_and(|lines| lines.iter().all(Value::is_string))
}
