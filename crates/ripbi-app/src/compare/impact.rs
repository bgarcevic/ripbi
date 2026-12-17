//! Visual regression targets for changed and removed semantic model measures.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ripbi_core::graph::{BindingEdge, BindingSite, DependencyGraph};
use ripbi_core::report::ReportKind;
use ripbi_core::{NameKey, ObjectId, ReportModel, TabularDatabase};
use serde::Serialize;

use crate::output::SkipNoticeOut;
use crate::scan::project_relative;

/// Informational only. None of these counts participate in the scan verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Impact {
    /// Model measures with edited DAX bodies in the current checkout.
    pub changed: Vec<String>,
    /// Measures found only in the base checkout.
    pub deleted: Vec<String>,
    /// Distinct visual sites across all affected measures.
    pub visuals: Vec<VisualImpact>,
    /// Distinct bindings across those visuals.
    pub binding_count: usize,
    /// Limitations observed in either checkout.
    pub coverage_gaps: Vec<String>,
}

/// One visual in a report, with the current labels when available.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VisualImpact {
    /// Report path relative to the checkout for inputs inside it.
    pub report: String,
    /// Page identifier.
    pub page: String,
    /// Page tab label.
    pub page_display_name: Option<String>,
    /// Visual identifier.
    pub visual: String,
    /// Literal title or visual type.
    pub visual_label: Option<String>,
    /// A binding may be reachable from several edited measures.
    pub bindings: Vec<ImpactBinding>,
}

/// A use of a particular object in a visual.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImpactBinding {
    /// Stable binding kind, matching the deps vocabulary.
    pub kind: &'static str,
    /// Field well name, if applicable.
    pub role: Option<String>,
    /// Saved bookmark state, if applicable.
    pub bookmark: Option<String>,
    /// Whether this use is in the phone layout.
    pub mobile: bool,
    /// One shortest path per affected measure, ending at the bound object.
    pub paths: Vec<Vec<String>>,
}

// Measures have model-wide unique names. A duplicate (even in a different
// table) makes unqualified DAX resolution ambiguous.
type Measures = BTreeMap<NameKey, Option<(ObjectId, String)>>;

pub(crate) struct Snapshot {
    measures: Measures,
    reports: Vec<String>,
    gaps: Vec<String>,
    ambiguous_locals: BTreeSet<NameKey>,
}

