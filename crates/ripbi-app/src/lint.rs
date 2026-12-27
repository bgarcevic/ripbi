//! Offline best-practice analysis shared by the CLI and desktop.
mod compare;
pub use compare::{BaselineState, Comparison, compare};
mod duplicates;
mod export;
mod policy;
mod settings;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use ripbi_core::lint::{CoverageStatus, Profile, Severity};
use ripbi_core::{
    ObjectId, ReportModel, TabularDatabase, ingest,
    lint::{self, Owner},
};
use serde::Serialize;

use crate::{
    Observer, ScanError, config, discover,
    output::SkipNoticeOut,
    scan::{self, Stage, TargetInput},
};
pub use policy::{LintConfig, rule_catalog, rules, validate_pack};
pub use settings::{
    add_pack, config_path, set_ignore, set_profile, set_rule_options, set_visual_budget,
};

/// Inputs and per-invocation options for lint.
#[derive(Debug, Clone, Default)]
pub struct LintRequest {
    /// Working directory for discovery and relative operands.
    pub cwd: PathBuf,
    /// Project, model or report to lint.
    pub path: Option<PathBuf>,
    /// Explicit semantic model.
    pub model: Option<PathBuf>,
    /// Storage evidence for a metadata-only model (or "none" to bypass discovery).
    pub stats_from: Option<PathBuf>,
    /// Explicit rule enable/disable overrides for this invocation.
    pub enable_rules: Vec<String>,
    /// Rules disabled for this invocation.
    pub disable_rules: Vec<String>,
    /// Additional report inputs.
    pub reports: Vec<PathBuf>,
    /// Additional YAML or JSON rule packs.
    pub packs: Vec<PathBuf>,
    /// Bypass the current user's lint settings.
    pub no_user_config: bool,
    /// Rule IDs suppressed for this invocation.
    pub ignore_rules: Vec<String>,
    /// Minimum severity that affects the verdict.
    pub fail_on: Option<Severity>,
    /// Override the configured bundled rule selection for this invocation.
    pub profile: Option<Profile>,
    /// Treat incomplete coverage as an error.
    pub strict: bool,
    /// Include suppressed findings in output.
    pub show_suppressed: bool,
    /// Disable interactive input discovery.
    pub no_input: bool,
}

/// Persistent setting that was used to ignore a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IgnoreScope {
    /// All runs by this user.
    User,
    /// Runs using the project's settings.
    Project,
    /// Semantic findings on this particular model.
    Model(PathBuf),
}

/// Where a rule suppression was recorded.
#[derive(Debug, Clone, Serialize)]
pub struct IgnoreSetting {
    /// Canonical rule ID.
    pub rule_id: String,
    /// Owner of the setting.
    pub scope: IgnoreScope,
    /// Settings file.
    pub path: PathBuf,
}

/// An effective descriptor including project and user overrides.
#[derive(Debug, Clone, Serialize)]
pub struct RuleInfo {
    /// Original Tabular Editor TOM scope.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bpa_scope: Option<String>,
    /// Category from the BPA file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Reason an imported expression cannot execute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_reason: Option<String>,
    /// Stable rule identifier.
    pub id: String,
    /// Human-readable rule name.
    pub title: String,
    /// Rule pack path or curated rule reference.
    pub source: String,
    /// Configured severity.
    pub severity: Severity,
    /// Type of object this rule checks.
    pub scope: String,
    /// Object identity globs suppressed for this rule.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ignore_objects: Vec<String>,
    /// Whether the rule is evaluated.
    pub enabled: bool,
    /// Smallest bundled profile containing this rule, absent for custom rules.
    pub profile: Option<Profile>,
    /// Configured limit for the curated page budget, where applicable.
    pub max_pages: Option<u64>,
    /// Visible data visual budget on a desktop page, when configurable.
    pub max_visuals: Option<u64>,
}

