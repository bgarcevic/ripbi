//! Desktop adapter over `ripbi_app::scan`: the same pipeline `ripbi scan`
//! runs, called with typed inputs and returning typed results. Notes the scan
//! makes along the way are collected for the coverage tab.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ripbi_app::ScanError;
use ripbi_app::deps::DepsRequest;
use ripbi_app::discover::{self, Paired, Resolution};
use ripbi_app::filter_paths::FilterGraph;
use ripbi_app::output::ScanOutput;
use ripbi_app::scan::{self, CompareRequest, Note, NoteLevel, Observer, Scan, ScanRequest, Target};
use ripbi_core::report::{ReportMeasure, ReportModel};

#[derive(Debug)]
pub struct PageCoverage {
    pub name: String,
    pub visuals: Vec<String>,
}

#[derive(Debug)]
pub struct ReportCoverage {
    pub path: PathBuf,
    pub pages: Vec<PageCoverage>,
    pub stub: bool,
}

/// Explicit overrides chosen in setup. Empty selections defer to the project.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanOptions {
    pub compare_root: Option<PathBuf>,
    pub stats_from: Option<PathBuf>,
    pub queries_from: Option<PathBuf>,
    pub queries_item: String,
    pub ignore_keep: bool,
}

pub type MemberTotals = std::collections::BTreeMap<&'static str, usize>;

fn member_totals(
    model: &ripbi_core::TabularDatabase,
) -> HashMap<ripbi_core::NameKey, MemberTotals> {
    let mut totals = HashMap::new();
    for table in &model.tables {
        totals.insert(
            ripbi_core::NameKey::new(&table.name),
            MemberTotals::from([
                ("column", table.columns.len()),
                ("measure", table.measures.len()),
                ("hierarchy", table.hierarchies.len()),
                ("partition", table.partitions.len()),
                (
                    "calculation_item",
                    table
                        .calculation_group
                        .as_ref()
                        .map_or(0, |g| g.items.len()),
                ),
            ]),
        );
    }
    for relationship in &model.relationships {
        if let Some(counts) = totals.get_mut(&ripbi_core::NameKey::new(&relationship.from_table)) {
            *counts.entry("relationship").or_default() += 1;
        }
    }
    totals
}

#[derive(Debug)]
pub struct Analysis {
    pub snapshot: crate::session::Inputs,
    pub output: ScanOutput,
    pub unused_tables: HashSet<ripbi_core::NameKey>,
    pub member_totals: HashMap<ripbi_core::NameKey, MemberTotals>,
    pub query_logged: bool,
    pub options: ScanOptions,
    pub filter_graph: std::sync::Arc<FilterGraph>,
    pub report_coverage: Vec<ReportCoverage>,
    /// Additional report inputs chosen in setup, before discovery or config defaults.
    pub selected_reports: Vec<PathBuf>,
    /// The pairing header and every note, in the order the scan made them.
    pub log: Vec<String>,
    /// The same target as a `ripbi deps` request, for the lineage view.
    pub deps: DepsRequest,
}

impl Analysis {
    #[cfg(test)]
    pub fn unused_ids(&self) -> HashSet<String> {
        let explorer = crate::lineage::load(&self.deps).unwrap();
        crate::inventory::Inventory::build(&explorer).unused_ids()
    }

    /// The `{ result, diagnostics }` export: `result` is exactly what
    /// `ripbi scan --json` prints.
    pub fn export(&self) -> Result<String, String> {
        let mut json = Vec::new();
        ripbi_app::json::write(&mut json, &self.output).map_err(|error| error.to_string())?;
        let result: serde_json::Value =
            serde_json::from_slice(&json).map_err(|error| error.to_string())?;
        serde_json::to_string_pretty(&serde_json::json!({
            "result": result,
            "diagnostics": self.log,
        }))
        .map_err(|error| error.to_string())
    }
}