impl Snapshot {
    pub(crate) fn new(
        model: &TabularDatabase,
        reports: &[ReportModel],
        paths: &[PathBuf],
        cwd: &Path,
        skips: &[SkipNoticeOut],
        graph: &DependencyGraph,
    ) -> Self {
        let mut measures = Measures::new();
        for table in &model.tables {
            for measure in &table.measures {
                let name = NameKey::new(&measure.name);
                let id = ObjectId::Measure {
                    table: NameKey::new(&table.name),
                    measure: name.clone(),
                };
                measures
                    .entry(name)
                    .and_modify(|entry| *entry = None)
                    .or_insert_with(|| {
                        measure
                            .lint_expression()
                            .map(|body| (id, body.trim().replace("\r\n", "\n")))
                    });
            }
        }
        let mut gaps = Vec::new();
        if !reports
            .iter()
            .any(|r| !r.stub && matches!(r.kind, ReportKind::Pbir | ReportKind::Legacy))
        {
            gaps.push("No canvas reports were available.".into());
        }
        if reports.iter().any(|r| r.incomplete_pages) {
            gaps.push("Some report pages could not be read.".into());
        }
        // Report-local nodes in the dependency graph are keyed only by name.
        // A shared name cannot prove which report's expression led to a site.
        let mut locals = BTreeSet::new();
        let mut ambiguous_locals = BTreeSet::new();
        for measure in reports.iter().flat_map(|report| &report.measures) {
            if !locals.insert(&measure.name) && ambiguous_locals.insert(measure.name.clone()) {
                gaps.push(format!(
                    "Skipped paths through ambiguous report measure [{}].",
                    measure.name.as_str()
                ));
            }
        }
        if !skips.is_empty() {
            let kinds = skips.iter().map(|s| s.kind).collect::<BTreeSet<_>>();
            gaps.push(format!(
                "{} scan notices ({}).",
                skips.len(),
                kinds.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        if !graph.broken_bindings().is_empty() || !graph.broken_artifacts().is_empty() {
            gaps.push("Broken references can hide dependency paths.".into());
        }
        for (name, entry) in &measures {
            if entry.is_none() {
                gaps.push(format!(
                    "Skipped ambiguous or unreadable measure [{}].",
                    name.as_str()
                ));
            }
        }
        let reports = paths
            .iter()
            .map(|path| {
                project_relative(&cwd.join(path), cwd)
                    .as_deref()
                    .unwrap_or(path)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        Self {
            measures,
            reports,
            gaps,
            ambiguous_locals,
        }
    }

    pub(crate) fn compare(
        &self,
        base: &DependencyGraph,
        head: &Self,
        current: &DependencyGraph,
    ) -> Option<Impact> {
        let mut changed = Vec::new();
        let mut deleted = Vec::new();
        let mut uncertain = false;
        for (name, old) in &self.measures {
            match (old, head.measures.get(name)) {
                (Some((id, body)), Some(Some((new_id, new_body)))) if new_id == id => {
                    if new_body != body {
                        changed.push(new_id);
                    }
                }
                (Some(_), Some(None)) | (None, Some(Some(_))) => uncertain = true,
                (Some((id, _)), _) => deleted.push(id),
                (None, _) => {}
            }
        }
        if changed.is_empty() && deleted.is_empty() && !uncertain {
            return None;
        }
        // Prefer current labels if a visual is affected on both sides.
        let mut sites = BTreeMap::new();
        for id in &changed {
            head.collect_sites(current, id, &mut sites);
        }
        for id in &deleted {
            self.collect_sites(base, id, &mut sites);
        }
        let visuals: Vec<_> = sites.into_values().collect();
        let binding_count = visuals.iter().map(|v| v.bindings.len()).sum();
        let coverage_gaps = self
            .gaps
            .iter()
            .map(|gap| format!("Base: {gap}"))
            .chain(head.gaps.iter().map(|gap| format!("Current: {gap}")))
            .collect();
        Some(Impact {
            changed: changed.into_iter().map(ToString::to_string).collect(),
            deleted: deleted.into_iter().map(ToString::to_string).collect(),
            visuals,
            binding_count,
            coverage_gaps,
        })
    }

    fn collect_sites(
        &self,
        graph: &DependencyGraph,
        id: &ObjectId,
        sites: &mut BTreeMap<(String, NameKey, NameKey), VisualImpact>,
    ) {
        for (index, edge, path) in graph.visual_impact(id) {
            let (Some(page), Some(visual)) = (&edge.page, &edge.visual) else {
                continue;
            };
            if path.iter().any(|id| matches!(id, ObjectId::ReportMeasure { measure } if self.ambiguous_locals.contains(measure))) {
                continue;
            }
            let report = &self.reports[index];
            let key = (report.clone(), page.clone(), visual.clone());
            let site = sites.entry(key).or_insert_with(|| VisualImpact {
                report: report.clone(),
                page: page.as_str().into(),
                page_display_name: edge.labels.page.clone(),
                visual: visual.as_str().into(),
                visual_label: edge
                    .labels
                    .visual_title
                    .clone()
                    .or_else(|| edge.labels.visual_type.clone()),
                bindings: Vec::new(),
            });
            site.add(edge, path.iter().map(ToString::to_string).collect());
        }
    }
}

impl VisualImpact {
    fn add(&mut self, edge: &BindingEdge, path: Vec<String>) {
        let kind = edge.kind.key();
        let role = match &edge.kind {
            BindingSite::FieldWell { role } => Some(role.clone()),
            _ => None,
        };
        let bookmark = edge.bookmark.as_ref().map(|name| name.as_str().to_string());
        // Multiple edited dependencies can reach exactly the same projection.
        if let Some(binding) = self.bindings.iter_mut().find(|b| {
            b.kind == kind
                && b.role == role
                && b.mobile == edge.mobile
                && b.bookmark == bookmark
                && b.paths.first().and_then(|p| p.last()) == path.last()
        }) {
            if !binding.paths.contains(&path) {
                binding.paths.push(path);
            }
        } else {
            self.bindings.push(ImpactBinding {
                kind,
                role,
                bookmark,
                mobile: edge.mobile,
                paths: vec![path],
            });
        }
    }
}