/// Display filters for the effective rule catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleFilter {
    /// Whitespace-separated terms to find in the ID, title, scope or source.
    pub search: String,
    /// Keep rules with this exact effective severity.
    pub severity: Option<Severity>,
    /// Keep enabled or disabled rules. None includes both.
    pub enabled: Option<bool>,
}

impl RuleFilter {
    /// Each search term must match at least one field, ignoring case.
    #[must_use]
    pub fn matches(&self, rule: &RuleInfo) -> bool {
        if self.severity.is_some_and(|level| level != rule.severity)
            || self.enabled.is_some_and(|enabled| enabled != rule.enabled)
        {
            return false;
        }
        let query = self.search.trim();
        if query.is_empty() {
            return true;
        }
        let fields = [
            rule.id.as_str(),
            rule.title.as_str(),
            rule.scope.as_str(),
            rule.source.as_str(),
            rule.bpa_scope.as_deref().unwrap_or_default(),
            rule.category.as_deref().unwrap_or_default(),
        ];
        let text = fields.join("\n").to_lowercase();
        query
            .split_whitespace()
            .all(|term| text.contains(&term.to_lowercase()))
    }
}

/// Evidence pointing back to an input file.
#[derive(Debug, Clone, Serialize)]
pub struct Location {
    /// Source file or archive.
    pub path: PathBuf,
    /// One-based TMDL declaration line.
    pub line: Option<usize>,
    /// JSON pointer when the input is structured report metadata.
    pub pointer: Option<String>,
    /// Relative entry inside an archive.
    pub member: Option<String>,
}

/// A rule violation on one object.
#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    /// Comparison status, present only for a baseline run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline_state: Option<BaselineState>,
    /// Rule ID.
    pub rule_id: String,
    /// Effective severity.
    pub severity: Severity,
    /// Owning model or report input.
    pub artifact: PathBuf,
    /// Stable object identifier within the artifact.
    pub owner: String,
    /// Display name.
    pub label: String,
    /// Rule's explanation.
    pub message: String,
    /// Source evidence for the owner.
    pub location: Location,
    /// Sources of matching suppressions, empty for an active finding.
    pub suppressions: Vec<String>,
    /// Measured object size potentially reclaimable if removal is appropriate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reclaimable: Option<ReclaimableSize>,
    /// The matching DAX group, indexed in the outcome's duplicate groups.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate_group: Option<usize>,
}

/// Size attributed to one removal candidate, on the same basis as scan.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ReclaimableSize {
    /// Attributed bytes. Estimates across overlapping findings must not be added.
    pub bytes: u64,
    /// Storage catalog files, a lower bound, or an engine measurement.
    pub basis: ripbi_core::SizeBasis,
}

impl std::fmt::Display for ReclaimableSize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use ripbi_core::SizeBasis;
        let size = crate::output::format_bytes(self.bytes);
        match self.basis {
            SizeBasis::Files => write!(f, "{size} on disk"),
            SizeBasis::LowerBound => write!(f, "at least {size} on disk"),
            SizeBasis::Engine => write!(f, "{size} in memory"),
        }
    }
}

/// One definition in a group of measures sharing DAX.
#[derive(Debug, Clone, Serialize)]
pub struct DuplicateMember {
    /// Model or report defining this measure.
    pub artifact: PathBuf,
    /// The measure's identity within its artifact.
    pub owner: String,
}

/// Evidence shared by every finding for the same measure definition.
#[derive(Debug, Clone, Serialize)]
pub struct DuplicateGroup {
    /// Expression as authored by the first member.
    pub expression: String,
    /// All definitions with this fingerprint, in input order.
    pub members: Vec<DuplicateMember>,
}

/// Coverage of a rule on a single input.
#[derive(Debug, Clone, Serialize)]
pub struct Coverage {
    /// Evaluated rule ID.
    pub rule_id: String,
    /// Checked input.
    pub artifact: PathBuf,
    /// Normalized artifact type, such as a semantic model, PBIR canvas or workbook.
    pub artifact_kind: &'static str,
    /// Why an applicable rule could not finish, or why it does not apply.
    pub reason: Option<String>,
    /// Whether this rule was fully evaluated.
    pub status: CoverageStatus,
    /// Number of owners with a known outcome.
    pub checked: usize,
    /// Number of owners or parser skips with insufficient data.
    pub unknown: usize,
}

