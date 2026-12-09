use super::{Node, unquote};
use crate::model::BpaObject;
use serde_json::Value;

pub(super) fn supplement(obj: &mut BpaObject, node: &Node) {
    let child = |key| node.children.iter().find(|c| c.key == key);
    let count = |key| Value::from(node.children.iter().filter(|c| c.key == key).count());
    match node.key.as_str() {
        "perspective" => obj.properties["tableCount"] = count("perspectiveTable"),
        "role" => obj.properties["memberCount"] = count("member"),
        "dataSource" => obj.properties["type"] = node.text().unwrap_or("structured").into(),
        "column" => obj.properties["hasAlternateOf"] = child("alternateOf").is_some().into(),
        "partition" => {
            if let Some(mode) = child("mode") {
                obj.properties["mode"] = mode.text().into();
            }
            if let Some(source) = child("source")
                && let Some(ds) = source.children.iter().find(|c| c.key == "dataSource")
            {
                obj.properties["dataSource"] = ds.text().map(unquote).into();
            }
        }
        _ => {}
    }
}
