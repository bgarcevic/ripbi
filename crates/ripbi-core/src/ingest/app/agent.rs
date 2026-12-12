//! Fabric Data Agent Git folders and item definition parts. A schema
//! selection establishes exposure, not evidence that a query actually ran.
use super::{
    AppModels, CodeLiteral, Ingested, ReportModel, SkipKind, SkipNotice, is_guid, relative_name,
};
use crate::report::ReportKind;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn config(root: &Path) -> Option<PathBuf> {
    [
        "Files/Config",
        "files/config",
        "Files/config",
        "files/Config",
    ]
    .into_iter()
    .map(|p| root.join(p))
    .find(|p| {
        p.join("data_agent.json").is_file()
            || ["draft", "published"].iter().any(|s| {
                p.join(s).is_dir()
                    && (p.join(s).join("stage_config.json").is_file()
                        || root
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("DataAgent")))
            })
    })
}

/// True for a Data Agent with a recognized configuration or definition part.
pub fn is_data_agent(root: &Path) -> bool {
    root.is_dir() && (root.join("DataAgentV1.json").is_file() || config(root).is_some())
}

struct Source {
    file: PathBuf,
    name: String,
    id: Option<String>,
    data: Value,
    instructions: Vec<(PathBuf, String)>,
}

fn notice(file: &Path, detail: &str) -> SkipNotice {
    SkipNotice {
        path: file.into(),
        location: None,
        kind: SkipKind::NotAnalyzed,
        detail: detail.into(),
    }
}
fn json(path: &Path, skips: &mut Vec<SkipNotice>) -> Option<Value> {
    let value = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok());
    if value.is_none() {
        skips.push(notice(path, "could not read Data Agent JSON"));
    }
    value
}
fn add_sources(file: &Path, data: &Value, parent: &[(PathBuf, String)], out: &mut Vec<Source>) {
    let mut instructions = parent.to_vec();
    if let Some(text) = data.get("aiInstructions").and_then(Value::as_str) {
        instructions.push((file.into(), text.into()));
    }
    let kind = data
        .get("type")
        .or_else(|| data.get("dataSourceType"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let dirname = file
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let fallback = dirname.strip_prefix("semantic-model-");
    if kind
        .replace(['_', '-'], "")
        .eq_ignore_ascii_case("semanticmodel")
        || (kind.is_empty() && fallback.is_some() && file.ends_with("datasource.json"))
    {
        let name = data
            .get("displayName")
            .or_else(|| data.get("name"))
            .and_then(Value::as_str)
            .or(fallback)
            .unwrap_or_default()
            .to_owned();
        let id = ["artifactId", "itemId", "semanticModelId"]
            .iter()
            .filter_map(|k| data.get(k)?.as_str())
            .find(|id| is_guid(id))
            .map(str::to_ascii_lowercase);
        out.push(Source {
            file: file.into(),
            name,
            id,
            data: data.clone(),
            instructions,
        });
        return;
    }
    match data {
        Value::Array(values) => {
            for v in values {
                add_sources(file, v, &instructions, out);
            }
        }
        Value::Object(map) => {
            for v in map.values().filter(|v| v.is_array() || v.is_object()) {
                add_sources(file, v, &instructions, out);
            }
        }
        _ => {}
    }
}
fn sources(root: &Path, skips: &mut Vec<SkipNotice>) -> Vec<Source> {
    let mut out = vec![];
    if let Some(config) = config(root) {
        for stage in ["draft", "published"] {
            let dir = config.join(stage);
            if !dir.is_dir() {
                continue;
            }
            let file = dir.join("stage_config.json");
            let mut instructions = vec![];
            if file.is_file()
                && let Some(data) = json(&file, skips)
                && let Some(text) = data["aiInstructions"].as_str()
            {
                instructions.push((file, text.into()));
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                skips.push(notice(&dir, "unreadable Data Agent stage"));
                continue;
            };
            for entry in entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            {
                let file = entry.path().join("datasource.json");
                if !file.is_file()
                    && !entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("semantic-model-")
                {
                    continue;
                }
                let Some(data) = json(&file, skips) else {
                    continue;
                };
                let start = out.len();
                add_sources(&file, &data, &instructions, &mut out);
                let examples = entry.path().join("fewshots.json");
                if out.len() > start
                    && examples.is_file()
                    && let Some(values) = json(&examples, skips)
                {
                    for src in &mut out[start..] {
                        example_queries(&examples, &values, &mut src.instructions);
                    }
                }
            }
        }
    } else {
        let file = root.join("DataAgentV1.json");
        if let Some(data) = json(&file, skips) {
            add_sources(&file, &data, &[], &mut out);
        }
    }
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}
fn example_queries(file: &Path, data: &Value, out: &mut Vec<(PathBuf, String)>) {
    if let Some(values) = data.as_array() {
        for value in values {
            example_queries(file, value, out);
        }
    } else if let Some(q) = data
        .get("query")
        .and_then(Value::as_str)
        .filter(|s| super::snapshot::is_dax(s))
    {
        out.push((file.into(), q.into()));
    } else {
        for key in ["examples", "fewshots", "exampleQueries", "fewShots"] {
            if let Some(values) = data.get(key) {
                example_queries(file, values, out);
            }
        }
    }
}

pub(super) fn catalog(root: &Path) -> AppModels {
    let mut models = AppModels::default();
    for src in sources(root, &mut vec![]) {
        let alias = if src.name.is_empty() {
            None
        } else {
            Some(src.name.as_str())
        };
        if alias.is_some() && !models.aliases.contains(&src.name) {
            models.aliases.push(src.name.clone());
        }
        if let Some(id) = src.id {
            models.add_item_id(alias, &id);
        }
    }
    models
}

fn selections(v: &Value, tables: &mut Vec<String>, invalid: &mut bool) {
    match v {
        Value::Array(items) => {
            for item in items {
                selections(item, tables, invalid);
            }
        }
        Value::Object(fields) => {
            let kind = v["type"].as_str().unwrap_or_default().to_ascii_lowercase();
            if kind.ends_with(".table") || kind == "table" {
                let selected = v
                    .get("is_selected")
                    .or_else(|| v.get("isSelected"))
                    .and_then(Value::as_bool);
                if selected == Some(false) {
                    return;
                }
                *invalid |= selected.is_none();
                // Fabric uses displayName for the source and display_name for elements.
                if let Some(name) = ["display_name", "name", "displayName"]
                    .into_iter()
                    .find_map(|key| v[key].as_str().filter(|s| !s.trim().is_empty()))
                {
                    tables.push(name.into());
                } else {
                    *invalid = true;
                }
                return;
            }
            if kind.ends_with(".column") || kind.ends_with(".measure") {
                return;
            }
            let mut nested = false;
            for child in fields.values().filter(|v| v.is_array() || v.is_object()) {
                nested = true;
                selections(child, tables, invalid);
            }
            *invalid |= !nested;
        }
        _ => *invalid = true,
    }
}

pub(super) fn load(
    root: &Path,
    names: &[&str],
    id: Option<&str>,
    explicit: bool,
) -> crate::Result<Ingested<ReportModel>> {
    let mut skips = vec![];
    let inputs = sources(root, &mut skips);
    let mut value = ReportModel {
        kind: ReportKind::DataAgent,
        name: super::app_name(root),
        ..Default::default()
    };
    let unique = inputs
        .iter()
        .map(|s| (&s.id, &s.name))
        .collect::<std::collections::HashSet<_>>()
        .len()
        == 1;
    let fold = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let mut matched = false;
    for mut src in inputs {
        let applies = match (id, src.id.as_deref()) {
            (Some(expected), Some(actual)) => actual.eq_ignore_ascii_case(expected),
            _ => {
                names
                    .iter()
                    .any(|n| !n.is_empty() && fold(n) == fold(&src.name))
                    || (explicit && (unique || names.is_empty()))
            }
        };
        if !applies {
            continue;
        }
        matched = true;
        let mut tables = vec![];
        let mut invalid = false;
        selections(&src.data["elements"], &mut tables, &mut invalid);
        if invalid {
            skips.push(notice(&src.file, "incomplete Data Agent table selection"));
        }
        let mut push = |file: &Path, text: String, schema_table: bool| {
            value.code.push(CodeLiteral {
                inferred: false,
                schema_table,
                uncertain: true,
                connector: Some(src.name.clone()),
                file: relative_name(root, file),
                line: 1,
                text,
                whole: false,
            });
        };
        tables.sort();
        tables.dedup();
        for table in tables {
            push(&src.file, table, true);
        }
        if let Some(text) = src.data["dataSourceInstructions"].as_str() {
            src.instructions.push((src.file.clone(), text.into()));
        }
        example_queries(&src.file, &src.data, &mut src.instructions);
        for (file, text) in src.instructions {
            if text.contains('[') || super::snapshot::is_dax(&text) {
                push(&file, text, false);
            }
        }
    }
    if !matched {
        skips.push(notice(
            root,
            "no Data Agent semantic source could be matched to the selected model",
        ));
    }
    Ok(Ingested { value, skips })
}