/// Versioned lint result for rendering and CI.
#[derive(Debug, Clone, Serialize)]
pub struct LintOutcome {
    /// Baseline evidence, when requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compare: Option<Comparison>,
    // Hidden suppressions still count as detections when comparing checkouts.
    #[serde(skip)]
    hidden: Vec<(PathBuf, String, String)>,
    #[serde(skip)]
    root: PathBuf,
    /// JSON result contract version.
    pub schema_version: u32,
    /// Semantic model checked, if supplied.
    pub model: Option<PathBuf>,
    /// Reports and consumers in scope.
    pub reports: Vec<PathBuf>,
    /// Loaded project or user-authored pack files.
    pub packs: Vec<PathBuf>,
    /// Rule catalog with its effective settings.
    pub rules: Vec<RuleInfo>,
    /// Saved ignores applicable to this selection.
    pub ignores: Vec<IgnoreSetting>,
    /// Violations in stable order.
    pub findings: Vec<Finding>,
    /// Shared-expression evidence referenced by the duplicate-measure findings.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub duplicate_groups: Vec<DuplicateGroup>,
    /// Number of violations suppressed, each counted once.
    pub suppressed: usize,
    /// Evidence availability by rule and artifact.
    pub coverage: Vec<Coverage>,
    /// Diagnostics returned by the input readers.
    pub notices: Vec<SkipNoticeOut>,
    /// Effective minimum severity that makes an unsuppressed finding fail the run.
    pub fail_on: Severity,
    /// Effective bundled rule selection before rule-specific overrides.
    pub profile: Profile,
    /// Whether incomplete coverage fails this run.
    pub strict: bool,
    /// One of clean, findings, or incomplete under strict mode.
    pub verdict: crate::Verdict,
}

/// Inputs retained for interactive re-evaluation after changing rule packs or settings.
#[derive(Debug)]
pub struct LintSession {
    model: Option<(PathBuf, ingest::Ingested<TabularDatabase>)>,
    reports: Vec<(PathBuf, ingest::Ingested<ReportModel>)>,
    locations: BTreeMap<Owner, Location>,
    model_member: Option<String>,
    walk_notices: Vec<SkipNoticeOut>,
}

impl LintRequest {
    fn absolute(&self, path: &Path) -> PathBuf {
        crate::sarif::normalize(&self.cwd.join(path))
    }

    fn config_start(&self) -> PathBuf {
        let Some(path) = self
            .path
            .as_ref()
            .or(self.model.as_ref())
            .or(self.reports.first())
        else {
            return self.cwd.clone();
        };
        let path = self.absolute(path);
        if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(&self.cwd).into()
        }
    }
}

/// Finds and reads project inputs once. Rule settings are read on evaluation.
/// # Errors
/// Returns config, pairing and input reader errors.
pub fn load(request: &LintRequest, observer: &mut dyn Observer) -> Result<LintSession, ScanError> {
    policy::Policy::read(request)?;
    load_inputs(request, observer)
}

fn standalone_consumer(path: &Path) -> bool {
    ingest::is_rdl(path) || ingest::is_workbook(path) || ingest::is_code_consumer(path)
}

fn resolve_inputs(
    input: TargetInput<'_>,
    observer: &mut dyn Observer,
) -> Result<scan::AnalysisInputs, ScanError> {
    let anchor = input.path.or(input.config_target);
    if input.model.is_some() || anchor.is_some_and(|path| !standalone_consumer(path)) {
        return scan::analysis_inputs(input, observer);
    }
    // Workbooks, RDLs and apps can describe their own coverage without a model.
    // Let any explicitly named Power BI report select its paired model.
    let (consumers, reports): (Vec<_>, Vec<_>) = anchor
        .into_iter()
        .chain(input.extras.iter().map(PathBuf::as_path))
        .map(Path::to_owned)
        .partition(|p| standalone_consumer(p));
    let Some(first) = consumers.first() else {
        return scan::analysis_inputs(input, observer);
    };
    if reports.is_empty() {
        return Ok(scan::AnalysisInputs::report_only(first.clone(), consumers));
    }
    let mut resolved = scan::analysis_inputs(
        TargetInput {
            extras: &reports,
            path: None,
            config_target: None,
            ..input
        },
        observer,
    )?;
    resolved.reports.extend(consumers);
    resolved.reports = scan::dedupe(resolved.reports);
    Ok(resolved)
}

