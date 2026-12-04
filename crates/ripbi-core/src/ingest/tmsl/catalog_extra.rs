use crate::model::BpaObject;
use serde_json::Value;

fn unknown_named_rows(parent: &Value, key: &str) -> usize {
    match parent.get(key) {
        None => 0,
        Some(Value::Array(rows)) => rows
            .iter()
            .filter(|row| row.get("name").and_then(Value::as_str).is_none())
            .count(),
        Some(_) => 1,
    }
}

pub(super) fn supplement(obj: &mut BpaObject, item: &Value) {
    let count = |key| match item.get(key) {
        None => Value::from(0),
        Some(Value::Array(rows)) if rows.iter().all(Value::is_object) => rows.len().into(),
        _ => Value::Null,
    };
    match obj.kind.as_str() {
        "Model" => {
            for (key, counter) in [
                ("roles", "unknownRoles"),
                ("perspectives", "unknownPerspectives"),
                ("dataSources", "unknownDataSources"),
            ] {
                let unknown = unknown_named_rows(item, key);
                if unknown > 0 {
                    obj.properties[counter] = unknown.into();
                }
            }
            let unknown_permissions = unknown_named_rows(item, "roles")
                + item["roles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|role| role["name"].is_string())
                    .map(|role| unknown_named_rows(role, "tablePermissions"))
                    .sum::<usize>();
            if unknown_permissions > 0 {
                obj.properties["unknownTablePermissions"] = unknown_permissions.into();
            }
        }
        "Perspective" => obj.properties["tableCount"] = count("tables"),
        "ModelRole" => obj.properties["memberCount"] = count("members"),
        "Column" => {
            obj.properties["hasAlternateOf"] = match item.get("alternateOf") {
                None | Some(Value::Null) => false.into(),
                Some(Value::Object(_)) => true.into(),
                _ => Value::Null,
            };
        }
        "Partition" => {
            if let Some(ds) = item.pointer("/source/dataSource") {
                obj.properties["dataSource"] = ds.as_str().into();
            }
        }
        "DataSource" if item.get("type").is_none() => {
            obj.properties["type"] = if item.get("connectionString").is_some() {
                "provider"
            } else {
                "structured"
            }
            .into();
        }
        _ => {}
    }
}
