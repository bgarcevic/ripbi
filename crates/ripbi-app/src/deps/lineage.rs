//! Join M column provenance to the existing model → visual paths. These
//! records are display evidence and are never inserted into the graph.
use std::collections::{HashMap, HashSet};

use ripbi_core::{ObjectId, m::lineage::Trace};
use serde::Serialize;

use super::{DepsOutput, Explorer};

/// The model path from a data column to a visual binding.
#[derive(Debug, Clone, Serialize)]
pub struct VisualRoute {
    /// Model objects in data flow order.
    pub path: Vec<String>,
    /// Report name if recorded.
    pub report: Option<String>,
    /// Internal page name.
    pub page: Option<String>,
    /// Human-readable page name.
    pub page_name: Option<String>,
    /// Internal visual name.
    pub visual: String,
    /// Authored visual title when available.
    pub title: Option<String>,
    /// Binding description, including the field well or filter.
    pub site: String,
}

/// One M trace plus all observed downstream visual uses of its target.
#[derive(Debug, Clone, Serialize)]
pub struct ColumnLineage {
    /// Statically verified Power Query steps.
    #[serde(flatten)]
    pub trace: Trace,
    /// Empty for a removed column or a field with no visual consumers.
    pub visuals: Vec<VisualRoute>,
}

impl Explorer {
    /// Join traces to report paths on demand. An optional focused graph
    /// constrains model fields. Source and visual filters are exact names.
    #[must_use]
    pub fn column_lineage(
        &self,
        output: Option<&DepsOutput>,
        source: Option<&str>,
        visual: Option<&str>,
    ) -> Vec<ColumnLineage> {
        let mut selected = HashSet::new();
        let mut tables = HashSet::new();
        if let Some(DepsOutput::Focused(focus)) = output {
            for id in focus.roots.iter().chain(
                focus
                    .dependencies
                    .iter()
                    .flatten()
                    .flat_map(|s| s.nodes.iter()),
            ) {
                selected.insert(id);
            }
            for root in &focus.roots {
                if let ObjectId::Table { table } = root {
                    tables.insert(table);
                }
            }
        }
        let mut paths = HashMap::new();
        let mut result = Vec::new();
        for trace in &self.column_traces {
            if source.is_some_and(|s| trace.source_column.as_deref() != Some(s)) {
                continue;
            }
            if !selected.is_empty()
                && !trace
                    .model_column
                    .as_ref()
                    .is_some_and(|id| selected.contains(id))
                && !tables.contains(&ripbi_core::NameKey::new(&trace.table))
            {
                continue;
            }
            let mut visuals = Vec::new();
            if let Some(id) = &trace.model_column {
                let routes = paths.entry(id).or_insert_with(|| {
                    self.graph()
                        .visual_lineage(id)
                        .into_iter()
                        .filter_map(|(_, edge, ids)| {
                            let name = edge.visual.as_ref()?.as_str();
                            if visual.is_some_and(|s| {
                                s != name && edge.labels.visual_title.as_deref() != Some(s)
                            }) {
                                return None;
                            }
                            Some(VisualRoute {
                                path: ids.iter().map(ToString::to_string).collect(),
                                report: edge.report.as_ref().map(|n| n.as_str().to_owned()),
                                page: edge.page.as_ref().map(|n| n.as_str().to_owned()),
                                page_name: edge.labels.page.clone(),
                                visual: name.to_owned(),
                                title: edge.labels.visual_title.clone(),
                                site: edge.to_string(),
                            })
                        })
                        .collect::<Vec<_>>()
                });
                visuals.clone_from(routes);
            }
            if visual.is_none() || !visuals.is_empty() {
                result.push(ColumnLineage {
                    trace: trace.clone(),
                    visuals,
                });
            }
        }
        result
    }
}