fn load_inputs(
    request: &LintRequest,
    observer: &mut dyn Observer,
) -> Result<LintSession, ScanError> {
    let loaded = config::find_in(&request.config_start())?;
    let cfg = loaded.as_ref().map(|l| &l.config);
    let standalone_rdl =
        request.model.is_none() && request.path.as_deref().is_some_and(ingest::is_rdl);
    let extras = if request.reports.is_empty() && !standalone_rdl {
        cfg.map(|c| c.reports.clone()).unwrap_or_default()
    } else {
        request
            .reports
            .iter()
            .map(|p| request.absolute(p))
            .collect()
    };
    let model = request.model.as_ref().map(|p| request.absolute(p));
    let path = request.path.as_ref().map(|p| request.absolute(p));
    let target = cfg.and_then(|c| c.target.as_deref());
    // Opening the folder that owns ripbi.toml selects its saved target.
    // Keep an explicitly selected item inside that project as the anchor.
    let path = path.as_deref().filter(|p| {
        !(target.is_some()
            && loaded.as_ref().is_some_and(|config| config.root == *p)
            && discover::is_project_folder(p))
    });
    let resolved = resolve_inputs(
        TargetInput {
            cwd: &request.cwd,
            model: model.as_deref(),
            path,
            config_target: target,
            extras: &extras,
            app_mappings: cfg.map_or(&[], |c| c.apps.as_slice()),
            quiet: false,
            no_input: request.no_input,
        },
        observer,
    );
    let (model_path, report_paths, walk_notices) = match resolved {
        Ok(input) => {
            input.announce(observer)?;
            (
                input.anchor.model().map(PathBuf::from),
                input.reports,
                input
                    .walk
                    .as_ref()
                    .map(scan::ModelScan::skip_notices)
                    .unwrap_or_default(),
            )
        }
        Err(e) if e.is_no_model() && model.is_none() => {
            let mut reports = Vec::new();
            for p in path
                .or(target)
                .or(e.unpaired_candidate.as_deref())
                .into_iter()
                .chain(extras.iter().map(PathBuf::as_path))
            {
                if standalone_consumer(p) {
                    reports.push(p.into());
                } else {
                    reports.extend(discover::report_items_without_model(p)?);
                }
            }
            if reports.is_empty() {
                return Err(e);
            }
            let reports = scan::dedupe(reports);
            observer.unpaired(&reports)?;
            (None, reports, Vec::new())
        }
        Err(e) => return Err(e),
    };
    observer.stage(Stage::Model);
    let mut locations = BTreeMap::new();
    let model = if let Some(path) = model_path {
        let mut value = ingest::semantic_model_for_lint(&path)
            .map_err(|e| ScanError::new(format!("cannot read {}: {e}", path.display())))?;
        let setting = request
            .stats_from
            .as_deref()
            .map(|p| config::StatsSetting::parse(&request.cwd, p))
            .or_else(|| cfg.and_then(|c| c.stats_from.clone()));
        scan::attach_storage(
            &mut value.value,
            &path,
            setting,
            request.stats_from.is_some(),
            false,
            observer,
        )?;
        let source = |obj: &ripbi_core::model::BpaObject| Location {
            path: obj.path.clone(),
            line: obj.line,
            pointer: obj.pointer.clone(),
            member: None,
        };
        locations.extend(
            value
                .value
                .bpa_objects
                .values()
                .map(|o| (o.owner(), source(o))),
        );
        for r in &value.value.relationships {
            if let Some(obj) = r
                .name
                .as_deref()
                .and_then(|n| value.value.bpa_object("Relationship", None, n))
            {
                locations.insert(
                    Owner::Model(ObjectId::Relationship {
                        from_table: r.from_table.as_str().into(),
                        from_column: r.from_column.as_str().into(),
                        to_table: r.to_table.as_str().into(),
                        to_column: r.to_column.as_str().into(),
                    }),
                    source(obj),
                );
            }
        }
        Some((path, value))
    } else if request.stats_from.as_deref().is_some_and(|p| {
        matches!(
            config::StatsSetting::parse(&request.cwd, p),
            config::StatsSetting::Path(_)
        )
    }) {
        return Err(ScanError::new("--stats-from requires a semantic model"));
    } else {
        None
    };
    observer.stage(Stage::Reports);
    let mut reports = Vec::new();
    for path in report_paths {
        let data = ingest::report(&path)
            .map_err(|e| ScanError::new(format!("cannot read {}: {e}", path.display())))?;
        observer.report_read(&path, &data.value);
        reports.push((path, data));
    }
    let model_member = model
        .as_ref()
        .and_then(|(p, _)| ingest::archive_model_member(p))
        .map(str::to_string);
    Ok(LintSession {
        model,
        reports,
        locations,
        model_member,
        walk_notices,
    })
}