/// Capture the diagnostic log and the report data used by the desktop views
/// from the same read as the model scan.
#[derive(Default)]
struct ScanDetails<'a> {
    cancelled: Option<&'a AtomicBool>,
    log: Vec<String>,
    reports: Vec<(ReportCoverage, Vec<ReportMeasure>)>,
}

impl Observer for ScanDetails<'_> {
    fn check_cancelled(&self) -> Result<(), ScanError> {
        if self
            .cancelled
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return Err(ScanError::new("Analysis cancelled."));
        }
        Ok(())
    }

    fn unpaired(&mut self, reports: &[PathBuf]) -> Result<(), ScanError> {
        self.log.push(format!(
            "Checking {} standalone paginated report(s).",
            reports.len()
        ));
        Ok(())
    }

    fn report_read(&mut self, path: &Path, report: &ReportModel) {
        let pages = report
            .pages
            .iter()
            .map(|page| (page, false))
            .chain(report.mobile_pages.iter().map(|page| (page, true)))
            .map(|(page, mobile)| {
                let mut name = page
                    .display_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(page.name.as_str())
                    .to_owned();
                if mobile {
                    name.push_str(" (mobile)");
                }
                let visuals = page
                    .visuals
                    .iter()
                    .map(|visual| {
                        visual
                            .title
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .or_else(|| {
                                (!visual.visual_type.is_empty())
                                    .then_some(visual.visual_type.as_str())
                            })
                            .unwrap_or(visual.name.as_str())
                            .to_owned()
                    })
                    .collect();
                PageCoverage { name, visuals }
            })
            .collect();
        self.reports.push((
            ReportCoverage {
                path: path.into(),
                pages,
                stub: report.stub,
            },
            report.measures.clone(),
        ));
    }

    fn resolved(&mut self, target: &Target<'_>) -> Result<(), ScanError> {
        self.log.push(format!(
            "{} · {} report(s): {}",
            target.model.display(),
            target.reports.len(),
            target
                .reports
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        if let Some(bound) = target.bound {
            for path in &bound.ignored_elsewhere {
                self.log.push(format!(
                    "ignored {} (bound to another model)",
                    path.display()
                ));
            }
        }
        Ok(())
    }

    fn note(&mut self, note: Note) -> Result<(), ScanError> {
        let marker = match note.level {
            NoteLevel::Info => "·",
            NoteLevel::Warn => "!",
        };
        self.log.push(format!("{marker} {}", note.text));
        Ok(())
    }
}

#[cfg(test)]
pub fn run(model: &Path, reports: &[PathBuf]) -> Result<Analysis, String> {
    run_with_options(model, reports, &ScanOptions::default())
}

pub fn run_with_options(
    model: &Path,
    reports: &[PathBuf],
    options: &ScanOptions,
) -> Result<Analysis, String> {
    let deps = deps_request(model, reports)?;
    scan_with(deps, reports, options, model, None)
}

pub(super) fn scan_request(deps: &DepsRequest) -> ScanRequest {
    // A standalone RDL is also its own report. Supplying it explicitly keeps
    // a nearby project's model-specific report list out of this scan.
    let reports = if deps.reports.is_empty() {
        deps.path.iter().cloned().collect()
    } else {
        deps.reports.clone()
    };
    ScanRequest {
        cwd: deps.cwd.clone(),
        model: deps.model.clone(),
        path: deps.path.clone(),
        reports,
        queries_from: deps.queries_from.clone(),
        queries_item: deps.queries_item.clone(),
        ignore_keep: deps.ignore_keep,
        no_input: true,
        verbose: true,
        with_tables: true,
        ..ScanRequest::default()
    }
}

pub fn preview_reports(
    model: &Path,
    reports: &[PathBuf],
) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let deps = deps_request(model, reports)?;
    let paths = scan::preview_reports(&scan_request(&deps)).map_err(|error| error.to_string())?;
    Ok((comparison_folder(model).into(), paths))
}

