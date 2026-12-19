//! Independent, explicitly scoped inventory. A display-name coincidence is
//! never sufficient to promote a report or semantic model to a consumer.
use std::collections::BTreeSet;

use ripbi_service::{
    Service,
    api::{Workspace, is_guid},
    downstream::Downstream,
};

use super::{Key, Plan, Status};
use crate::fetch::{FetchRequest, find_workspace};

impl Plan {
    pub(super) fn inventory(
        &mut self,
        request: &FetchRequest,
        service: &Service,
        found: &mut Downstream,
    ) {
        let mut scopes = vec![Workspace {
            id: found.model.workspace_id.clone(),
            display_name: found.model.workspace_name.clone(),
            ..Workspace::default()
        }];
        for wanted in &request.inventory_workspaces {
            if is_guid(wanted) {
                scopes.push(Workspace {
                    id: wanted.clone(),
                    ..Workspace::default()
                });
            } else {
                match find_workspace(service, wanted) {
                    Ok(ws) => scopes.push(ws),
                    Err(_) => self.gap(
                        wanted,
                        "Workspace",
                        "Workspace is inaccessible or ambiguous. Check access and specify its ID.",
                    ),
                }
            }
        }
        let mut seen = BTreeSet::new();
        let mut datasets = Vec::new();
        for ws in scopes {
            if !seen.insert(ws.id.to_lowercase()) {
                continue;
            }
            self.coverage.workspaces.push(ws.id.clone());
            let name = self
                .workspaces
                .entry(ws.id.to_ascii_lowercase())
                .or_default();
            if !ws.display_name.is_empty() {
                *name = ws.display_name;
            }
            let items = match service.items(&ws.id) {
                Ok(items) => items,
                Err(_) => {
                    self.gap(
                        &ws.id,
                        "Workspace",
                        "Could not list items. Check workspace access and Workspace.Read.All.",
                    );
                    continue;
                }
            };
            for item in items {
                if !item.workspace_id.is_empty() && !item.workspace_id.eq_ignore_ascii_case(&ws.id)
                {
                    self.gap(
                        &ws.id,
                        "Workspace",
                        "Item listing returned a different workspace ID.",
                    );
                    continue;
                }
                if found.app_copies.iter().any(|r| {
                    r.workspace_id.eq_ignore_ascii_case(&ws.id)
                        && r.id.eq_ignore_ascii_case(&item.id)
                }) {
                    continue;
                }
                if item.is_semantic_model()
                    || item.is_report()
                    || ["Notebook", "UserDataFunction", "Dashboard"]
                        .iter()
                        .any(|kind| item.kind.eq_ignore_ascii_case(kind))
                {
                    self.register(&ws.id, &item.id, &item.display_name, &item.kind, true);
                }
            }
            match service.group_reports(&ws.id) {
                Ok(reports) => {
                    for report in reports {
                        if report.original_report_object_id.is_some()
                            || found.app_copies.iter().any(|r| {
                                r.workspace_id.eq_ignore_ascii_case(&ws.id)
                                    && r.id.eq_ignore_ascii_case(&report.id)
                            })
                        {
                            continue;
                        }
                        if let Some(key) =
                            self.register(&ws.id, &report.id, &report.name, "Report", true)
                        {
                            datasets.push((key, report.dataset_id));
                        }
                    }
                }
                Err(_) => self.gap(
                    &ws.id,
                    "Report inventory",
                    "Could not verify report bindings. Check Report.Read.All.",
                ),
            }
            match service.dashboards(&ws.id) {
                Ok(items) => {
                    for item in items {
                        self.register(&ws.id, &item.id, &item.display_name, "Dashboard", true);
                    }
                }
                Err(_) => self.gap(
                    &ws.id,
                    "Dashboard inventory",
                    "Could not list dashboards. Check Dashboard.Read.All.",
                ),
            }
        }

        // All workspace IDs are known before following cross-workspace links.
        let mut verified = BTreeSet::new();
        for (key, dataset) in datasets {
            let parent = dataset
                .as_deref()
                .and_then(|id| self.by_id(id))
                .filter(|k| self.candidates.get(k).is_some_and(|c| c.model));
            if let Some(c) = self.candidates.get_mut(&key) {
                if let Some(parent) = parent {
                    verified.insert(key.clone());
                    if c.lineage && !c.parents.is_empty() && !c.parents.contains(&parent) {
                        c.item.gap(
                            Status::Unresolved,
                            "Report listing disagrees with lineage. Check the current binding.",
                        );
                        c.direct = false;
                    }
                    c.parents.clear();
                    c.parents.insert(parent);
                } else if dataset.as_deref().is_some_and(|s| !s.is_empty()) {
                    if !c.lineage {
                        c.excluded = true;
                    } else {
                        c.direct = false;
                        c.parents.clear();
                        c.item.gap(
                            Status::Unresolved,
                            "Report binding names a different or ambiguous model.",
                        );
                    }
                } else if !c.lineage {
                    c.item
                        .gap(Status::Unresolved, "Report listing has no dataset ID.");
                }
            }
        }
        for (key, c) in &mut self.candidates {
            if c.inventory
                && !c.lineage
                && c.kind("Report")
                && !c.excluded
                && !verified.contains(key)
                && c.item.reason.is_none()
            {
                c.item.gap(
                    Status::Unresolved,
                    "No report binding was available to verify this inventory item.",
                );
            }
        }
        found.reports.retain(|report| {
            self.candidates
                .get(&Key::new(&report.workspace_id, &report.id))
                .is_none_or(|c| c.direct)
        });

        let models: Vec<_> = self
            .candidates
            .iter()
            .filter(|(k, c)| c.model && c.inventory && **k != self.root)
            .map(|(k, _)| k.clone())
            .collect();
        for key in models {
            let mut parents = BTreeSet::new();
            let mut uncertain = false;
            match service.data_sources(&key.workspace, &key.id) {
                Ok(sources) => {
                    for source in sources {
                        if !source
                            .datasource_type
                            .eq_ignore_ascii_case("AnalysisServices")
                        {
                            continue;
                        }
                        let Some(details) = source.connection_details else {
                            uncertain = true;
                            continue;
                        };
                        let Some(catalog) = details.database else {
                            uncertain = true;
                            continue;
                        };
                        if let Some(parent) =
                            self.by_id(&catalog).filter(|p| self.candidates[p].model)
                        {
                            parents.insert(parent);
                            continue;
                        }
                        let Some(server) = details
                            .server
                            .filter(|s| s.to_ascii_lowercase().starts_with("powerbi://"))
                        else {
                            continue;
                        };
                        let workspace = server
                            .trim_end_matches('/')
                            .rsplit('/')
                            .next()
                            .unwrap_or_default()
                            .replace("%20", " ");
                        let matches: Vec<_> =
                            self.candidates
                                .iter()
                                .filter(|(k, c)| {
                                    c.model
                                        && c.item.name.eq_ignore_ascii_case(&catalog)
                                        && (k.workspace.eq_ignore_ascii_case(&workspace)
                                            || self.workspaces.get(&k.workspace).is_some_and(
                                                |ws| ws.eq_ignore_ascii_case(&workspace),
                                            ))
                                })
                                .map(|(k, _)| k.clone())
                                .collect();
                        if let [parent] = matches.as_slice() {
                            parents.insert(parent.clone());
                        } else if matches.len() > 1 || workspace.is_empty() {
                            uncertain = true;
                        }
                    }
                }
                Err(_) => {
                    if let Some(c) = self.candidates.get_mut(&key) {
                        c.item.gap(
                            Status::Inaccessible,
                            "Could not inspect dataset sources. Check Dataset.Read.All and model access.",
                        );
                    }
                }
            }
            if let Some(c) = self.candidates.get_mut(&key) {
                c.parents.extend(parents);
                if uncertain {
                    c.item.gap(
                        Status::Unresolved,
                        "Ambiguous or incomplete Analysis Services connection.",
                    );
                }
            }
        }
    }
}
