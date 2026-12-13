//! Both language readers record submitted requests and the JSON documents a producer writes.
use super::*;
use crate::dax::{TokenKind, tokenize};
use Value as V;

pub(in crate::ingest::app) struct Batch<'a> {
    root: &'a Path,
    unresolved: BTreeSet<String>,
    requests: Vec<(String, V, String)>,
    pub(in crate::ingest::app) writes: Vec<(PathBuf, V)>,
    pub(in crate::ingest::app) renames: BTreeMap<PathBuf, PathBuf>,
}
impl<'a> Batch<'a> {
    pub(in crate::ingest::app) fn new(root: &'a Path) -> Self {
        Self {
            root,
            unresolved: Default::default(),
            requests: vec![],
            writes: vec![],
            renames: Default::default(),
        }
    }
    pub(in crate::ingest::app) fn has_producer(&self) -> bool {
        !self.requests.is_empty() && !self.writes.is_empty()
    }

    pub(in crate::ingest::app) fn finish(
        &mut self,
        out: &mut Snapshot,
        entry: &str,
        exhausted: bool,
    ) {
        if self.writes.is_empty() && (!exhausted || self.requests.is_empty()) {
            return;
        }
        if exhausted {
            out.notices.insert((
                String::new(),
                entry.to_owned(),
                "snapshot builder exceeded the static analysis limit".into(),
            ));
        }
        for site in &self.unresolved {
            out.notices.insert((
                String::new(),
                site.clone(),
                "could not resolve executeQueries dataset".into(),
            ));
        }
        let mut keys = BTreeMap::<String, BTreeSet<String>>::new();
        for (target, q, _) in &self.requests {
            if let V::Symbol(s) = q {
                keys.entry(s.clone()).or_default().insert(target.clone());
            }
        }
        let mut recovered = BTreeSet::new();
        for (path, doc) in &self.writes {
            let path = self.renames.get(path).unwrap_or(path);
            let mut fields = vec![];
            keyed_fields(doc, &mut vec![], &mut fields);
            if fields.is_empty() {
                continue;
            }
            let Some(data) = self
                .read(path)
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            else {
                continue;
            };
            for (fields, syms) in fields {
                let Some(map) = fields
                    .iter()
                    .try_fold(&data, |value, k| value.get(k))
                    .and_then(|v| v.as_object())
                else {
                    continue;
                };
                let routes: BTreeSet<_> =
                    syms.iter().filter_map(|s| keys.get(s)).flatten().collect();
                let location = format!("{} /{}", path.display(), fields.join("/"));
                let owners = out.cache_targets.entry(location.clone()).or_default();
                owners.extend(routes.iter().map(|t| (*t).clone()));
                if syms.iter().any(|s| !keys.contains_key(s)) {
                    owners.insert(String::new());
                }
                // One key space must belong wholly to one destination.
                if routes.len() != 1 || owners.contains("") {
                    continue;
                }
                let Some(target) = routes.first() else {
                    continue;
                };
                let different_model = ["modelId", "datasetId"]
                    .iter()
                    .filter_map(|field| data.get(field).and_then(|v| v.as_str()))
                    .any(|id| is_guid(id) && is_guid(target) && !id.eq_ignore_ascii_case(target));
                if different_model {
                    continue;
                }
                if !map.is_empty() && map.keys().all(|q| is_dax(q)) {
                    for q in map.keys() {
                        out.queries
                            .insert(((*target).clone(), location.clone(), q.clone()));
                    }
                    recovered.extend(syms);
                }
            }
        }
        for (target, value, site) in std::mem::take(&mut self.requests) {
            if target.is_empty() {
                continue;
            }
            if let V::Symbol(s) = &value
                && recovered.contains(s)
            {
                continue;
            }
            if let Some((q, origin)) = self.materialize(&value)
                && is_dax(&q)
                && scalar_interpolations(&q)
            {
                out.queries
                    .insert((target, format!("{origin} via {site}"), q));
            } else {
                out.notices.insert((
                    target,
                    site,
                    "could not resolve all DAX sent by this snapshot builder".into(),
                ));
            }
        }
    }

    fn local_file(&self, path: &Path) -> Option<PathBuf> {
        let abs = self.root.join(path).canonicalize().ok()?;
        (abs.starts_with(self.root.canonicalize().ok()?) && abs.is_file()).then_some(abs)
    }
    fn read(&self, path: &Path) -> Option<String> {
        let abs = self.local_file(path)?;
        if abs.metadata().ok()?.len() > 32 * 1024 * 1024 {
            return None;
        }
        fs::read_to_string(abs).ok()
    }
    fn example_path(path: &Path) -> Option<PathBuf> {
        if path.extension()?.to_str()? != "json" {
            return None;
        }
        Some(path.with_file_name(format!("{}.example.json", path.file_stem()?.to_str()?)))
    }
    pub(in crate::ingest::app) fn config_exists(&self, path: &Path) -> bool {
        self.local_file(path).is_some()
            || Self::example_path(path)
                .and_then(|p| self.local_file(&p))
                .is_some()
    }
    pub(in crate::ingest::app) fn materialize(&self, v: &V) -> Option<(String, String)> {
        match v {
            V::Text(s, site) => Some((s.clone(), site.clone())),
            V::File(path) => Some((self.read(path)?, path.display().to_string())),
            _ => None,
        }
    }
    pub(in crate::ingest::app) fn submit(&mut self, url: &str, body: &V, site: &str) {
        let Some(prefix) = url.trim_end_matches('/').strip_suffix("/executeQueries") else {
            return;
        };
        let Some((base, target)) = prefix.rsplit_once("/datasets/") else {
            return;
        };
        if !base.starts_with("https://api.powerbi.com/") {
            return;
        }
        let target = if target.is_empty()
            || target.contains(['\u{fffc}', '/', '{', '}'])
            || target == "00000000-0000-0000-0000-000000000000"
        {
            self.unresolved.insert(site.into());
            String::new()
        } else if is_guid(target) {
            target.to_ascii_lowercase()
        } else {
            target.to_owned()
        };
        let body = if let V::Serialized(v) = body {
            v.as_ref()
        } else {
            body
        };
        match body.member("queries") {
            V::Seq(queries) if !queries.is_empty() => {
                for query in queries {
                    self.requests
                        .push((target.clone(), query.member("query"), site.into()));
                }
            }
            _ => self.requests.push((target, V::Unknown, site.into())),
        }
    }

