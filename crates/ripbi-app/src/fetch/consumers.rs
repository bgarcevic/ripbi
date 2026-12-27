//! Optional downstream expansion. Item identity is always workspace + item,
//! even for a pair of reports sharing both a name and a dataset.
mod inspect;
mod inventory;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ripbi_service::Service;
use ripbi_service::api::Item;
use ripbi_service::downstream::{Access, Downstream, ReportRef};
use ripbi_service::service::{DefinitionKind, DefinitionRequest};

use super::FetchRequest;
use crate::manifest::{Analysis, Artifact, Status};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    workspace: String,
    id: String,
}

impl Key {
    fn new(workspace: &str, id: &str) -> Self {
        Self {
            workspace: workspace.to_ascii_lowercase(),
            id: id.to_ascii_lowercase(),
        }
    }
    fn label(&self) -> String {
        format!("{}/{}", self.workspace, self.id)
    }
}

#[derive(Default)]
struct Candidate {
    item: Artifact,
    parents: BTreeSet<Key>,
    direct: bool,
    model: bool,
    lineage: bool,
    inventory: bool,
    excluded: bool,
}

impl Candidate {
    fn kind(&self, kind: &str) -> bool {
        self.item.kind.eq_ignore_ascii_case(kind)
    }
    fn code(&self) -> bool {
        self.kind("Notebook") || self.kind("UserDataFunction")
    }
    fn definition(&self) -> Option<DefinitionRequest> {
        if self.direct || self.excluded {
            return None;
        }
        let kind = if self.model {
            DefinitionKind::SemanticModel
        } else if self.kind("Report") {
            DefinitionKind::Report
        } else if self.kind("Notebook") {
            DefinitionKind::Notebook
        } else if self.kind("UserDataFunction") {
            DefinitionKind::UserDataFunction
        } else {
            return None;
        };
        Some(DefinitionRequest {
            kind,
            workspace_id: self.item.workspace_id.clone(),
            item_id: self.item.item_id.clone(),
            format: self.model.then(|| "TMDL".into()),
        })
    }
}

/// One forecast, including independently listed consumers and inventory gaps.
pub(super) struct Plan {
    root: Key,
    candidates: BTreeMap<Key, Candidate>,
    workspaces: BTreeMap<String, String>,
    coverage: Analysis,
}

impl Plan {
    fn register(
        &mut self,
        workspace: &str,
        id: &str,
        name: &str,
        kind: &str,
        inventory: bool,
    ) -> Option<Key> {
        if workspace.is_empty()
            || id.is_empty()
            || [workspace, id]
                .iter()
                .any(|s| s.contains(['/', '\\', '?', '#']) || *s == ".." || *s == ".")
        {
            self.gap(
                workspace,
                "Item metadata",
                "Missing or invalid workspace or item ID",
            );
            return None;
        }
        let key = Key::new(workspace, id);
        let c = self.candidates.entry(key.clone()).or_default();
        c.lineage |= !inventory;
        c.inventory |= inventory;
        // Keep the spelling used by the download queue even when a second
        // endpoint returns the same GUID with different casing.
        if c.item.item_id.is_empty() {
            c.item.workspace_id = workspace.to_owned();
            c.item.item_id = id.to_owned();
        }
        if !name.is_empty() {
            c.item.name = name.to_owned();
        }
        if !kind.is_empty() {
            c.item.kind = kind.to_owned();
        }
        c.model |= Item {
            kind: kind.into(),
            ..Item::default()
        }
        .is_semantic_model();
        c.item.discovery = match (c.lineage, c.inventory) {
            (true, true) => "both",
            (false, _) => "inventory",
            _ => "lineage",
        }
        .into();
        Some(key)
    }

    fn gap(&mut self, workspace: &str, kind: &str, reason: &str) {
        self.coverage.artifacts.push(Artifact {
            name: workspace.to_owned(),
            workspace_id: workspace.to_owned(),
            kind: kind.into(),
            discovery: "inventory".into(),
            status: Status::Inaccessible,
            reason: Some(reason.into()),
            ..Artifact::default()
        });
    }

    fn by_id(&self, id: &str) -> Option<Key> {
        let mut matches = self
            .candidates
            .keys()
            .filter(|k| k.id.eq_ignore_ascii_case(id));
        let key = matches.next()?.clone();
        matches.next().is_none().then_some(key)
    }