/// Resolves configured rules and evaluates them on the selected inputs.
/// # Errors
/// Returns config, rule pack, target selection or ingestion errors.
pub fn run(request: &LintRequest, observer: &mut dyn Observer) -> Result<LintOutcome, ScanError> {
    let policy = policy::Policy::read(request)?;
    let session = load_inputs(request, observer)?;
    observer.stage(Stage::Findings);
    session.with_policy(request, &policy, None)
}

impl LintSession {
    /// Re-evaluates this snapshot using the current policy and packs.
    /// # Errors
    /// Returns configuration and rule validation errors.
    pub fn evaluate(&self, request: &LintRequest) -> Result<LintOutcome, ScanError> {
        self.with_policy(request, &policy::Policy::read(request)?, None)
    }

    fn with_policy(
        &self,
        request: &LintRequest,
        policy: &policy::Policy,
        ignore_model: Option<&Path>,
    ) -> Result<LintOutcome, ScanError> {
        let model = self.model.as_ref().map(|(p, _)| p.clone());
        let ignores = policy.ignores_for(ignore_model.or(model.as_deref()));
        let mut out = LintOutcome {
            compare: None,
            hidden: Vec::new(),
            root: settings::config_path(request, &IgnoreScope::Project)?
                .parent()
                .unwrap_or(&request.cwd)
                .into(),
            schema_version: 1,
            model,
            reports: self.reports.iter().map(|(p, _)| p.clone()).collect(),
            packs: policy.packs.clone(),
            rules: policy.descriptors(),
            ignores,
            findings: Vec::new(),
            duplicate_groups: Vec::new(),
            coverage: Vec::new(),
            suppressed: 0,
            notices: self.walk_notices.clone(),
            fail_on: request.fail_on.unwrap_or(policy.fail_on),
            profile: policy.profile,
            strict: request.strict,
            verdict: crate::Verdict::Clean,
        };
        if let Some((path, data)) = &self.model {
            out.notices
                .extend(data.skips.iter().map(scan::skip_notice_out));
            let storage = data.value.storage_by_object();
            for (rule, info) in &policy.rules {
                if info.enabled && rule.scope.is_model() && !rule.checks_duplicate_measures() {
                    out.record(
                        request,
                        Evidence {
                            path,
                            storage: Some(&storage),
                            kind: "semantic_model",
                            skips: &data.skips,
                        },
                        rule,
                        lint::evaluate_ingested_model(rule, data),
                        |owner| self.model_location(path, owner),
                    );
                }
            }
        }
        for (path, data) in &self.reports {
            out.notices
                .extend(data.skips.iter().map(scan::skip_notice_out));
            for (rule, info) in &policy.rules {
                if info.enabled && !rule.scope.is_model() {
                    out.record(
                        request,
                        Evidence {
                            path,
                            storage: None,
                            kind: report_kind(&data.value),
                            skips: &data.skips,
                        },
                        rule,
                        lint::evaluate_report(rule, &data.value),
                        |owner| report_location(path, &data.value, owner, &rule.id),
                    );
                }
            }
        }
        for (rule, info) in &policy.rules {
            if info.enabled && rule.checks_duplicate_measures() {
                self.record_duplicates(request, &mut out, rule);
            }
        }
        for skipped in &self.walk_notices {
            if matches!(
                skipped.kind,
                "malformed_report_item" | "unresolved_dataset_reference"
            ) {
                out.coverage.extend(
                    policy
                        .rules
                        .iter()
                        .filter(|(r, i)| {
                            i.enabled && (!r.scope.is_model() || r.checks_duplicate_measures())
                        })
                        .map(|(r, _)| Coverage {
                            rule_id: r.id.clone(),
                            artifact: PathBuf::from(&skipped.path),
                            artifact_kind: "report",
                            reason: Some(skipped.detail.clone()),
                            status: CoverageStatus::Incomplete,
                            checked: 0,
                            unknown: 1,
                        }),
                );
            }
        }
        out.findings.sort_by(|a, b| {
            (&a.artifact, &a.rule_id, &a.owner).cmp(&(&b.artifact, &b.rule_id, &b.owner))
        });
        out.coverage
            .sort_by(|a, b| (&a.artifact, &a.rule_id).cmp(&(&b.artifact, &b.rule_id)));
        if out.strict
            && out
                .coverage
                .iter()
                .any(|c| c.status == CoverageStatus::Incomplete)
        {
            out.verdict = crate::Verdict::Incomplete;
        } else if out
            .findings
            .iter()
            .any(|f| f.suppressions.is_empty() && f.severity >= out.fail_on)
        {
            out.verdict = crate::Verdict::Findings;
        }
        Ok(out)
    }

