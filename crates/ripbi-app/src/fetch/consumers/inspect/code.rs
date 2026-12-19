//! Treat notebook cells and user data functions as inert source text.
use ripbi_core::{
    CodeLiteral, DependencyGraph, ReportModel,
    consumer::python::{self, Query},
};
use ripbi_service::api::Definition;

use super::{Artifact, Candidate, Catalog, Key, Status};

fn cells(text: &str) -> Option<Vec<String>> {
    let doc: serde_json::Value = serde_json::from_str(text).ok()?;
    doc["cells"]
        .as_array()?
        .iter()
        .filter(|c| c["cell_type"] == "code")
        .map(|cell| {
            let source = &cell["source"];
            if let Some(text) = source.as_str() {
                return Some(text.to_owned());
            }
            source
                .as_array()?
                .iter()
                .map(serde_json::Value::as_str)
                .collect::<Option<String>>()
        })
        .collect()
}

fn extract(definition: &Definition) -> (Vec<Query>, bool, bool) {
    let mut queries = Vec::new();
    let mut partial = false;
    let mut supported = false;
    for part in &definition.parts {
        let path = part.path.to_lowercase();
        if ![".py", ".ipynb", ".dax"].iter().any(|s| path.ends_with(s)) {
            continue;
        }
        supported = true;
        let Some(text) = part.decode().ok().and_then(|b| String::from_utf8(b).ok()) else {
            partial = true;
            continue;
        };
        let snippets = if path.ends_with(".ipynb") {
            let Some(snippets) = cells(&text) else {
                partial = true;
                continue;
            };
            snippets
        } else {
            vec![text]
        };
        let mut python = String::new();
        for snippet in snippets {
            let text = snippet.trim_start();
            if path.ends_with(".dax") || text.starts_with("%%dax") {
                let (header, dax) = if text.starts_with("%%dax") {
                    text.split_once('\n').unwrap_or((text, ""))
                } else {
                    ("", text)
                };
                let parts: Vec<_> = header.split_whitespace().collect();
                let model = parts
                    .windows(2)
                    .find(|p| matches!(p[0], "--dataset" | "--model" | "-d"))
                    .map(|p| p[1].trim_matches(['\'', '"']).to_owned());
                queries.push(Query {
                    model,
                    dax: Some(dax.into()),
                    line: 1,
                    ..Query::default()
                });
            } else if text.starts_with("%%") && !text.starts_with("%%pyspark") {
                partial = true;
            } else {
                python.push_str(snippet.strip_prefix("%%pyspark\n").unwrap_or(&snippet));
                python.push('\n');
            }
        }
        let (found, errors) = python::queries(&python);
        partial |= errors;
        queries.extend(found);
    }
    (queries, partial, supported)
}

impl Catalog<'_> {
    /// An exact GUID identifies a model. Name-based matches also need a
    /// workspace or a known dependency. Preserve uncertainty on dynamic calls.
    fn destinations(&self, key: &Key, c: &Candidate, query: &Query) -> Vec<Key> {
        self.models
            .keys()
            .filter(|target| {
                let item = &self.plan.candidates[*target].item;
                let workspace_matches = |ws: &str| {
                    target.workspace.eq_ignore_ascii_case(ws)
                        || self
                            .plan
                            .workspaces
                            .get(&target.workspace)
                            .is_some_and(|name| name.eq_ignore_ascii_case(ws))
                };
                if query
                    .workspace
                    .as_deref()
                    .is_some_and(|w| !workspace_matches(w))
                {
                    return false;
                }
                match &query.model {
                    Some(id) if target.id.eq_ignore_ascii_case(id) => true,
                    Some(name) => {
                        item.name.eq_ignore_ascii_case(name)
                            && (query.workspace.is_some()
                                || c.parents.contains(*target)
                                || target.workspace == key.workspace)
                    }
                    None => {
                        c.parents.contains(*target)
                            || (c.parents.is_empty() && **target == self.plan.root)
                    }
                }
            })
            .cloned()
            .collect()
    }

    pub(super) fn inspect_code(
        &self,
        key: &Key,
        c: &Candidate,
        definition: &Definition,
        row: &mut Artifact,
    ) -> bool {
        let (calls, partial, supported) = extract(definition);
        if !supported {
            row.gap(
                Status::Unsupported,
                "No supported Python, ipynb or DAX definition part. Inspect the item manually.",
            );
            return true;
        }
        if partial {
            row.gap(
                Status::Unresolved,
                "One or more cells or definitions could not be parsed.",
            );
        }
        if calls.is_empty()
            && c.kind("UserDataFunction")
            && c.item.name.to_lowercase().ends_with("_connector")
        {
            if !c.lineage {
                return false;
            }
            let mut apps = self.plan.candidates.iter().filter(|(id, app)| {
                id.workspace == key.workspace
                    && app.direct
                    && app.kind("AppBackend")
                    && format!("{}_connector", app.item.name.replace([' ', '-'], "_"))
                        .eq_ignore_ascii_case(&c.item.name)
            });
            if let Some((id, _)) = apps.next()
                && apps.next().is_none()
            {
                if row.reason.is_none() {
                    row.reason = Some(format!(
                        "Generated connector for application {}. See its separate binding check.",
                        id.id
                    ));
                }
            } else {
                row.gap(Status::Unresolved,"Generated connector has no unique app. Check the workspace and application definition.");
            }
            return true;
        }
        if calls.is_empty() && c.lineage {
            row.gap(
                Status::Unresolved,
                "Model connection found without a recoverable query.",
            );
        }
        let mut related = c.lineage || partial;
        for call in calls {
            let destinations = self.destinations(key, c, &call);
            if destinations.is_empty() {
                if c.lineage || call.model.is_none() {
                    row.gap(
                        Status::Unresolved,
                        "Could not verify the query destination.",
                    );
                    related = true;
                }
                continue;
            }
            related = true;
            let possible = call.dynamic
                || destinations.len() != 1
                || (call.model.is_none() && c.parents.len() != 1);
            if possible {
                row.gap(
                    Status::Unresolved,
                    format!("Dynamic or ambiguous query at line {}. Verify the destination and expression.",call.line),
                );
            }
            let Some(dax) = call.dax.filter(|s| !s.trim().is_empty()) else {
                row.gap(
                    Status::Unresolved,
                    "A semantic model call has a dynamic query.",
                );
                continue;
            };
            for target in destinations {
                if let Some(mut path) = self.plan.path(&target) {
                    path.insert(0, key.label());
                    row.paths.push(path);
                }
                let report = ReportModel {
                    name: Some(row.name.clone()),
                    code: vec![CodeLiteral {
                        inferred: false,
                        schema_table: false,
                        uncertain: possible,
                        connector: Some(target.id.clone()),
                        file: row.kind.clone(),
                        line: call.line,
                        text: dax.clone(),
                        whole: false,
                    }],
                    ..ReportModel::default()
                };
                let graph = DependencyGraph::build(&self.models[&target].db, &[&report]);
                if graph.roots().is_empty() || !graph.broken_bindings().is_empty() {
                    row.gap(
                        Status::Unresolved,
                        format!(
                            "Query at line {} could not be resolved completely.",
                            call.line
                        ),
                    );
                }
                self.trace(
                    &target,
                    graph.roots().iter().map(|(id, _)| id.clone()),
                    possible,
                    row,
                );
            }
        }
        related
    }
}