/// The project folder mirrored by the baseline selection. A local config
/// identifies the project root even when models and reports live in separate
/// subdirectories.
fn comparison_folder(target: &Path) -> &Path {
    let parent = target.parent().unwrap_or(target);
    let start = if target.is_dir() { target } else { parent };
    if let Some(config_dir) = start
        .ancestors()
        .find(|dir| dir.join("ripbi.toml").is_file())
    {
        return config_dir;
    }
    if discover::is_project_folder(target) {
        return target;
    }
    if target
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("definition"))
        && parent
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("SemanticModel"))
    {
        return parent.parent().unwrap_or(parent);
    }
    parent
}

/// When the selected project names its own target, leave the positional input
/// empty so each pipeline (and each comparison checkout) reads its config.
fn uses_configured_target(root: &Path) -> Result<bool, ScanError> {
    if !discover::is_project_folder(root) || !root.join("ripbi.toml").is_file() {
        return Ok(false);
    }
    Ok(ripbi_app::config::find_in(root)?.is_some_and(|loaded| loaded.config.target.is_some()))
}

/// The target matching the local scan, for the dependency and search views.
pub fn deps_request(model: &Path, reports: &[PathBuf]) -> Result<DepsRequest, String> {
    if !model.is_absolute() || !model.exists() {
        return Err("Select an existing model or RDL report using its full path.".into());
    }
    if reports
        .iter()
        .any(|path| !path.is_absolute() || !path.exists())
    {
        return Err("A report selection no longer exists. Remove it and select it again.".into());
    }
    // `ripbi.toml` is read from the model's folder upward, as the CLI would
    // when run beside it.
    let cwd = if model.is_dir() {
        model
    } else {
        model.parent().ok_or("The model has no parent folder.")?
    };
    // Opening a saved project runs its configured target, just as a bare scan
    // in the project directory would. A comparison reads each checkout's config.
    if uses_configured_target(model).map_err(|error| error.to_string())? {
        return Ok(DepsRequest {
            cwd: cwd.into(),
            reports: reports.to_vec(),
            no_input: true,
            ..DepsRequest::default()
        });
    }
    let standalone = ripbi_core::ingest::is_rdl(model);
    let (resolved_model, reports) =
        if let Some(paired) = paired_input(model).map_err(|error| error.to_string())? {
            // The primary report must be scanned alongside the chosen extras, even
            // when its paired model lives in another project.
            let mut anchors = paired.reports;
            if reports.is_empty() {
                if let Some(loaded) =
                    ripbi_app::config::find_in(cwd).map_err(|error| error.to_string())?
                {
                    anchors.extend(loaded.config.reports);
                }
            } else {
                anchors.extend_from_slice(reports);
            }
            (paired.model, anchors)
        } else {
            (model.to_owned(), reports.to_vec())
        };
    Ok(DepsRequest {
        cwd: cwd.to_path_buf(),
        model: (!standalone).then_some(resolved_model),
        path: standalone.then(|| model.to_owned()),
        reports,
        no_input: true,
        ..DepsRequest::default()
    })
}

/// Projects and reports contribute their paired reports as scan roots.
fn paired_input(input: &Path) -> Result<Option<Paired>, ScanError> {
    let ext = input.extension().unwrap_or_default();
    if input.is_dir()
        && (ext.eq_ignore_ascii_case("report")
            || input.join("report.json").is_file()
            || input.join("definition/report.json").is_file())
    {
        return discover::pair_report(input).map(Some);
    }
    if discover::is_project_folder(input) {
        let project = scan::resolve_target(
            scan::TargetInput {
                model: None,
                path: Some(input),
                config_target: None,
                app_mappings: &[],
                extras: &[],
                no_input: true,
                quiet: true,
                cwd: input,
            },
            &mut (),
        )?;
        return Ok(Some(project.paired));
    }
    if ext.eq_ignore_ascii_case("pbix")
        && input.is_file()
        && let Resolution::Paired(paired) = discover::resolve_path(input)?
        && paired.model != input
    {
        return Ok(Some(paired));
    }
    Ok(None)
}

