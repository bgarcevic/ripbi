use super::{Catalog, Row};
use crate::model::BpaObject;
use serde_json::Value;

pub(super) fn supplement(obj: &mut BpaObject, row: &Row, catalog: &Catalog) {
    let count = |table, rows: &[Row], parent| {
        catalog.catalog_tables.contains(table).then(|| {
            rows.iter()
                .filter(|r| r.int(parent) == Some(row.id()))
                .count()
        })
    };
    match obj.kind.as_str() {
        "Perspective" => {
            obj.properties["tableCount"] = count(
                "PerspectiveTable",
                &catalog.perspective_tables,
                "PerspectiveID",
            )
            .into()
        }
        "ModelRole" => {
            obj.properties["memberCount"] =
                count("RoleMembership", &catalog.role_memberships, "RoleID").into()
        }
        "Column" => {
            obj.properties["hasAlternateOf"] = if catalog.catalog_tables.contains("AlternateOf") {
                catalog
                    .alternate_of
                    .iter()
                    .any(|a| a.int("ColumnID") == Some(row.id()))
                    .into()
            } else {
                row.int("AlternateOfID").map(|id| id > 0).into()
            };
        }
        "Partition" => {
            obj.properties["mode"] = match row.int("Mode") {
                Some(0) => Some("import"),
                Some(1) => Some("directQuery"),
                Some(2) => Some("default"),
                Some(3) => Some("push"),
                Some(4) => Some("dual"),
                Some(5) => Some("directLake"),
                _ => None,
            }
            .into();
            if let Some(id) = row.int("DataSourceID").filter(|id| *id != 0) {
                obj.properties["dataSource"] = catalog
                    .data_sources
                    .iter()
                    .find(|ds| ds.id() == id)
                    .and_then(|ds| ds.some_text("Name"))
                    .into();
            }
        }
        "DataSource" => {
            obj.properties["type"] = match row.int("Type") {
                Some(1) => "provider".into(),
                Some(2) => "structured".into(),
                _ => Value::Null,
            };
        }
        "Model" => {
            for (capability, table) in [
                ("unknownRoles", "Role"),
                ("unknownTablePermissions", "TablePermission"),
                ("unknownPerspectives", "Perspective"),
                ("unknownDataSources", "DataSource"),
            ] {
                if !catalog.catalog_tables.contains(table) {
                    obj.properties[capability] = 1.into();
                }
            }
            obj.properties["defaultPowerBIDataSourceVersion"] =
                match row.int("DefaultPowerBIDataSourceVersion") {
                    Some(0) => Some("powerBI_V1"),
                    Some(1) => Some("powerBI_V2"),
                    Some(2) => Some("powerBI_V3"),
                    _ => None,
                }
                .into();
            obj.properties["defaultMode"] = match row.int("DefaultMode") {
                Some(0) => Some("import"),
                Some(1) => Some("directQuery"),
                Some(4) => Some("dual"),
                Some(5) => Some("directLake"),
                _ => None,
            }
            .into();
        }
        _ => {}
    }
}