    fn model_location(&self, path: &Path, owner: &Owner) -> Location {
        let mut location = self
            .locations
            .get(owner)
            .cloned()
            .unwrap_or_else(|| Location {
                path: [path.join("definition/model.tmdl"), path.join("model.tmdl")]
                    .into_iter()
                    .find(|p| p.is_file())
                    .unwrap_or_else(|| path.into()),
                line: None,
                pointer: None,
                member: None,
            });
        location.member = self.model_member.clone();
        location
    }
}

fn report_location(path: &Path, report: &ReportModel, owner: &Owner, rule_id: &str) -> Location {
    let page = match owner {
        Owner::Page(id) | Owner::Visual { page: id, .. } | Owner::Projection { page: id, .. } => {
            report.pages.iter().enumerate().find(|(_, p)| &p.name == id)
        }
        _ => None,
    };
    let archive = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pbix") || ext.eq_ignore_ascii_case("pbit"));
    let (entry, pointer) = if report.kind == ripbi_core::report::ReportKind::Legacy {
        let pointer = page.map(|(i, p)| match owner {
            Owner::Visual { visual, .. } | Owner::Projection { visual, .. } => p
                .visuals
                .iter()
                .position(|v| &v.name == visual)
                .map_or_else(
                    || format!("/sections/{i}"),
                    |j| {
                        let suffix = match owner {
                            Owner::Projection { pointer, .. } => pointer.as_str(),
                            _ => "",
                        };
                        format!("/sections/{i}/visualContainers/{j}{suffix}")
                    },
                ),
            _ if rule_id == "ENSURE_PAGES_DO_NOT_SCROLL_VERTICALLY" => {
                format!("/sections/{i}/height")
            }
            _ => format!("/sections/{i}"),
        });
        (
            if archive {
                "Report/Layout"
            } else {
                "report.json"
            }
            .into(),
            pointer,
        )
    } else {
        let prefix = if archive {
            "Report/definition/"
        } else if path.join("definition/report.json").is_file() {
            "definition/"
        } else {
            ""
        };
        match (owner, page) {
            (Owner::ReportMeasure(name), _) => (
                format!("{prefix}reportExtensions.json"),
                report.measure_positions.get(name).map(|(entity, measure)| {
                    format!("/entities/{entity}/measures/{measure}/expression")
                }),
            ),
            (Owner::Visual { visual, .. } | Owner::Projection { visual, .. }, Some((_, p))) => (
                format!(
                    "{prefix}pages/{}/visuals/{}/visual.json",
                    p.source_folder(),
                    p.visual_source_folder(visual)
                ),
                Some(
                    match (owner, rule_id) {
                        (Owner::Projection { pointer, .. }, _) => pointer.as_str(),
                        (_, "RIPBI_OFF_CANVAS_VISUAL") => "/position",
                        (_, "AVOID_SHOW_ITEMS_WITH_NO_DATA") => {
                            "/visual/query/queryState/Category/showAll"
                        }
                        _ => "/visual",
                    }
                    .into(),
                ),
            ),
            (_, Some((_, p))) => (
                format!("{prefix}pages/{}/page.json", p.source_folder()),
                match rule_id {
                    "HIDE_TOOLTIP_DRILLTROUGH_PAGES" => p.role_pointer(),
                    "ENSURE_PAGES_DO_NOT_SCROLL_VERTICALLY" => Some("/height"),
                    _ => p.lint_name().map(|_| "/name"),
                }
                .map(str::to_string),
            ),
            (Owner::CustomVisual(name), _) => (
                format!("{prefix}report.json"),
                report
                    .public_custom_visuals
                    .as_ref()
                    .and_then(|v| v.iter().position(|v| v == name.as_str()))
                    .map(|idx| format!("/publicCustomVisuals/{idx}")),
            ),
            _ => (format!("{prefix}report.json"), None),
        }
    };
    Location {
        path: if archive || path.is_file() {
            path.into()
        } else {
            path.join(&entry)
        },
        member: archive.then_some(entry),
        line: None,
        pointer,
    }
}

