//! Inspect definitions in isolated temporary folders, normalize using the
//! ordinary readers, and keep only typed evidence for the offline scan.
mod code;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ripbi_core::{
    DependencyGraph, ReportModel, TabularDatabase,
    consumer::{self, Field},
    ingest,
};
use ripbi_service::{Service, api::Definition, service::FetchOptions};

use super::{Analysis, Artifact, Candidate, Key, Plan, Status};
use crate::error::ScanError;
use crate::fetch::{Downloads, Observer, layout, service_error};

struct Model {
    db: TabularDatabase,
    graph: DependencyGraph,
}

fn model(definition: &Definition) -> Result<(Model, bool), ScanError> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("Source.SemanticModel");
    layout::write_parts(&dir, definition, None)?;
    let input =
        ingest::semantic_model(&dir).map_err(|_| ScanError::new("Unreadable TMDL definition"))?;
    let graph = DependencyGraph::build(&input.value, &[]);
    let gap = !input.skips.is_empty() || !graph.broken_artifacts().is_empty();
    Ok((
        Model {
            db: input.value,
            graph,
        },
        gap,
    ))
}

fn report(definition: &Definition) -> Result<(ReportModel, bool), ScanError> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("Consumer.Report");
    layout::write_parts(&dir, definition, Some("StaticResources/"))?;
    let input = ingest::report(&dir).map_err(|_| ScanError::new("Unreadable report definition"))?;
    Ok((input.value, !input.skips.is_empty()))
}

fn binding_id(report: &ReportModel) -> Option<&str> {
    let ripbi_core::DatasetReference::ByConnection { connection_string } = &report.dataset else {
        return None;
    };
    connection_string
        .split(';')
        .filter_map(|s| s.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("semanticmodelid"))
        .map(|(_, v)| v.trim().trim_matches('"'))
        .filter(|v| !v.is_empty())
}

