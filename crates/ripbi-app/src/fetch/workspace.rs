//! Batch review of explicitly selected roots in one workspace. Each model
//! goes through the normal fetch and scan pipeline with an isolated project.
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use ripbi_service::{Service, api::is_guid, downstream::ModelRef};
use serde::Serialize;

use super::{
    FetchOutcome, FetchRequest, MANIFEST_PATH, Observer, find_workspace, run_selected,
    service_error,
};
use crate::{
    ScanError, glob, json,
    scan::{self, Scan, ScanRequest, SkipReason, Verdict},
};

/// File under the per-workspace directory, beside the model projects.
pub const INDEX: &str = "workspace.json";
const DETAIL: &str = ".ripbi/scan.json";

/// One invocation. Selection filters are ORed, then deduplicated by ID.
pub struct Request {
    /// Scope, output directory and access options shared with a normal fetch.
    pub fetch: FetchRequest,
    /// Exact model IDs or case-insensitive model name globs.
    pub filters: Vec<String>,
    /// Treat any coverage gap, including an unconnected model, as incomplete.
    pub strict: bool,
}

/// State of one model. Missing results always carry null counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Selected in the preview.
    Planned,
    /// No unused or broken objects.
    Clean,
    /// Reported unused or broken objects.
    Findings,
    /// No consumers could be analyzed.
    NoReports,
    /// Strict coverage failed for this scan.
    Incomplete,
    /// Fetch, scan or output failed.
    Failed,
}

impl Status {
    /// Label for tabular display.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Clean => "clean",
            Self::Findings => "findings",
            Self::NoReports => "no reports",
            Self::Incomplete => "incomplete",
            Self::Failed => "failed",
        }
    }
}

/// A project link is relative to the workspace index. Failed reruns never
/// link to an earlier run's results.
#[derive(Debug, Serialize)]
pub struct Row {
    /// Original model ID.
    pub id: String,
    /// Fabric display name, which need not be unique.
    pub name: String,
    /// Outcome of this model.
    pub status: Status,
    /// Unused findings, when scanned.
    pub unused: Option<usize>,
    /// Broken bindings and broken artifacts, when scanned.
    pub broken: Option<usize>,
    /// Number of downloaded report inputs.
    pub reports: Option<usize>,
    /// Known coverage limitations and skipped inputs.
    pub gaps: Vec<String>,
    /// Fetch manifest, if written in this invocation.
    pub manifest: Option<String>,
    /// Standard scan JSON, if written in this invocation.
    pub detail: Option<String>,
    /// Specific cause of failure.
    pub error: Option<String>,
}

/// Aggregate counts cover only completed scans.
#[derive(Debug, Default, Serialize)]
pub struct Totals {
    /// Unique selected models.
    pub selected: usize,
    /// Models with a scan result, including partial ones.
    pub scanned: usize,
    /// Models without connected reports.
    pub no_reports: usize,
    /// Models that failed before a result was available.
    pub failed: usize,
    /// Models with one or more coverage gaps.
    pub with_gaps: usize,
    /// Total unused findings.
    pub unused: usize,
    /// Total broken bindings plus broken artifacts.
    pub broken: usize,
}

/// Machine-readable result shared by CI and interactive callers.
#[derive(Debug, Serialize)]
pub struct Summary {
    /// Workspace report schema version.
    pub schema_version: u32,
    /// Whether this was selection only.
    pub dry_run: bool,
    /// Whether coverage gaps invalidate the verdict.
    pub strict: bool,
    /// Whether downstream model and code analysis is included.
    pub include_downstream: bool,
    /// Workspace IDs or names requested for inventory, including the root.
    pub inventory_workspaces: Vec<String>,
    /// Workspace GUID.
    pub workspace_id: String,
    /// Workspace name.
    pub workspace: String,
    /// Where the index is written (or would be written).
    pub index: PathBuf,
    /// Overall outcome, with errors taking precedence over findings.
    pub verdict: Verdict,
    /// Aggregate counts.
    pub totals: Totals,
    /// One row per selected model.
    pub models: Vec<Row>,
}

impl Summary {
    fn push(&mut self, row: Row) {
        self.totals.selected += 1;
        self.totals.scanned += usize::from(row.detail.is_some());
        self.totals.no_reports += usize::from(row.status == Status::NoReports);
        self.totals.failed += usize::from(row.status == Status::Failed);
        self.totals.with_gaps += usize::from(!row.gaps.is_empty());
        self.totals.unused += row.unused.unwrap_or_default();
        self.totals.broken += row.broken.unwrap_or_default();
        if row.status == Status::Failed || (self.strict && !row.gaps.is_empty()) {
            self.verdict = Verdict::Incomplete;
        } else if row.status == Status::Findings && self.verdict == Verdict::Clean {
            self.verdict = Verdict::Findings;
        }
        self.models.push(row);
    }

