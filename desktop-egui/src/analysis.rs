//! Desktop adapter over `ripbi_app::scan`: the same pipeline `ripbi scan`
//! runs, called with typed inputs and returning typed results. Notes the scan
//! makes along the way are collected for the coverage tab.

use std::path::{Path, PathBuf};

use ripbi_app::ScanError;
use ripbi_app::deps::DepsRequest;
use ripbi_app::filter_paths::FilterGraph;
use ripbi_app::output::ScanOutput;
use ripbi_app::scan::{self, Note, NoteLevel, Observer, Scan, ScanRequest, Target};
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

#[derive(Debug)]
pub struct Analysis {
    pub output: ScanOutput,
    pub filter_graph: std::sync::Arc<FilterGraph>,
    pub report_coverage: Vec<ReportCoverage>,
    /// The pairing header and every note, in the order the scan made them.
    pub log: Vec<String>,
    /// The same target as a `ripbi deps` request, for the lineage view.
    pub deps: DepsRequest,
}

impl Analysis {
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
struct ScanDetails {
    log: Vec<String>,
    reports: Vec<(ReportCoverage, Vec<ReportMeasure>)>,
}

impl Observer for ScanDetails {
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

pub fn run(model: &Path, reports: &[PathBuf]) -> Result<Analysis, String> {
    let deps = deps_request(model, reports)?;
    scan_with(scan_request(&deps), deps)
}

fn scan_request(deps: &DepsRequest) -> ScanRequest {
    ScanRequest {
        cwd: deps.cwd.clone(),
        model: deps.model.clone(),
        reports: deps.reports.clone(),
        ..request()
    }
}

pub fn preview_reports(model: &Path, reports: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let deps = deps_request(model, reports)?;
    scan::preview_reports(&scan_request(&deps)).map_err(|error| error.to_string())
}

/// The `ripbi deps` target matching [`run`]'s scan, for the lineage view.
pub fn deps_request(model: &Path, reports: &[PathBuf]) -> Result<DepsRequest, String> {
    if !model.is_absolute() || !model.exists() {
        return Err("Select an existing model using its full path.".into());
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
    Ok(DepsRequest {
        cwd: cwd.to_path_buf(),
        model: Some(model.to_path_buf()),
        reports: reports.to_vec(),
        no_input: true,
        ..DepsRequest::default()
    })
}

/// A bare `ripbi scan` inside `root`: its `ripbi.toml` names the model and
/// reports, as in a fetched project.
pub fn run_project(root: &Path) -> Result<Analysis, String> {
    scan_with(
        ScanRequest {
            cwd: root.to_path_buf(),
            ..request()
        },
        DepsRequest {
            cwd: root.to_path_buf(),
            no_input: true,
            ..DepsRequest::default()
        },
    )
}

fn request() -> ScanRequest {
    ScanRequest {
        no_input: true,
        verbose: true,
        with_tables: true,
        ..ScanRequest::default()
    }
}

fn scan_with(request: ScanRequest, deps: DepsRequest) -> Result<Analysis, String> {
    let mut details = ScanDetails::default();
    let scanned = scan::run(&request, &mut details).map_err(|error| error.to_string())?;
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
                filter_graph: graph.into(),
                report_coverage,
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
        let root = std::env::temp_dir().join(format!("ripbi-egui-project-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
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
        let analysis = run_project(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!analysis.unwrap().output.reports.is_empty());
    }
}
