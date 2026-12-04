use super::{Catalog, Row, SkipNotice, TabularDatabase, catalog_extra};
use crate::model::BpaObject;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;

/// Resolve SQLite catalog IDs while preserving the original owner for annotations.
pub(super) fn capture(
    db: &mut TabularDatabase,
    cat: &Catalog,
    path: &Path,
    skips: &mut Vec<SkipNotice>,
) {
    let table_names: HashMap<_, _> = cat
        .tables
        .iter()
        .filter(|r| r.int("SystemFlags").unwrap_or(0) & 1 == 0)
        .filter_map(|r| Some((r.id(), r.name()?)))
        .collect();
    let roles: HashMap<_, _> = cat
        .roles
        .iter()
        .filter_map(|r| Some((r.id(), r.name()?)))
        .collect();
    let by_table = |r: &Row| table_names.get(&r.int("TableID")?);
    let hierarchies: HashMap<_, _> = cat
        .hierarchies
        .iter()
        .filter_map(|r| Some((r.id(), format!("{}[{}]", by_table(r)?, r.name()?))))
        .collect();
    let groups: HashMap<_, _> = cat
        .calculation_groups
        .iter()
        .filter_map(|r| {
            let name = by_table(r).or_else(|| {
                cat.tables
                    .iter()
                    .find(|t| t.int("CalculationGroupID") == Some(r.id()))
                    .and_then(|t| table_names.get(&t.id()))
            })?;
            Some((r.id(), name))
        })
        .collect();
    let column_names: HashMap<_, _> = cat
        .columns
        .iter()
        .filter_map(|r| Some((r.id(), (by_table(r)?, r.name()?))))
        .collect();
    let mut variations: HashMap<i64, Vec<Value>> = HashMap::new();
    for row in &cat.variations {
        if let Some(column) = row.int("ColumnID")
            && let Some(target) = row.int("DefaultColumnID").filter(|n| *n > 0)
        {
            variations.entry(column).or_default().push(
                column_names
                    .get(&target)
                    .map_or(Value::Null, |(t, c)| json!({"table":t,"column":c})),
            );
        }
    }
    let mut annotations: HashMap<(i64, i64), Vec<&Row>> = HashMap::new();
    for r in &cat.annotations {
        if let (Some(kind), Some(id)) = (r.int("ObjectType"), r.int("ObjectID")) {
            annotations.entry((kind, id)).or_default().push(r);
        }
    }
    let ignored = cat.bpa_annotations();
    for (kind, code, rows) in [
        ("Model", 1, &cat.models),
        ("DataSource", 2, &cat.data_sources),
        ("Table", 3, &cat.tables),
        ("Column", 4, &cat.columns),
        ("Partition", 6, &cat.partitions),
        ("Relationship", 7, &cat.relationships),
        ("Measure", 8, &cat.measures),
        ("Hierarchy", 9, &cat.hierarchies),
        ("Level", 10, &cat.levels),
        ("KPI", 12, &cat.kpis),
        ("Perspective", 29, &cat.perspectives),
        ("ModelRole", 34, &cat.roles),
        ("TablePermission", 36, &cat.table_permissions),
        ("NamedExpression", 41, &cat.expressions),
        ("CalculationGroup", 46, &cat.calculation_groups),
        ("CalculationItem", 47, &cat.calculation_items),
    ] {
        for r in rows {
            if kind == "Column" && r.int("Type") == Some(3) {
                continue;
            }
            let owner = match kind {
                "Table" => table_names.get(&r.id()).map(|n| (n.clone(), None)),
                "Column" | "Partition" | "Measure" | "Hierarchy" => {
                    by_table(r).and_then(|t| Some((r.name()?, Some(t.clone()))))
                }
                "Level" => hierarchies
                    .get(&r.int("HierarchyID").unwrap_or(-1))
                    .and_then(|h| Some((r.name()?, Some(h.clone())))),
                "TablePermission" => by_table(r)
                    .and_then(|t| Some((t.clone(), Some(roles.get(&r.int("RoleID")?)?.clone())))),
                "CalculationGroup" => groups
                    .get(&r.id())
                    .map(|t| (t.to_string(), Some(t.to_string()))),
                "CalculationItem" => r
                    .int("CalculationGroupID")
                    .and_then(|g| Some((r.name()?, Some(groups.get(&g)?.to_string())))),
                "KPI" => cat
                    .measures
                    .iter()
                    .find(|m| r.int("MeasureID") == Some(m.id()) || m.int("KPIID") == Some(r.id()))
                    .and_then(|m| Some((m.name()?, Some(by_table(m)?.clone())))),
                "Model" => Some((r.name().unwrap_or_else(|| "Model".into()), None)),
                _ => r.name().map(|n| (n, None)),
            };
            let Some((name, parent)) = owner else {
                continue;
            };
            let mut obj = BpaObject {
                kind: kind.into(),
                name,
                parent,
                path: path.into(),
                ..Default::default()
            };
            for (key, col) in [
                ("description", "Description"),
                ("dataCategory", "DataCategory"),
                ("sourceColumn", "SourceColumn"),
                ("formatString", "FormatString"),
            ] {
                if let Some(v) = r.text(col) {
                    obj.properties[key] = v.into();
                }
            }
            if kind == "Column" {
                let ty = r
                    .int("ExplicitDataType")
                    .filter(|i| !matches!(i, 1 | 19))
                    .or_else(|| r.int("InferredDataType"))
                    .or_else(|| r.int("DataType"));
                obj.properties["dataType"] = match ty {
                    Some(2) => Some("string"),
                    Some(6) => Some("int64"),
                    Some(8) => Some("double"),
                    Some(9) => Some("dateTime"),
                    Some(10) => Some("decimal"),
                    Some(11) => Some("boolean"),
                    Some(17) => Some("binary"),
                    Some(20) => Some("variant"),
                    _ => None,
                }
                .into();
                obj.properties["summarizeBy"] = match r.int("SummarizeBy") {
                    Some(1) => Some("default"),
                    Some(2) => Some("none"),
                    Some(3) => Some("sum"),
                    Some(4) => Some("min"),
                    Some(5) => Some("max"),
                    Some(6) => Some("count"),
                    Some(7) => Some("average"),
                    Some(8) => Some("distinctCount"),
                    _ => None,
                }
                .into();
                obj.properties["variationDefaults"] =
                    variations.remove(&r.id()).unwrap_or_default().into();
                for (key, col) in [("isKey", "IsKey"), ("isAvailableInMdx", "IsAvailableInMDX")] {
                    obj.properties[key] = r
                        .int(col)
                        .or_else(|| {
                            r.int("IsAvailableInMdx")
                                .filter(|_| key == "isAvailableInMdx")
                        })
                        .filter(|n| matches!(n, 0 | 1))
                        .map(|n| n == 1)
                        .into();
                }
            }
            if let Some(h) = r.int("IsHidden") {
                obj.properties["isHidden"] = matches!(h, 0 | 1).then_some(h == 1).into();
            }
            if kind == "TablePermission" {
                obj.properties["metadataPermission"] = match r.int("MetadataPermission") {
                    Some(0) => Some("default"),
                    Some(1) => Some("none"),
                    Some(2) => Some("read"),
                    _ => None,
                }
                .into();
            }
            for a in annotations.get(&(code, r.id())).into_iter().flatten() {
                if let Some(key) = a.name()
                    && crate::ingest::bpa::is_lint_annotation(&key)
                {
                    obj.properties["annotations"][key] = a.text("Value").into();
                }
            }
            if let Some((_, a)) = ignored.get(&(code, r.id())) {
                let mut discarded = vec![];
                let sink = if matches!(kind, "Model" | "Table" | "Measure") {
                    &mut discarded
                } else {
                    &mut *skips
                };
                obj.ignores = crate::ingest::bpa::decode(
                    &a.text("Value").unwrap_or_default(),
                    path,
                    format!("Annotation#{}", a.id()),
                    &obj.name,
                    sink,
                );
            }
            catalog_extra::supplement(&mut obj, r, cat);
            db.insert_bpa_object(obj);
        }
    }
}