    /// Write the same v1 JSON available on disk and stdout.
    ///
    /// # Errors
    /// Propagates output failures.
    pub fn write(&self, out: &mut dyn Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut *out, self)?;
        writeln!(out)
    }
}

/// List, filter and review a workspace. Each root has its own error boundary.
/// Dry runs only need the model listing and never start an export.
///
/// # Errors
/// Invalid selection, inaccessible workspace, cancelled session or index I/O.
/// Individual model failures are preserved as rows.
pub fn run(
    request: &Request,
    service: &Service,
    observer: &mut dyn Observer,
) -> Result<Summary, ScanError> {
    service.batch(|| review(request, service, observer))
}

fn review(
    request: &Request,
    service: &Service,
    observer: &mut dyn Observer,
) -> Result<Summary, ScanError> {
    let fetch = &request.fetch;
    let wanted = fetch
        .workspace
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ScanError::new("workspace review requires --workspace NAME|ID"))?;
    if fetch.model_name.is_some() || fetch.link.is_some() {
        return Err(ScanError::new(
            "use --model-filter to select roots in a workspace review",
        ));
    }
    let tenant = service.tenant_id().map_err(service_error)?;
    observer.signed_in(&service.auth_description(), tenant.as_deref())?;
    let workspace = find_workspace(service, wanted)?;
    if !is_guid(&workspace.id) {
        return Err(ScanError::new(
            "the workspace listing contains an invalid workspace ID",
        ));
    }
    let mut models = BTreeMap::new();
    for item in service
        .semantic_models(&workspace.id)
        .map_err(service_error)?
    {
        if !is_guid(&item.id)
            || (!item.workspace_id.is_empty()
                && !item.workspace_id.eq_ignore_ascii_case(&workspace.id))
        {
            return Err(ScanError::new(
                "the semantic model listing contains an invalid item or workspace ID",
            ));
        }
        if !request.filters.is_empty()
            && !request.filters.iter().any(|f| {
                if is_guid(f) {
                    f.eq_ignore_ascii_case(&item.id)
                } else {
                    glob::matches(f, &item.display_name)
                }
            })
        {
            continue;
        }
        models
            .entry(item.id.to_ascii_lowercase())
            .or_insert(ModelRef {
                id: item.id,
                name: item.display_name,
                workspace_id: workspace.id.clone(),
                workspace_name: workspace.display_name.clone(),
            });
    }
    if models.is_empty() && !request.filters.is_empty() {
        return Err(
            ScanError::new("no semantic models matched --model-filter").with_hint(
                "preview the workspace with --all-models --dry-run to check model names and IDs",
            ),
        );
    }
    let mut models: Vec<_> = models.into_values().collect();
    models.sort_by_cached_key(|m| m.name.to_lowercase());
    let parent = fetch.cwd.join(
        fetch
            .out
            .as_deref()
            .unwrap_or_else(|| Path::new("ripbi-workspaces")),
    );
    let root = parent.join(workspace.id.to_ascii_lowercase());
    let mut inventory_workspaces = Vec::new();
    if fetch.inventory || !fetch.inventory_workspaces.is_empty() {
        inventory_workspaces.push(workspace.id.clone());
        inventory_workspaces.extend(fetch.inventory_workspaces.iter().cloned());
    }
    let mut summary = Summary {
        include_downstream: fetch.include_downstream || !inventory_workspaces.is_empty(),
        inventory_workspaces,
        schema_version: 1,
        dry_run: fetch.dry_run,
        strict: request.strict,
        workspace_id: workspace.id,
        workspace: workspace.display_name,
        index: root.join(INDEX),
        verdict: Verdict::Clean,
        totals: Totals::default(),
        models: Vec::new(),
    };
    if !fetch.dry_run {
        ensure_directory(&root)?;
        if summary.index.is_symlink() {
            return Err(ScanError::new(
                "refusing to overwrite a linked workspace index",
            ));
        }
        if summary.index.exists() {
            let previous: serde_json::Value =
                serde_json::from_slice(&fs::read(&summary.index)?).unwrap_or_default();
            if previous["workspace_id"] != summary.workspace_id || !previous["models"].is_array() {
                return Err(ScanError::new(
                    "the output directory already contains an unrelated workspace.json",
                )
                .with_hint("choose another --out directory"));
            }
        }
    }
    for model in models {
        service.check_cancelled().map_err(service_error)?;
        let mut row = Row {
            id: model.id.clone(),
            name: model.name.clone(),
            status: Status::Planned,
            unused: None,
            broken: None,
            reports: None,
            gaps: Vec::new(),
            manifest: None,
            detail: None,
            error: None,
        };
        if !fetch.dry_run {
            let item_dir = root.join(model.id.to_ascii_lowercase());
            let single = FetchRequest {
                cwd: root.clone(),
                out: Some(PathBuf::from(model.id.to_ascii_lowercase())),
                interactive: false,
                ..fetch.clone()
            };
            let result = ensure_directory(&item_dir)
                .and_then(|()| run_selected(&single, service, observer, tenant.clone(), model))
                .and_then(|outcome| analyze(&mut row, outcome, request.strict));
            service.check_cancelled().map_err(service_error)?;
            if let Err(error) = result {
                row.status = Status::Failed;
                row.error = Some(error.to_string());
            }
        }
        summary.push(row);
    }
    if !fetch.dry_run {
        atomic(&summary.index, |out| summary.write(out))?;
    }
    Ok(summary)
}

