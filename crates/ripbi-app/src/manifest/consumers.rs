//! Auditable expanded fetch coverage shared by offline scans and front ends.
use std::path::Path;

use ripbi_core::{ReportModel, consumer::Field};
use serde::{Deserialize, Serialize};

use super::{MANIFEST_PATH, Manifest};
use crate::output::SkipNoticeOut;

/// Outcome of inspecting a workspace item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Definition or verified link was inspected.
    Analyzed,
    /// The available definition type is not supported.
    Unsupported,
    /// The workspace or definition could not be read.
    Inaccessible,
    /// The destination, field, or expression was ambiguous or dynamic.
    #[default]
    Unresolved,
}

impl Status {
    /// Stable human-readable and JSON label.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Analyzed => "analyzed",
            Self::Unsupported => "unsupported",
            Self::Inaccessible => "inaccessible",
            Self::Unresolved => "unresolved",
        }
    }
}

/// One item, keyed by workspace and item ID, independently of display names.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Artifact {
    /// Workspace GUID, when known.
    pub workspace_id: String,
    /// Item GUID, absent for a workspace-level gap.
    pub item_id: String,
    /// User-facing item name.
    pub name: String,
    /// Fabric item type or the listing that failed.
    pub kind: String,
    /// Lineage, scoped inventory, or both.
    pub discovery: String,
    /// Whether this artifact was analyzed.
    pub status: Status,
    /// A coverage limitation, or the link evidence for a dashboard.
    pub reason: Option<String>,
    /// Item IDs from the consumer back to the root, qualified by workspace.
    pub paths: Vec<Vec<String>>,
    /// Only typed references, never raw DAX, notebook cells or credentials.
    pub fields: Vec<Field>,
}

impl Artifact {
    pub(crate) fn gap(&mut self, status: Status, reason: impl Into<String>) {
        self.status = status;
        self.reason = Some(reason.into());
    }
}

/// Completeness of the expanded analysis, independent of report downloads.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Analysis {
    /// All explicitly inventoried workspace IDs.
    pub workspaces: Vec<String>,
    /// No listed item has a known analysis gap.
    pub complete: bool,
    /// Analyzed items and gaps, in stable order.
    pub artifacts: Vec<Artifact>,
}

impl Analysis {
    /// Select only a matching fetched model. A neighboring project is unrelated.
    pub(crate) fn for_model(path: &Path) -> Option<Self> {
        let manifest = Manifest::load(path.parent()?)?;
        if !manifest
            .model
            .path
            .eq_ignore_ascii_case(path.file_name()?.to_str()?)
        {
            return None;
        }
        manifest.analysis
    }

    pub(crate) fn finish(&mut self) {
        self.artifacts.sort_by(|a, b| {
            (&a.workspace_id, &a.item_id, &a.kind).cmp(&(&b.workspace_id, &b.item_id, &b.kind))
        });
        for row in &mut self.artifacts {
            row.fields.sort();
            row.fields.dedup();
            row.paths.sort();
            row.paths.dedup();
        }
        self.complete = self.artifacts.iter().all(|a| a.status == Status::Analyzed);
    }

    pub(crate) fn reports(&self) -> Vec<ReportModel> {
        self.artifacts
            .iter()
            .filter(|a| !a.fields.is_empty())
            .map(|a| ReportModel {
                name: Some(format!(
                    "{} · {} ({}/{})",
                    a.kind, a.name, a.workspace_id, a.item_id
                )),
                external_fields: a.fields.clone(),
                ..ReportModel::default()
            })
            .collect()
    }

    pub(crate) fn notices(&self) -> impl Iterator<Item = SkipNoticeOut> + '_ {
        self.artifacts
            .iter()
            .filter(|a| a.status != Status::Analyzed)
            .map(|a| SkipNoticeOut {
                path: MANIFEST_PATH.into(),
                location: Some(format!("{}/{}", a.workspace_id, a.item_id)),
                kind: "incomplete_consumer_analysis",
                detail: format!(
                    "{} '{}' ({} via {}): {}",
                    a.kind,
                    a.name,
                    a.status.label(),
                    a.discovery,
                    a.reason
                        .as_deref()
                        .unwrap_or("Check the definition and workspace access")
                ),
            })
    }
}