    pub(in crate::ingest::app) fn load_json(&self, out: &mut Snapshot, path: &Path) -> V {
        // A deployment template may supply names for unfilled dataset IDs.
        // Never use a template ID as evidence of a deployed model.
        let mut example = false;
        let text = self.read(path).or_else(|| {
            example = true;
            self.read(&Self::example_path(path)?)
        });
        let Some(json) = text.and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        else {
            return V::Unknown;
        };
        let site = path.display().to_string();
        Self::json(out, &json, &site, example, 0, &mut 16384)
    }
    fn json(
        out: &mut Snapshot,
        json: &serde_json::Value,
        site: &str,
        example: bool,
        depth: usize,
        fuel: &mut usize,
    ) -> V {
        if depth > 16 || *fuel == 0 {
            return V::Unknown;
        }
        *fuel -= 1;
        match json {
            serde_json::Value::Object(obj) => {
                let mut fields = Env::new();
                for (k, v) in obj.iter().take(256) {
                    let mut value = Self::json(out, v, site, example, depth + 1, fuel);
                    if let Some(prefix) = k.strip_suffix("Id").or_else(|| k.strip_suffix("_id")) {
                        let name_key = if k.ends_with("_id") {
                            format!("{prefix}_name")
                        } else {
                            format!("{prefix}Name")
                        };
                        let name = obj
                            .get(&name_key)
                            .and_then(|v| v.as_str())
                            .filter(|n| !n.is_empty());
                        let id = v.as_str().unwrap_or("");
                        if let Some(name) = name {
                            if !example && is_guid(id) {
                                out.models
                                    .entry(id.to_ascii_lowercase())
                                    .or_default()
                                    .insert(name.into());
                            } else {
                                value = V::Text(name.into(), site.into());
                            }
                        } else if example {
                            value = V::Unknown;
                        }
                    }
                    fields.insert(k.clone(), value);
                }
                V::Map(fields)
            }
            serde_json::Value::Array(a) if a.len() <= 256 => V::Seq(
                a.iter()
                    .map(|v| Self::json(out, v, site, example, depth + 1, fuel))
                    .collect(),
            ),
            serde_json::Value::String(s) => V::Text(s.clone(), site.into()),
            _ => V::Unknown,
        }
    }
}
pub(in crate::ingest::app) fn fits_budget(v: &V, remaining: &mut usize) -> bool {
    if *remaining == 0 {
        return false;
    }
    *remaining -= 1;
    match v {
        V::Map(m) | V::Instance(_, _, m) => m.values().all(|v| fits_budget(v, remaining)),
        V::Seq(v) => v.iter().all(|v| fits_budget(v, remaining)),
        V::Serialized(v) | V::Request(_, v) => fits_budget(v, remaining),
        _ => true,
    }
}

pub(in crate::ingest::app) fn map_insert(map: &mut V, key: V, value: V) {
    match (key, &mut *map) {
        (V::Text(key, _), V::Map(m)) => {
            m.insert(key, value);
        }
        (V::Symbol(key), V::Map(m)) if m.is_empty() => *map = V::Keyed(BTreeSet::from([key])),
        (V::Symbol(key), V::Keyed(keys)) => {
            keys.insert(key);
        }
        _ => *map = V::Unknown,
    }
}

fn keyed_fields(v: &V, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, BTreeSet<String>)>) {
    match v {
        V::Keyed(keys) => out.push((path.clone(), keys.clone())),
        V::Map(m) => {
            for (k, v) in m {
                path.push(k.clone());
                keyed_fields(v, path, out);
                path.pop();
            }
        }
        _ => {}
    }
}
// A hole in a quoted DAX value does not change object identity. A hole
// elsewhere (for example a generated table name) needs a coverage notice.
pub(in crate::ingest::app) fn scalar_interpolations(text: &str) -> bool {
    !text.contains('\u{fffc}')
        || tokenize(text).iter().all(|t| {
            !t.text.contains('\u{fffc}')
                || matches!(
                    t.kind,
                    TokenKind::String | TokenKind::Comment | TokenKind::DateTime
                )
        })
}
pub(in crate::ingest::app) fn is_dax(text: &str) -> bool {
    tokenize(text)
        .iter()
        .find(|t| t.kind != TokenKind::Comment)
        .is_some_and(|t| {
            t.kind == TokenKind::Identifier
                && (t.text.eq_ignore_ascii_case("evaluate")
                    || t.text.eq_ignore_ascii_case("define"))
        })
}