fn ensure_directory(path: &Path) -> Result<(), ScanError> {
    if path.is_symlink()
        || [".ripbi", "ripbi.toml", MANIFEST_PATH]
            .iter()
            .any(|name| path.join(name).is_symlink())
    {
        return Err(ScanError::new(format!(
            "refusing a linked output directory at {}",
            path.display()
        )));
    }
    fs::create_dir_all(path)?;
    Ok(())
}

fn atomic(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> Result<(), ScanError> {
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().unwrap_or_else(|| Path::new(".")))?;
    write(&mut temp)?;
    temp.flush()?;
    temp.persist(path).map_err(|e| ScanError::from(e.error))?;
    Ok(())
}

fn analyze(row: &mut Row, outcome: FetchOutcome, strict: bool) -> Result<(), ScanError> {
    let FetchOutcome::Written {
        root,
        written,
        refused,
    } = outcome
    else {
        return Err(ScanError::new(
            "the workspace fetch unexpectedly returned only a preview",
        ));
    };
    let dir = row.id.to_ascii_lowercase();
    row.manifest = Some(format!("{dir}/{MANIFEST_PATH}"));
    let manifest = &written.manifest;
    row.reports = Some(manifest.reports.len() - manifest.unreadable_count());
    if let Some(check) = &manifest.verification {
        row.gaps.extend(check.failures.iter().cloned());
        for item in check
            .only_in_listing
            .iter()
            .chain(&check.only_in_downstream)
        {
            row.gaps.push(format!(
                "Report listing discrepancy for {}/{}",
                item.workspace_id, item.id
            ));
        }
    }
    if refused {
        row.gaps.push(format!(
            "{} reports were unavailable",
            manifest.unreadable_count()
        ));
        return Err(ScanError::new("report downloads were incomplete")
            .with_hint("check the manifest or rerun with --allow-incomplete"));
    }
    if !written.config_written {
        return Err(
            ScanError::new("the existing ripbi.toml may target a different model")
                .with_hint("choose another --out directory"),
        );
    }
    let request = ScanRequest {
        cwd: root.clone(),
        no_input: true,
        allow_no_reports: true,
        ..ScanRequest::default()
    };
    match scan::run(&request, &mut ())? {
        Scan::Skipped { reason, .. } => {
            row.status = Status::NoReports;
            row.gaps.push(
                match reason {
                    SkipReason::NoReports { .. } => "No connected reports",
                    SkipReason::OnlyStubs => "Only stub reports",
                }
                .into(),
            );
            if !manifest.complete {
                row.gaps.push(format!(
                    "{} reports were unavailable",
                    manifest.unreadable_count()
                ));
            }
            if let Some(analysis) = &manifest.analysis {
                row.gaps.extend(analysis.notices().map(|n| n.detail));
            }
        }
        Scan::Done(outcome) => {
            let output = &outcome.output;
            atomic(&root.join(DETAIL), |out| json::write(out, output))?;
            row.detail = Some(format!("{dir}/{DETAIL}"));
            row.unused = Some(output.findings.len());
            let broken = output.broken.len() + output.broken_artifacts.len();
            row.broken = Some(broken);
            row.gaps.extend(
                output
                    .skips
                    .iter()
                    .map(|skip| format!("{} · {}", skip.kind, skip.detail)),
            );
            row.status = if strict && !row.gaps.is_empty() {
                Status::Incomplete
            } else if broken > 0 || outcome.verdict(false) == Verdict::Findings {
                Status::Findings
            } else {
                Status::Clean
            };
        }
    }
    Ok(())
}
