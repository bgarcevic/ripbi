//! Compact report facts that cannot be recovered from normalized field bindings.
//! In particular, literal alt text and a projection with several references
//! must survive as one authored property and one projection respectively.

use crate::report::{Visual, VisualFacts};
use serde_json::Value;

pub(super) fn custom_visuals(report: &Value) -> Option<Vec<String>> {
    match report.as_object()?.get("publicCustomVisuals") {
        None => Some(Vec::new()),
        Some(list) => list
            .as_array()?
            .iter()
            .map(|name| Some(name.as_str()?.to_owned()))
            .collect(),
    }
}

pub(super) fn visual_facts(container: &Value, visual: &Visual, folder: &str) -> VisualFacts {
    let objects = container.pointer("/visual/visualContainerObjects");
    let mut projection_count = Some(0);
    let mut hex_colour = false;
    inspect(container, &mut projection_count, &mut hex_colour);
    VisualFacts {
        alternate_folder: (folder != visual.name.as_str()).then(|| folder.to_owned()),
        hidden: container
            .get("isHidden")
            .map_or(Some(false), Value::as_bool),
        has_alt_text: alt_text(objects),
        projection_count,
        top_n: uses_filter(container, "TopN"),
        advanced: uses_filter(container, "Advanced"),
        show_all_categories: category_show_all(container),
        hex_colour,
        ..Default::default()
    }
}

/// Mirrors the upstream recursive projection count and its hex-pattern test
/// across the entire visual JSON, including literal text.
fn inspect(value: &Value, projections: &mut Option<u64>, hex: &mut bool) {
    match value {
        Value::Array(values) => {
            for value in values {
                inspect(value, projections, hex);
            }
        }
        Value::Object(map) => {
            for (key, value) in map {
                if key == "projections" {
                    *projections =
                        projections.and_then(|n| Some(n + value.as_array()?.len() as u64));
                }
                *hex |= hex_literal(key);
                inspect(value, projections, hex);
            }
        }
        Value::String(value) => *hex |= hex_literal(value),
        _ => {}
    }
}

fn hex_literal(s: &str) -> bool {
    s.as_bytes()
        .windows(4)
        .any(|w| w[0] == b'#' && w[1..].iter().all(u8::is_ascii_hexdigit))
}

fn alt_text(objects: Option<&Value>) -> Option<bool> {
    let Some(objects) = objects else {
        return Some(false);
    };
    let Some(general) = objects.as_object()?.get("general") else {
        return Some(false);
    };
    let mut result = Some(false);
    for entry in general.as_array()? {
        let Some(properties) = entry
            .as_object()
            .and_then(|e| e.get("properties"))
            .and_then(Value::as_object)
        else {
            result = None;
            continue;
        };
        let Some(alt) = properties.get("altText") else {
            continue;
        };
        let expression = alt.get("expr").and_then(Value::as_object);
        if let Some(literal) = expression
            .and_then(|e| e.get("Literal"))
            .and_then(|v| v.get("Value"))
            .and_then(Value::as_str)
        {
            if let Some(text) = literal
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
            {
                if !text.trim().is_empty() {
                    return Some(true);
                }
            } else {
                result = None;
            }
        } else if expression.is_some_and(|e| {
            ["Measure", "Column", "Aggregation"].iter().any(|key| {
                e.get(*key)
                    .is_some_and(|v| v.as_object().is_some_and(|m| !m.is_empty()))
            })
        }) {
            return Some(true);
        } else {
            result = None;
        }
    }
    result
}

fn uses_filter(container: &Value, kind: &str) -> Option<bool> {
    let Some(config) = container.get("filterConfig") else {
        return Some(false);
    };
    let Some(filters) = config.as_object()?.get("filters") else {
        return Some(false);
    };
    let mut result = Some(false);
    for filter in filters.as_array()? {
        match filter.get("type").and_then(Value::as_str) {
            Some(name) if name.eq_ignore_ascii_case(kind) => return Some(true),
            None => result = None,
            _ => {}
        }
    }
    result
}

fn category_show_all(container: &Value) -> Option<bool> {
    let mut node = container;
    for key in ["visual", "query", "queryState", "Category", "showAll"] {
        let Some(next) = node.as_object()?.get(key) else {
            return Some(false);
        };
        node = next;
    }
    node.as_bool()
}