/// A bare `ripbi scan` inside `root`: its `ripbi.toml` names the model and
/// reports, as in a fetched project.
pub fn run_project(root: &Path, cancelled: &AtomicBool) -> Result<Analysis, String> {
    scan_with(
        DepsRequest {
            cwd: root.to_path_buf(),
            no_input: true,
            ..DepsRequest::default()
        },
        &[],
        &ScanOptions::default(),
        root,
        Some(cancelled),
    )
}

fn scan_with(
    mut deps: DepsRequest,
    selected_reports: &[PathBuf],
    options: &ScanOptions,
    original_input: &Path,
    cancelled: Option<&AtomicBool>,
) -> Result<Analysis, String> {
    deps.queries_from = options.queries_from.clone();
    deps.ignore_keep = options.ignore_keep;
    let item = options.queries_item.trim();
    deps.queries_item = (!item.is_empty()).then(|| item.to_owned());
    let mut request = scan_request(&deps);
    request.locate = true;
    request.stats_from = options.stats_from.clone();
    if let Some(root) = &options.compare_root {
        request.keep_existing = true;
        request.compare = Some(CompareRequest::for_checkout(
            &request,
            root,
            None,
            Some(comparison_folder(original_input)),
        ));
    }
    let mut details = ScanDetails {
        cancelled,
        ..Default::default()
    };
    let scanned = scan::run(&request, &mut details).map_err(|error| error.to_string())?;
    details
        .check_cancelled()
        .map_err(|error| error.to_string())?;
    match scanned {
        Scan::Done(outcome) => {
            let mut graph = FilterGraph::build(&outcome.model);
            let report_coverage = details
                .reports
                .into_iter()
                .map(|(coverage, measures)| {
                    graph.include_report_measures(&coverage.path.to_string_lossy(), &measures);
                    coverage
                })
                .collect();
            Ok(Analysis {
                snapshot: crate::session::Inputs::capture(
                    original_input,
                    selected_reports,
                    options,
                    &request,
                    &outcome,
                ),
                member_totals: member_totals(&outcome.model),
                unused_tables: outcome.unused_tables,
                query_logged: outcome.query_logged,
                options: options.clone(),
                filter_graph: graph.into(),
                report_coverage,
                selected_reports: selected_reports.to_vec(),
                output: outcome.output,
                log: details.log,
                deps,
            })
        }
        Scan::Skipped { model, .. } => Err(format!(
            "No reports bound to {} were found. Add the reports' .pbip projects or a folder to search.",
            model.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn mini_project() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/ripbi-cli/tests/fixtures/mini-pbip")
            .canonicalize()
            .unwrap()
    }

    use crate::where_used::copy_tree;

    #[test]
    fn opening_a_saved_project_uses_its_config_for_preview_scan_and_dependencies() {
        let current = tempfile::tempdir().unwrap();
        let before = tempfile::tempdir().unwrap();
        let sample = mini_project();
        for (root, name) in [(current.path(), "Current"), (before.path(), "Previous")] {
            let model = format!("models/{name}.SemanticModel");
            let report = "reports/Drift/Mini.Report";
            fs::create_dir_all(root.join(&model)).unwrap();
            fs::create_dir_all(root.join(report)).unwrap();
            copy_tree(&sample.join("Mini.SemanticModel"), &root.join(&model));
            copy_tree(&sample.join("Mini.Report"), &root.join(report));
            fs::write(
                root.join("ripbi.toml"),
                format!("target = '{model}'\nreports = ['{report}']\n"),
            )
            .unwrap();
        }
        let root = current.path();
        let configured = root.join("reports/Drift/Mini.Report");
        let chosen = root.join("reports/Chosen.Report");
        fs::create_dir(&chosen).unwrap();
        copy_tree(&sample.join("Mini.Report"), &chosen);
        assert_eq!(
            preview_reports(root, &[]).unwrap(),
            (root.to_owned(), vec![configured.clone()])
        );
        let options = ScanOptions {
            compare_root: Some(before.path().into()),
            ..ScanOptions::default()
        };
        let same = run_with_options(root, &[], &options).unwrap();
        assert_eq!(same.report_coverage[0].path, configured);
        assert_eq!(same.output.compare.unwrap().existing, 2);
        assert!(
            ripbi_app::deps::load(&same.deps, &mut ())
                .unwrap()
                .bindings()
                .next()
                .is_some()
        );

        let selection = std::slice::from_ref(&chosen);
        assert_eq!(preview_reports(root, selection).unwrap().1, selection);
        let selected = run(root, selection).unwrap();
        assert_eq!(selected.selected_reports, selection);
        assert_eq!(selected.report_coverage.len(), 1);
        assert_eq!(selected.report_coverage[0].path, chosen);
    }

    #[test]
    fn a_project_folder_without_a_configured_target_keeps_its_paired_report() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        copy_tree(&mini_project(), root);
        let primary = root.join("Mini.Report");
        assert_eq!(
            preview_reports(root, &[]).unwrap(),
            (root.to_owned(), vec![primary.clone()])
        );

        fs::write(root.join("ripbi.toml"), "[lint]\nprofile = 'essential'\n").unwrap();
        let extra = root.join("picks/Extra.Report");
        fs::create_dir_all(&extra).unwrap();
        copy_tree(&primary, &extra);
        assert_eq!(
            preview_reports(root, std::slice::from_ref(&extra))
                .unwrap()
                .1,
            [primary, extra]
        );

        fs::write(root.join("ripbi.toml"), "target = [").unwrap();
        assert!(
            preview_reports(root, &[])
                .unwrap_err()
                .contains("cannot parse")
        );
    }

    #[test]
    fn comparison_rebases_picked_project_files_and_preserves_current_inventory() {
        let current = mini_project();
        let before = tempfile::tempdir().unwrap();
        copy_tree(&current, before.path());
        // A launch argument can retain ".."; native file pickers return
        // absolute report paths without it.
        let model = current.join("../mini-pbip/Mini.SemanticModel");
        let report = current.join("Mini.Report");
        let options = ScanOptions {
            compare_root: Some(before.path().into()),
            ..ScanOptions::default()
        };
        let compare = || run_with_options(&model, std::slice::from_ref(&report), &options).unwrap();
        let same = compare();
        assert!(same.output.findings.is_empty());
        assert_eq!(same.output.compare.as_ref().unwrap().existing, 2);
        assert_eq!(same.unused_ids(), run(&model, &[]).unwrap().unused_ids());

        let visual = before
            .path()
            .join("Mini.Report/definition/pages/P1/visuals/V1/visual.json");
        let original = fs::read_to_string(&visual).unwrap();
        fs::write(
            visual,
            original.replace("\"Property\": \"Total\"", "\"Property\": \"Legacy Total\""),
        )
        .unwrap();
        let changed = compare();
        assert!(changed.unused_ids().contains("'Sales'[Legacy Total]"));
        let diff = changed.output.compare.unwrap();
        assert_eq!(diff.existing, 0);
        assert!(diff.fixed.iter().any(|entry| entry.id == "'Sales'[Total]"));
    }

    #[test]
    fn ignoring_a_kept_table_updates_scan_and_inventory_for_this_run() {
        let project = tempfile::tempdir().unwrap();
        copy_tree(&mini_project(), project.path());
        let model = project.path().join("Mini.pbip");
        let sales = project
            .path()
            .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
        let text = fs::read_to_string(&sales).unwrap();
        fs::write(&sales, format!("{text}\n\tannotation ripbi_keep = Excel\n")).unwrap();
        let options = ScanOptions {
            ignore_keep: true,
            ..ScanOptions::default()
        };
        let analysis = run_with_options(&model, &[], &options).unwrap();
        assert_eq!(analysis.output.kept, 0);
        assert_eq!(analysis.output.reported(), 2);
        assert!(analysis.unused_ids().contains("'Sales'[Legacy Total]"));

        let normal = run(&model, &[]).unwrap();
        assert_eq!(normal.output.kept, 1);
        assert!(normal.unused_ids().is_empty());
    }

    #[test]
    fn explicit_evidence_overrides_project_sources_for_scan_and_lineage() {
        let project = tempfile::tempdir().unwrap();
        copy_tree(&mini_project(), project.path());
        fs::write(project.path().join("ripbi.toml"), "queries_from = 'absent.csv'\nqueries_item = 'Mini'\n[scan]\nstats_from = 'absent.vpax'\n").unwrap();
        let queries = project.path().join("workspace.csv");
        fs::write(&queries, "ItemName,EventText\nMini,EVALUATE VALUES('Sales'[Amount])\nRenamed,SELECT {[Measures].[Legacy Total]} ON 0 FROM [Model]\n").unwrap();
        let stats = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/ripbi-core/tests/fixtures/vpax/tiny.vpax")
            .canonicalize()
            .unwrap();
        let options = ScanOptions {
            stats_from: Some(stats.clone()),
            queries_from: Some(queries),
            queries_item: "Renamed".into(),
            ..ScanOptions::default()
        };
        let model = project.path().join("Mini.pbip");
        let analysis = run_with_options(&model, &[], &options).unwrap();
        assert!(analysis.output.findings.is_empty());
        assert_eq!(analysis.output.stats_source.as_deref(), stats.to_str());
        assert!(analysis.output.queried > 0);
        let deps = ripbi_app::deps::run(
            &DepsRequest {
                object: Some("'Sales'[Legacy Total]".into()),
                impact: true,
                ..analysis.deps
            },
            &mut (),
        )
        .unwrap();
        assert!(deps.query_logged);
        assert!(
            matches!(deps.output, ripbi_app::deps::DepsOutput::Focused(ref focused) if !focused.queried[0].is_empty())
        );
        assert!(run(&model, &[]).unwrap_err().contains("absent.vpax"));
    }

    #[test]
    fn scans_sample_with_real_discovery_and_graph() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../samples")
            .canonicalize()
            .unwrap();
        let model = root.join("AdventureWorks Sales.SemanticModel");
        let analysis = run(&model, std::slice::from_ref(&root)).unwrap();
        let output = &analysis.output;
        assert!(output.objects > 0);
        assert_eq!(output.objects, output.reachable + output.unused_raw);
        assert!(!output.reports.is_empty());
        assert!(analysis.export().unwrap().contains("\"schema_version\": 1"));
    }

    #[test]
    fn discovers_reports_beside_the_model_when_none_are_listed() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../samples")
            .canonicalize()
            .unwrap();
        let model = root.join("AdventureWorks Sales.SemanticModel");
        let analysis = run(&model, &[]).unwrap();
        assert!(!analysis.output.reports.is_empty());
    }

    #[test]
    fn a_paired_report_stays_in_scope_with_configured_or_selected_reports() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let model = root.join("models/Shared.SemanticModel");
        std::fs::create_dir_all(model.join("definition")).unwrap();
        std::fs::write(model.join("definition/model.tmdl"), "model Model\n").unwrap();
        let add_report = |name| {
            let report = root.join(name);
            std::fs::create_dir_all(report.join("definition")).unwrap();
            std::fs::write(report.join("definition/report.json"), "{}").unwrap();
            std::fs::write(
                report.join("definition.pbir"),
                serde_json::json!({"datasetReference":{"byPath":{"path":
                    ripbi_app::discover::relative_path(&report, &model).unwrap()
                }}})
                .to_string(),
            )
            .unwrap();
            report
        };
        let primary = add_report("Primary.Report");
        let configured = add_report("Configured.Report");
        let selected = add_report("search/Selected.Report");
        std::fs::write(root.join("ripbi.toml"), "reports = ['Configured.Report']").unwrap();

        for (selection, extra) in [(vec![], configured), (vec![root.join("search")], selected)] {
            let (folder, preview) = preview_reports(&primary, &selection).unwrap();
            assert_eq!(folder, root);
            let analysis = run(&primary, &selection).unwrap();
            assert_eq!(preview.len(), 2);
            assert!(preview.contains(&primary) && preview.contains(&extra));
            let checked: Vec<_> = analysis
                .report_coverage
                .into_iter()
                .map(|r| r.path)
                .collect();
            assert_eq!(checked, preview);
            assert_eq!(analysis.deps.cwd, primary);
            assert_eq!(analysis.deps.model.as_deref(), Some(model.as_path()));
            assert_eq!(analysis.selected_reports, selection);
        }
    }

    #[test]
    fn a_thin_pbix_uses_its_sibling_model_and_an_embedded_pbix_uses_its_own_model() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let thin = root.join("Sales.pbix");
        std::fs::copy(
            repo.join("crates/ripbi-core/tests/fixtures/legacy/modern-report.pbix"),
            &thin,
        )
        .unwrap();
        let model = root.join("Sales.SemanticModel");
        std::fs::create_dir_all(model.join("definition")).unwrap();
        std::fs::write(model.join("definition/model.tmdl"), "model Model\n").unwrap();

        assert_eq!(
            preview_reports(&thin, &[]).unwrap().1,
            std::slice::from_ref(&thin)
        );
        let checked = run(&thin, &[]).unwrap();
        assert_eq!(checked.deps.model.as_deref(), Some(model.as_path()));
        assert_eq!(checked.report_coverage[0].path, thin);

        let embedded = repo.join("samples/Revenue Opportunities.pbix");
        let deps = deps_request(&embedded, &[]).unwrap();
        assert_eq!(deps.model.as_deref(), Some(embedded.as_path()));
        assert!(deps.reports.is_empty());
    }

    #[test]
    fn scan_preserves_the_report_scope_of_a_local_measure_activating_ship_date() {
        let model = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../samples/AdventureWorks Sales.SemanticModel")
            .canonicalize()
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let report = tmp.path().join("Shipping.Report");
        let definition = report.join("definition");
        std::fs::create_dir_all(&definition).unwrap();
        std::fs::write(
            report.join("definition.pbir"),
            serde_json::json!({"datasetReference": {"byPath": {"path": &model}}}).to_string(),
        )
        .unwrap();
        std::fs::write(definition.join("report.json"), "{}").unwrap();
        std::fs::write(definition.join("reportExtensions.json"), serde_json::json!({
            "entities": [{ "measures": [{
                "name": "Shipped revenue",
                "expression": "CALCULATE([Sales Amount], USERELATIONSHIP(Sales[ShipDateKey], 'Date'[DateKey]))"
            }]}]
        }).to_string()).unwrap();

        let analysis = run(&model, std::slice::from_ref(&report)).unwrap();
        let checked = analysis
            .report_coverage
            .iter()
            .find(|r| r.path == report)
            .unwrap();
        let graph = analysis.filter_graph;
        let query = graph.query("Date", "Sales", true).unwrap();
        let ship = query
            .paths()
            .flatten()
            .find(|s| s.target.column == "ShipDateKey")
            .unwrap();
        let from_report: Vec<_> = graph
            .activation_owners(ship)
            .iter()
            .filter(|o| o.report.as_deref() == checked.path.to_str())
            .map(|o| &o.object)
            .collect();
        assert!(
            matches!(from_report.as_slice(), [ripbi_core::ObjectId::ReportMeasure { measure }] if measure.as_str() == "Shipped revenue")
        );
    }

    #[test]
    fn scans_a_project_its_config_names() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../samples")
            .canonicalize()
            .unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();

        let quote = |path: &Path| serde_json::to_string(&path.to_string_lossy()).unwrap();
        std::fs::write(
            root.join("ripbi.toml"),
            format!(
                "target = {}\nreports = [{}]\n",
                quote(&samples.join("AdventureWorks Sales.SemanticModel")),
                quote(&samples)
            ),
        )
        .unwrap();
        let analysis = run_project(root, &AtomicBool::new(false));

        assert!(!analysis.unwrap().output.reports.is_empty());
    }
}