impl Plan {
    pub(in crate::fetch) fn inspect(
        mut self,
        service: &Service,
        downloads: &mut Downloads,
        observer: &mut dyn Observer,
    ) -> Result<Analysis, ScanError> {
        let (root, partial) = model(&downloads.model)?;
        if partial {
            let mut item = self.candidates[&self.root].item.clone();
            item.gap(
                Status::Unresolved,
                "Model parsing or expression coverage is incomplete. Check the scan notices.",
            );
            self.coverage.artifacts.push(item);
        }
        let mut models = BTreeMap::from([(self.root.clone(), root)]);
        let (keys, requests): (Vec<_>, Vec<_>) = self
            .candidates
            .iter()
            .filter(|(k, c)| **k != self.root && (c.code() || !c.item.paths.is_empty()))
            .filter_map(|(k, c)| c.definition().map(|r| (k.clone(), r)))
            .unzip();
        let results =
            service.fetch_definitions(&requests, FetchOptions::default(), &mut |done, total| {
                observer.exporting(done, total)
            });
        service.check_cancelled().map_err(service_error)?;
        let mut exports = BTreeMap::new();
        for (key, result) in keys.into_iter().zip(results) {
            let Some(candidate) = self.candidates.get_mut(&key) else {
                continue;
            };
            match result {
                Ok(definition) if candidate.model => match model(&definition) {
                    Ok((parsed, partial)) => {
                        models.insert(key, parsed);
                        if partial {
                            candidate.item.gap(Status::Unresolved, "Some TMDL objects or expressions were unreadable.");
                        }
                    }
                    Err(_) => candidate.item.gap(
                        Status::Unsupported,
                        "Could not parse the semantic model definition as TMDL.",
                    ),
                },
                Ok(definition) => { exports.insert(key,definition); }
                Err(_) => candidate.item.gap(
                    Status::Inaccessible,
                    "Could not export the definition. Check the workspace role and item permissions.",
                ),
            }
        }
        let catalog = Catalog {
            plan: &self,
            models: &models,
        };
        let mut rows = Vec::new();
        for (key, c) in &self.candidates {
            if key == &self.root || c.excluded {
                continue;
            }
            service.check_cancelled().map_err(service_error)?;
            let mut row = c.item.clone();
            if row.reason.is_none() {
                row.status = Status::Analyzed;
            }
            if c.direct {
                if let Some(Ok(definition)) = downloads
                    .reports
                    .get(&(row.workspace_id.clone(), row.item_id.clone()))
                {
                    if c.kind("Report") {
                        match report(definition) {
                            Ok((report, _))
                                if binding_id(&report)
                                    .is_some_and(|id| !id.eq_ignore_ascii_case(&self.root.id)) =>
                            {
                                let detail = "The exported report names a different model. Refresh the workspace listing and verify its current binding.";
                                row.gap(Status::Unresolved, detail);
                                downloads.reports.insert(
                                    (row.workspace_id.clone(), row.item_id.clone()),
                                    Err(ripbi_service::Error::Response {
                                        endpoint: "Report binding".into(),
                                        detail: detail.into(),
                                    }),
                                );
                            }
                            Ok((_, false)) => {}
                            _ => row.gap(
                                Status::Unresolved,
                                "Direct report parsing was incomplete. Check the scan notices.",
                            ),
                        }
                    }
                } else {
                    row.gap(
                        Status::Inaccessible,
                        "Direct consumer download failed. Check access.",
                    );
                }
            } else if c.model {
                if let Some(model) = models.get(key) {
                    let ids = consumer::authored_inputs(&model.db, &model.graph);
                    catalog.trace(key, ids, false, &mut row);
                }
            } else if c.kind("Report") {
                if let Some(definition) = exports.get(key) {
                    catalog.inspect_report(c, definition, &mut row);
                }
            } else if c.code() {
                if let Some(definition) = exports.get(key)
                    && !catalog.inspect_code(key, c, definition, &mut row)
                {
                    continue;
                }
            } else if c.kind("Dashboard") {
                if !catalog.dashboard(service, key, c, &mut row) {
                    continue;
                }
            } else {
                row.gap(
                    Status::Unsupported,
                    "No field-level reader for this downstream item type.",
                );
            }
            if row.fields.iter().any(|f| f.possible) && row.status == Status::Analyzed {
                row.gap(
                    Status::Unresolved,
                    "Several upstream matches are possible. Check model and field identities.",
                );
            }
            rows.push(row);
        }
        self.coverage.artifacts.extend(rows);
        self.coverage.finish();
        Ok(self.coverage)
    }
}

struct Catalog<'a> {
    plan: &'a Plan,
    models: &'a BTreeMap<Key, Model>,
}

