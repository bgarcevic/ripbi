//! Recover authored modules from source maps. Map paths are virtual labels,
//! never filesystem instructions. Only read sidecars next to a known script.
use super::{SkipKind, SkipNotice, is_source};
use base64::Engine as _;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
};

const MAP_LIMIT: usize = 8 * 1024 * 1024;
const TOTAL_LIMIT: usize = 32 * 1024 * 1024;

fn label(name: &str) -> Option<String> {
    let name = name.split('?').next()?.replace('\\', "/");
    if name.chars().any(char::is_control) || name.len() > 2048 {
        return None;
    }
    let parts: Vec<_> = name
        .split('/')
        .filter(|p| !matches!(*p, "" | "." | "..") && !p.contains(':'))
        .collect();
    if parts
        .iter()
        .any(|p| matches!(*p, "node_modules" | "__tests__" | "__mocks__"))
        || !is_source(parts.last()?)
    {
        return None;
    }
    Some(parts.join("/"))
}

fn recover(
    map: &Value,
    prefix: &str,
    modules: &mut BTreeMap<String, String>,
    budget: &mut usize,
) -> bool {
    if map.get("version").and_then(Value::as_u64) != Some(3) {
        return false;
    }
    if let Some(sections) = map.get("sections").and_then(Value::as_array) {
        let mut complete = !sections.is_empty();
        for section in sections {
            complete &= recover(&section["map"], prefix, modules, budget);
        }
        return complete;
    }
    let (Some(paths), Some(content)) =
        (map["sources"].as_array(), map["sourcesContent"].as_array())
    else {
        return false;
    };
    let mut complete = paths.len() == content.len();
    for (path, text) in paths.iter().zip(content) {
        let Some(name) = path.as_str().and_then(label) else {
            continue;
        };
        let Some(text) = text.as_str() else {
            complete = false;
            continue;
        };
        let key = format!("{prefix}/{name}");
        if let Some(existing) = modules.get(&key) {
            complete &= existing == text;
            continue;
        }
        if modules.len() >= 4096 || key.len() + text.len() > *budget {
            return false;
        }
        *budget -= key.len() + text.len();
        modules.insert(key, text.to_string());
    }
    complete
}

pub(super) fn expand(
    root: &Path,
    sources: &mut Vec<(String, String)>,
    skips: &mut Vec<SkipNotice>,
) {
    let mut maps = BTreeMap::new();
    let mut modules = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut budget = TOTAL_LIMIT;
    for (file, text) in std::mem::take(sources) {
        if file.ends_with(".map") {
            maps.insert(file, text);
        } else {
            sources.push((file, text));
        }
    }
    for (script, source) in sources.iter() {
        let url = source
            .lines()
            .rev()
            .take(4)
            .find_map(|line| {
                line.trim()
                    .strip_prefix("//# sourceMappingURL=")
                    .or_else(|| line.trim().strip_prefix("//@ sourceMappingURL="))
            })
            .map(str::trim);
        let path = Path::new(script);
        let Some(filename) = path.file_name().and_then(|f| f.to_str()) else {
            continue;
        };
        let sidecar = format!("{filename}.map");
        let name = url
            .filter(|u| u.ends_with(".map") && !u.contains(['/', ':', '\\']))
            .unwrap_or(&sidecar);
        let dir = path.parent().unwrap_or(Path::new(""));
        let key = dir.join(name).to_string_lossy().replace('\\', "/");
        let bytes = if let Some(data) = url
            .and_then(|v| v.strip_prefix("data:application/json"))
            .and_then(|s| s.split_once(";base64,").map(|(_, data)| data))
        {
            (data.len() <= MAP_LIMIT * 2)
                .then(|| base64::engine::general_purpose::STANDARD.decode(data).ok())
                .flatten()
        } else if !seen.insert(key.clone()) {
            continue;
        } else if let Some(map) = maps.remove(&key) {
            Some(map.into_bytes())
        } else if script.contains(".zip/") {
            if url.is_none() {
                continue;
            }
            None
        } else {
            let file = root.join(&key);
            if !file.exists() && url.is_none() {
                continue;
            }
            file.symlink_metadata()
                .ok()
                .filter(|m| m.is_file() && m.len() <= MAP_LIMIT as u64)
                .and_then(|_| fs::read(file).ok())
        };
        let ok = bytes
            .filter(|b| b.len() <= MAP_LIMIT && b.len() <= budget)
            .and_then(|b| {
                budget -= b.len();
                serde_json::from_slice::<Value>(&b).ok()
            })
            .is_some_and(|map| {
                recover(
                    &map,
                    format!("mapped/{}", dir.display()).trim_end_matches('/'),
                    &mut modules,
                    &mut budget,
                )
            });
        if !ok {
            skips.push(SkipNotice{
                path:root.join(script),
                location:None,
                kind:SkipKind::NotAnalyzed,
                detail:"source map missing, invalid, oversized or lacking embedded source. Scanned generated code".into(),
            });
        }
    }
    sources.extend(modules);
}
