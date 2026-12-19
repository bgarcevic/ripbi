//! Explicit, versioned allowlist for a saved review. Do not serialize App,
//! an Analysis graph, the diagnostic log, expressions or a service Session.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;

use ripbi_app::output::{Finding, KINDS, UnusedStorage, UsedByOut};
use ripbi_core::{NameKey, SizeBasis, StorageStats};
use serde::{Deserialize, Serialize};

use super::{Inputs, Page};
use crate::{Analysis, UnusedView, analysis::MemberTotals};

const VERSION: u32 = 1;
const LIMIT: u64 = 128 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Document {
    version: u32,
    pub inputs: Inputs,
    pub page: Page,
    view: Filters,
    pub results: Results,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Filters {
    search: String,
    kind: Option<String>,
    largest_first: bool,
    collapsed: Vec<String>,
    selected: Option<(String, String)>,
}

impl Filters {
    fn capture(view: &UnusedView, rows: &[Finding]) -> Self {
        let mut collapsed: Vec<_> = view
            .collapsed
            .iter()
            .map(|t| t.as_str().to_owned())
            .collect();
        collapsed.sort();
        Self {
            search: view.query.clone(),
            kind: view.kind.clone(),
            largest_first: view.largest_first,
            collapsed,
            selected: view
                .selected
                .and_then(|i| rows.get(i))
                .map(|f| (f.kind.into(), f.id.clone())),
        }
    }
    fn restore(&self, rows: &[Finding]) -> UnusedView {
        UnusedView {
            query: self.search.clone(),
            kind: self.kind.clone(),
            largest_first: self.largest_first,
            collapsed: self.collapsed.iter().map(NameKey::new).collect(),
            selected: self
                .selected
                .as_ref()
                .and_then(|(kind, id)| rows.iter().position(|f| f.id == *id && f.kind == kind)),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Results {
    pub comparison: Vec<String>,
    pub objects: usize,
    pub reachable: usize,
    pub roots: usize,
    pub kept: usize,
    pub queried: usize,
    pub possible: Vec<String>,
    pub notices: Vec<String>,
    pub reports: Vec<String>,
    pub consumers: Vec<String>,
    pub broken: Vec<String>,
    pub dates: Vec<String>,
    pub duplicates: Vec<Vec<String>>,
    pub model_bytes: Option<u64>,
    storage: Option<(u64, usize, bool, bool)>,
    tables: Vec<String>,
    members: BTreeMap<String, BTreeMap<String, usize>>,
    findings: Vec<Row>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    kind: String,
    id: String,
    table: Option<String>,
    used_by: Vec<(String, String, bool)>,
    named_in: Vec<String>,
    storage: Option<SavedSize>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedSize {
    bytes: Option<u64>,
    basis: String,
    rows: Option<u64>,
    cardinality: Option<u64>,
}

fn kind(value: &str) -> Result<&'static str, String> {
    KINDS
        .iter()
        .copied()
        .find(|k| *k == value)
        .ok_or_else(|| format!("Unknown saved finding type {value}."))
}

impl Row {
    fn capture(f: &Finding) -> Self {
        Self {
            kind: f.kind.into(),
            id: f.id.clone(),
            table: f.table.as_ref().map(|t| t.as_str().into()),
            used_by: f
                .used_by
                .iter()
                .map(|u| (u.id.clone(), u.provenance.clone(), u.also_unused))
                .collect(),
            named_in: f.named_in_power_query.clone(),
            storage: f.storage.map(|s| SavedSize {
                bytes: s.bytes,
                basis: match s.basis {
                    SizeBasis::Files => "files",
                    SizeBasis::LowerBound => "lower_bound",
                    SizeBasis::Engine => "engine",
                }
                .into(),
                rows: s.rows,
                cardinality: s.cardinality,
            }),
        }
    }
    fn restore(&self) -> Result<Finding, String> {
        let storage = if let Some(size) = &self.storage {
            Some(StorageStats {
                bytes: size.bytes,
                rows: size.rows,
                cardinality: size.cardinality,
                basis: match size.basis.as_str() {
                    "files" => SizeBasis::Files,
                    "lower_bound" => SizeBasis::LowerBound,
                    "engine" => SizeBasis::Engine,
                    _ => return Err("Unknown storage basis in the saved review.".into()),
                },
            })
        } else {
            None
        };
        Ok(Finding {
            kind: kind(&self.kind)?,
            id: self.id.clone(),
            table: self.table.as_ref().map(NameKey::new),
            used_by: self
                .used_by
                .iter()
                .map(|(id, provenance, unused)| UsedByOut {
                    id: id.clone(),
                    provenance: provenance.clone(),
                    also_unused: *unused,
                })
                .collect(),
            named_in_power_query: self.named_in.clone(),
            storage,
        })
    }
}

pub(super) struct Rows {
    pub findings: Vec<Finding>,
    pub storage: Option<UnusedStorage>,
    pub tables: HashSet<NameKey>,
    pub members: HashMap<NameKey, MemberTotals>,
}

impl Results {
    fn capture(analysis: &Analysis) -> Self {
        let r = &analysis.output;
        let mut tables: Vec<_> = analysis
            .unused_tables
            .iter()
            .map(|name| name.as_str().into())
            .collect();
        tables.sort();
        let members = analysis
            .member_totals
            .iter()
            .map(|(name, counts)| {
                (
                    name.as_str().into(),
                    counts.iter().map(|(k, n)| ((*k).into(), *n)).collect(),
                )
            })
            .collect();
        let reports = analysis
            .report_coverage
            .iter()
            .map(|report| {
                let mut rows = vec![report.path.display().to_string()];
                if report.stub {
                    rows.push("Stub report".into());
                }
                for page in &report.pages {
                    rows.push(format!("{} · {} visuals", page.name, page.visuals.len()));
                }
                rows.join("\n")
            })
            .collect();
        let mut broken: Vec<_> = r
            .broken
            .iter()
            .map(|b| {
                format!(
                    "{} · {} · {} · {}",
                    b.target, b.report, b.location, b.reason
                )
            })
            .collect();
        broken.extend(r.broken_artifacts.iter().map(|b| {
            format!(
                "{} · {} · {} missing references ({}) · {} invalid arguments · {} visual-only calls",
                b.kind,
                b.id,
                b.unresolved_references.len(),
                b.unresolved_references.join(", "),
                b.invalid_arguments.len(),
                b.visual_only_functions.len()
            )
        }));
        let mut consumers = Vec::new();
        if let Some(coverage) = &r.consumer_coverage {
            for row in &coverage.artifacts {
                let mut lines = vec![format!(
                    "{} · {} · {} · {} · {}/{}",
                    row.kind,
                    row.name,
                    row.status.label(),
                    row.discovery,
                    row.workspace_id,
                    row.item_id
                )];
                lines.extend(row.paths.iter().map(|p| p.join(" → ")));
                lines.extend(row.fields.iter().map(|f| {
                    format!(
                        "{} · {}",
                        f.id(),
                        if f.possible { "possible" } else { "confirmed" }
                    )
                }));
                if let Some(reason) = &row.reason {
                    lines.push(reason.clone());
                }
                consumers.push(lines.join("\n"));
            }
        }
        // Diagnostic details can include snippets from user files. Keep
        // location and category for every notice and omit raw parser input.
        let notices = r
            .skips
            .iter()
            .map(|s| {
                let mut label = format!("{} · {}", s.kind, s.path);
                if let Some(location) = &s.location {
                    label.push_str(" · ");
                    label.push_str(location);
                }
                if s.kind == "incomplete_report_set" {
                    label.push_str(" · ");
                    label.push_str(&s.detail);
                }
                label
            })
            .collect();
        let dates = r
            .auto_date_time
            .iter()
            .map(|d| {
                format!(
                    "{} · {} · {}",
                    d.id,
                    d.verdict,
                    d.source_column.as_deref().unwrap_or_default()
                )
            })
            .collect();
        let duplicates = r
            .duplicates
            .iter()
            .map(|group| group.members.iter().map(|m| m.id.clone()).collect())
            .collect();
        let mut comparison = Vec::new();
        if let Some(base) = &r.compare {
            comparison.push(format!(
                "{} · {:?} · {} existing · {} fixed · {} unverified",
                base.label,
                base.coverage,
                base.existing,
                base.fixed.len(),
                base.unverified.len()
            ));
            if r.fixed_uncertain() {
                comparison.push("Incomplete parsing may make findings appear fixed.".into());
            }
            for (status, entries) in [("Fixed", &base.fixed), ("Unverified", &base.unverified)] {
                comparison.extend(
                    entries
                        .iter()
                        .map(|e| crate::comparison::entry_text(status, e)),
                );
            }
        }
        Self {
            comparison,
            objects: r.objects,
            reachable: r.reachable,
            roots: r.roots,
            kept: r.kept,
            queried: r.queried,
            possible: r.possibly_used.iter().map(ToString::to_string).collect(),
            reports,
            notices,
            consumers,
            broken,
            dates,
            duplicates,
            model_bytes: r.model_bytes,
            storage: r
                .unused_storage
                .map(|s| (s.bytes, s.objects, s.lower_bound, s.in_memory)),
            tables,
            members,
            findings: r.findings.iter().map(Row::capture).collect(),
        }
    }

    fn restore(&self) -> Result<Rows, String> {
        let findings = self
            .findings
            .iter()
            .map(Row::restore)
            .collect::<Result<_, _>>()?;
        let mut members = HashMap::new();
        for (table, totals) in &self.members {
            let mut counts = MemberTotals::new();
            for (name, n) in totals {
                counts.insert(kind(name)?, *n);
            }
            members.insert(NameKey::new(table), counts);
        }
        Ok(Rows {
            findings,
            members,
            storage: self
                .storage
                .map(|(bytes, objects, lower_bound, in_memory)| UnusedStorage {
                    bytes,
                    objects,
                    lower_bound,
                    in_memory,
                }),
            tables: self.tables.iter().map(NameKey::new).collect(),
        })
    }
}

impl Document {
    pub fn capture(analysis: &Analysis, view: &UnusedView, page: Page) -> Self {
        Self {
            version: VERSION,
            inputs: analysis.snapshot.clone(),
            results: Results::capture(analysis),
            view: Filters::capture(view, &analysis.output.findings),
            page,
        }
    }
    pub fn remember(&mut self, view: &UnusedView, rows: &[Finding]) {
        self.view = Filters::capture(view, rows);
    }
    pub fn open(path: &Path) -> Result<(Self, Rows, UnusedView), String> {
        let info = fs::metadata(path).map_err(|e| format!("Cannot open the session: {e}"))?;
        if !info.is_file() {
            return Err("Choose a regular ripbi session file.".into());
        }
        if info.len() > LIMIT {
            return Err("Session exceeds the 128 MiB review limit.".into());
        }
        let bytes = fs::read(path).map_err(|e| format!("Cannot read the session: {e}"))?;
        #[derive(Deserialize)]
        struct Header {
            version: u32,
        }
        let invalid = |e: serde_json::Error| format!("This session is unreadable or corrupt: {e}");
        let header: Header = serde_json::from_slice(&bytes).map_err(invalid)?;
        if header.version != VERSION {
            return Err(format!(
                "Unsupported session version {}. This build reads version {VERSION}.",
                header.version
            ));
        }
        let document: Self = serde_json::from_slice(&bytes).map_err(invalid)?;
        document.inputs.validate()?;
        let rows = document.results.restore()?;
        let view = document.view.restore(&rows.findings);
        if document.view.selected.is_some() && view.selected.is_none() {
            return Err("The selected object is missing from this saved review.".into());
        }
        if let Some(filter) = &view.kind {
            kind(filter)?;
        }
        Ok((document, rows, view))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        self.inputs.validate()?;
        if !super::is_session(path) {
            return Err("Choose a file ending in .ripbi-session.".into());
        }
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let destination = parent
            .canonicalize()
            .map_err(|e| e.to_string())?
            .join(path.file_name().ok_or("Choose a session file name.")?);
        if path.is_symlink()
            || self.inputs.files.iter().any(|input| {
                let input_path = input
                    .path
                    .canonicalize()
                    .unwrap_or_else(|_| input.path.clone());
                destination == input_path
                    || (matches!(input.role, super::Role::Model | super::Role::Report)
                        && input.directory
                        && destination.starts_with(&input_path))
            })
        {
            return Err("Save the review outside the model and report definitions.".into());
        }
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(&mut file, self).map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())?;
        if file.as_file().metadata().map_err(|e| e.to_string())?.len() > LIMIT {
            return Err("Session exceeds 128 MiB.".into());
        }
        file.persist(path)
            .map_err(|e| format!("Could not save this session: {e}"))?;
        Ok(())
    }
}