struct Evidence<'a> {
    path: &'a Path,
    kind: &'static str,
    skips: &'a [ingest::SkipNotice],
    storage: Option<&'a std::collections::HashMap<ObjectId, ripbi_core::StorageStats>>,
}

fn report_kind(report: &ReportModel) -> &'static str {
    use ripbi_core::report::ReportKind;
    if report.stub {
        return "stub";
    }
    match report.kind {
        ReportKind::Pbir => "pbir",
        ReportKind::Legacy => "legacy_layout",
        ReportKind::Paginated => "paginated_report",
        ReportKind::Workbook => "workbook",
        ReportKind::DataAgent => "data_agent",
        ReportKind::FabricApp => "fabric_app",
        ReportKind::Unknown => "unknown",
    }
}

impl LintOutcome {
    fn record(
        &mut self,
        req: &LintRequest,
        evidence: Evidence<'_>,
        rule: &lint::Rule,
        evaluation: lint::Evaluation,
        location: impl Fn(&Owner) -> Location,
    ) {
        let Evidence {
            path: artifact,
            kind,
            skips,
            storage,
        } = evidence;
        let mut status = evaluation.status;
        let mut unknown = evaluation.unknown;
        if status != CoverageStatus::Inapplicable {
            // UnavailableProperty is already counted, for the affected rules
            // and owners, by evaluation. A skipped subtree needs accounting here.
            unknown += skips
                .iter()
                .filter(|s| {
                    matches!(
                        s.kind,
                        ingest::SkipKind::UnknownObject | ingest::SkipKind::MalformedValue
                    ) && (!rule.checks_duplicate_measures()
                        || kind != "pbir"
                        || s.path.ends_with("reportExtensions.json"))
                })
                .count();
            if unknown > 0 {
                status = CoverageStatus::Incomplete;
            }
        }
        self.coverage.push(Coverage {
            rule_id: rule.id.clone(),
            artifact: artifact.into(),
            artifact_kind: kind,
            reason: evaluation.reason.or_else(|| match status {
                CoverageStatus::Inapplicable if rule.checks_duplicate_measures() => {
                    Some(format!("Report measure comparisons do not apply to {kind} inputs."))
                }
                CoverageStatus::Inapplicable => {
                    Some(format!("Canvas rules do not apply to {kind} inputs."))
                }
                CoverageStatus::Incomplete
                    if kind == "legacy_layout" && rule.checks_duplicate_measures() =>
                {
                    Some("The legacy Layout reader cannot enumerate report-local measure definitions.".into())
                }
                CoverageStatus::Incomplete
                    if kind == "legacy_layout" && rule.id == "HIDE_TOOLTIP_DRILLTROUGH_PAGES" =>
                {
                    Some("Legacy Layout does not provide complete page role evidence.".into())
                }
                CoverageStatus::Incomplete if unknown > evaluation.unknown => Some(
                    "The reader skipped part of this artifact. See the input diagnostics.".into(),
                ),
                CoverageStatus::Incomplete => Some(format!(
                    "Required {} properties were unavailable on one or more objects.",
                    rule.scope
                )),
                CoverageStatus::Evaluated => None,
            }),
            status,
            checked: evaluation.checked,
            unknown,
        });
        let ignore_objects = self
            .rules
            .iter()
            .find(|r| r.id == rule.id)
            .map_or(&[][..], |r| r.ignore_objects.as_slice());
        let removal = rule.source().is_some()
            && matches!(
                rule.id.as_str(),
                "RIPBI_MODEL_INTERNAL_ORPHAN"
                    | "INACTIVE_RELATIONSHIPS_THAT_ARE_NEVER_ACTIVATED"
                    | "REMOVE_AUTO-DATE_TABLE"
                    | "UNNECESSARY_COLUMNS"
                    | "REMOVE_REDUNDANT_COLUMNS_IN_RELATED_TABLES"
            );
        for hit in evaluation.findings {
            let owner = hit.owner.to_string();
            let mut suppressions = hit.suppressions;
            for pattern in ignore_objects {
                if crate::glob::matches(pattern, &owner)
                    || matches!(&hit.owner, Owner::Projection { page, visual, .. }
                    if crate::glob::matches(pattern, &format!("{}/{}", page.as_str(), visual.as_str())))
                {
                    suppressions.push(format!("object pattern {pattern}"));
                }
            }
            for setting in &self.ignores {
                if setting.rule_id.eq_ignore_ascii_case(&rule.id)
                    && (kind == "semantic_model" || !matches!(setting.scope, IgnoreScope::Model(_)))
                {
                    suppressions.push(format!("{:?} ({})", setting.scope, setting.path.display()));
                }
            }
            if req
                .ignore_rules
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&rule.id))
            {
                suppressions.push("invocation".into());
            }
            if !suppressions.is_empty() {
                self.suppressed += 1;
                if !req.show_suppressed {
                    self.hidden.push((artifact.into(), rule.id.clone(), owner));
                    continue;
                }
            }
            self.findings.push(Finding {
                baseline_state: None,
                rule_id: rule.id.clone(),
                severity: rule.severity,
                artifact: artifact.into(),
                reclaimable: match (&hit.owner, storage) {
                    (Owner::Model(id), Some(sizes)) if removal => sizes.get(id).and_then(|s| {
                        Some(ReclaimableSize {
                            bytes: s.bytes?,
                            basis: s.basis,
                        })
                    }),
                    _ => None,
                },
                owner,
                label: hit.label,
                message: rule.message.clone(),
                location: location(&hit.owner),
                suppressions,
                duplicate_group: hit.duplicate_group,
            });
        }
    }

    /// Process exit code corresponding to the shared lint verdict.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        match self.verdict {
            crate::Verdict::Incomplete => 2,
            crate::Verdict::Findings => 1,
            crate::Verdict::Clean => 0,
        }
    }
}