    // One shortest evidence path per first hop. Cycles cannot multiply work.
    fn paths(&self, start: &Key) -> Vec<Vec<String>> {
        let Some(c) = self.candidates.get(start) else {
            return Vec::new();
        };
        c.parents
            .iter()
            .filter_map(|parent| {
                let mut path = self.path_avoiding(parent, BTreeSet::from([start]))?;
                path.insert(0, start.label());
                Some(path)
            })
            .collect()
    }
    fn path(&self, start: &Key) -> Option<Vec<String>> {
        self.path_avoiding(start, BTreeSet::new())
    }
    fn path_avoiding<'a>(
        &'a self,
        start: &'a Key,
        mut seen: BTreeSet<&'a Key>,
    ) -> Option<Vec<String>> {
        let mut todo = VecDeque::from([(start, vec![start.label()])]);
        while let Some((key, path)) = todo.pop_front() {
            if key == &self.root {
                return Some(path);
            }
            if !seen.insert(key) {
                continue;
            }
            if let Some(item) = self.candidates.get(key).filter(|c| !c.excluded) {
                for parent in &item.parents {
                    let mut next = path.clone();
                    next.push(parent.label());
                    todo.push_back((parent, next));
                }
            }
        }
        None
    }

    pub(super) fn discover(
        request: &FetchRequest,
        service: &Service,
        found: &mut Downstream,
    ) -> Option<Self> {
        if !request.include_downstream
            && !request.inventory
            && request.inventory_workspaces.is_empty()
        {
            return None;
        }
        let model = &found.model;
        let root = Key::new(&model.workspace_id, &model.id);
        let mut plan = Plan {
            root: root.clone(),
            candidates: BTreeMap::new(),
            workspaces: BTreeMap::from([(root.workspace.clone(), model.workspace_name.clone())]),
            coverage: Analysis::default(),
        };
        plan.register(
            &model.workspace_id,
            &model.id,
            &model.name,
            "SemanticModel",
            false,
        )?;
        for report in &found.reports {
            plan.workspaces.insert(
                report.workspace_id.to_ascii_lowercase(),
                report.workspace_name.clone(),
            );
            let kind = if report.data_agent {
                "DataAgent"
            } else if report.fabric_app {
                "AppBackend"
            } else if report.paginated {
                "PaginatedReport"
            } else {
                "Report"
            };
            if let Some(key) =
                plan.register(&report.workspace_id, &report.id, &report.name, kind, false)
                && let Some(entry) = plan.candidates.get_mut(&key)
            {
                entry.direct = true;
                entry.parents.insert(root.clone());
            }
        }
        for item in &found.other_items {
            plan.workspaces.insert(
                item.workspace_id.to_ascii_lowercase(),
                item.workspace_name.clone(),
            );
            plan.register(&item.workspace_id, &item.id, &item.name, &item.kind, false);
        }
        for edge in &found.relations {
            if let (Some(child), Some(parent)) = (
                plan.by_id(&edge.item_id),
                plan.by_id(&edge.dependent_on_item_id),
            ) && child != root
                && let Some(c) = plan.candidates.get_mut(&child)
            {
                c.parents.insert(parent);
            }
        }
        if request.inventory || !request.inventory_workspaces.is_empty() {
            plan.inventory(request, service, found);
        }
        let keys: Vec<_> = plan
            .candidates
            .keys()
            .filter(|k| **k != root)
            .cloned()
            .collect();
        for key in keys {
            let paths = plan.paths(&key);
            let Some(candidate) = plan.candidates.get_mut(&key) else {
                continue;
            };
            if !paths.is_empty() {
                candidate.item.paths = paths;
            } else if !candidate.code()
                && !candidate.kind("Dashboard")
                && candidate.item.reason.is_none()
            {
                if candidate.lineage {
                    candidate.item.gap(
                        Status::Unresolved,
                        "No unambiguous dependency path to the selected model.",
                    );
                } else {
                    candidate.excluded = true;
                }
            }
            if candidate.kind("Report")
                && !candidate.direct
                && candidate.parents.contains(&root)
                && !candidate.excluded
            {
                candidate.direct = true;
                found.reports.push(ReportRef {
                    id: candidate.item.item_id.clone(),
                    workspace_id: candidate.item.workspace_id.clone(),
                    workspace_name: plan
                        .workspaces
                        .get(&key.workspace)
                        .cloned()
                        .unwrap_or_default(),
                    name: candidate.item.name.clone(),
                    access: Access::Downloadable,
                    via_connector: false,
                    paginated: false,
                    fabric_app: false,
                    data_agent: false,
                });
            }
        }
        let count = plan
            .candidates
            .values()
            .filter(|c| !c.excluded && !c.direct)
            .count()
            .saturating_sub(1);
        found.notes.push(format!(
            "Expanded consumer analysis · {count} additional candidates. Workspace inventory: {}",
            if plan.coverage.workspaces.is_empty() {
                "off".into()
            } else {
                plan.coverage.workspaces.join(", ")
            }
        ));
        for artifact in &plan.coverage.artifacts {
            found.notes.push(format!(
                "{} {} · {}",
                artifact.kind,
                artifact.workspace_id,
                artifact.reason.as_deref().unwrap_or("incomplete")
            ));
        }
        for (key, c) in &plan.candidates {
            if key != &root && !c.excluded && (!c.direct || c.inventory) {
                found.notes.push(format!(
                    "{} · {} '{}' · {}",
                    c.item.discovery,
                    c.item.kind,
                    c.item.name,
                    key.label()
                ));
            }
        }
        Some(plan)
    }
}