impl Catalog<'_> {
    /// Follow only fields actually referenced in a report or DAX expression.
    /// Key visits by model *and* object so aliases and cyclic chains terminate.
    fn trace(
        &self,
        start: &Key,
        ids: impl IntoIterator<Item = ripbi_core::ObjectId>,
        possible: bool,
        row: &mut Artifact,
    ) {
        let mut pending: VecDeque<_> = ids
            .into_iter()
            .map(|id| (start.clone(), id, possible))
            .collect();
        let mut visited = BTreeSet::new();
        while let Some((key, id, possible)) = pending.pop_front() {
            if !visited.insert((key.clone(), id.clone(), possible)) {
                continue;
            }
            if key == self.plan.root {
                if let Some(field) =
                    Field::from_id(&id, possible, format!("{} · {}", row.kind, row.item_id))
                {
                    row.fields.push(field);
                }
                continue;
            }
            let Some(model) = self.models.get(&key) else {
                row.gap(
                    Status::Unresolved,
                    "An intermediate semantic model was unavailable.",
                );
                continue;
            };
            for (input, site) in model.graph.producers_of(&id) {
                if matches!(site, ripbi_core::Provenance::Dax { .. }) {
                    pending.push_back((key.clone(), input, possible));
                }
            }
            let mut matches = BTreeSet::new();
            for parent in &self.plan.candidates[&key].parents {
                if let Some(upstream) = self.models.get(parent) {
                    matches.extend(
                        consumer::upstream(&model.db, &upstream.db, &id)
                            .into_iter()
                            .map(|target| (parent.clone(), target)),
                    );
                }
            }
            if matches.is_empty() && consumer::imported(&model.db, &id) {
                row.gap(
                    Status::Unresolved,
                    format!("No upstream identity for {id}. Check the source tag and connection."),
                );
            }
            let ambiguous = matches.len() > 1;
            pending.extend(
                matches
                    .into_iter()
                    .map(|(key, id)| (key, id, possible || ambiguous)),
            );
        }
    }

    fn inspect_report(&self, c: &Candidate, definition: &Definition, row: &mut Artifact) {
        let Ok((report, partial)) = report(definition) else {
            row.gap(
                Status::Unsupported,
                "Could not parse the report definition.",
            );
            return;
        };
        let expected = binding_id(&report);
        let parents: Vec<_> = c
            .parents
            .iter()
            .filter(|k| {
                self.models.contains_key(*k)
                    && expected.is_none_or(|id| k.id.eq_ignore_ascii_case(id))
            })
            .collect();
        if parents.is_empty() {
            row.gap(
                Status::Unresolved,
                "The report binding is missing, conflicting or inaccessible.",
            );
            return;
        }
        for parent in &parents {
            let graph = DependencyGraph::build(&self.models[*parent].db, &[&report]);
            if partial
                || !graph.broken_bindings().is_empty()
                || !graph.broken_artifacts().is_empty()
            {
                row.gap(
                    Status::Unresolved,
                    "The downstream report contains unresolved bindings or unsupported metadata.",
                );
            }
            let fields = graph.roots().iter().flat_map(|(id, _)| {
                let mut ids = vec![id.clone()];
                if matches!(id, ripbi_core::ObjectId::ReportMeasure { .. }) {
                    ids.extend(graph.dependencies_of(id, None).nodes);
                }
                ids
            });
            self.trace(parent, fields, parents.len() > 1, row);
        }
    }

    fn dashboard(&self, service: &Service, key: &Key, c: &Candidate, row: &mut Artifact) -> bool {
        let Ok(tiles) = service.dashboard_tiles(&key.workspace, &key.id) else {
            row.gap(
                Status::Inaccessible,
                "Cannot list dashboard tiles. Check Dashboard.Read.All and workspace access.",
            );
            return true;
        };
        let mut links = BTreeSet::new();
        let mut incomplete = false;
        for tile in tiles {
            let report = tile
                .report_id
                .as_deref()
                .and_then(|id| self.plan.by_id(id))
                .filter(|r| self.plan.path(r).is_some());
            if let Some(report) = report {
                if let Some(mut path) = self.plan.path(&report) {
                    path.insert(0, key.label());
                    row.paths.push(path);
                }
                let visual = tile
                    .visual_id
                    .map(|v| format!(", visual {v}"))
                    .unwrap_or_default();
                links.insert(format!("tile {} → report {}{visual}", tile.id, report.id));
            } else if let Some(parent) = tile
                .dataset_id
                .as_deref()
                .and_then(|id| self.plan.by_id(id))
                .filter(|k| self.models.contains_key(k))
            {
                if let Some(mut path) = self.plan.path(&parent) {
                    path.insert(0, key.label());
                    row.paths.push(path);
                }
                incomplete = true;
            } else if tile.dataset_id.is_none() && tile.report_id.is_none() {
                incomplete = true;
            }
        }
        if incomplete || (links.is_empty() && c.lineage) {
            row.gap(
                Status::Unresolved,
                "The tile has no readable report. A model link supplies no field evidence.",
            );
        } else if links.is_empty() {
            return false;
        } else {
            row.reason = Some(format!(
                "{} · report coverage counted once. No additional field roots.",
                links.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        true
    }
}
