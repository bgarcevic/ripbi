use std::{fs, path::Path};

use ripbi_app::{
    Observer, ScanError,
    discover::Candidate,
    lint::{self, IgnoreScope, LintRequest, Severity},
};
use tempfile::tempdir;

const DEBUG: &str = "EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS";

fn request(cwd: &Path) -> LintRequest {
    LintRequest {
        cwd: cwd.into(),
        no_user_config: true,
        no_input: true,
        strict: true,
        fail_on: Some(Severity::Info),
        ..Default::default()
    }
}

fn thin_project(root: &Path, name: &str) {
    fs::write(root.join(format!("{name}.pbip")), "{}").unwrap();
    let report = root.join(format!("{name}.Report/definition"));
    let page = report.join("pages/Tip");
    fs::create_dir_all(&page).unwrap();
    fs::write(report.join("report.json"), "{}").unwrap();
    fs::write(page.join("page.json"), r#"{"name":"Tip","type":"Tooltip"}"#).unwrap();
}

#[test]
fn thin_discovery_keeps_the_sole_or_interactively_selected_project() {
    let dir = tempdir().unwrap();
    let cwd = dir.path();
    thin_project(cwd, "First");
    let mut req = request(cwd);
    let discovered = lint::run(&req, &mut ()).unwrap();
    assert!(discovered.model.is_none());
    assert_eq!(discovered.reports, [cwd.join("First.Report")]);
    assert_eq!(discovered.findings[0].owner, "Tip");

    thin_project(cwd, "Second");
    assert!(lint::run(&req, &mut ()).is_err());
    struct PickSecond;
    impl Observer for PickSecond {
        fn pick(&mut self, _: &Path, rows: &[Candidate]) -> Result<Option<usize>, ScanError> {
            Ok(rows.iter().position(|c| c.label == "Second"))
        }
    }
    req.no_input = false;
    let selected = lint::run(&req, &mut PickSecond).unwrap();
    assert_eq!(selected.reports, [cwd.join("Second.Report")]);
    assert_eq!(
        selected.findings[0].rule_id,
        "HIDE_TOOLTIP_DRILLTROUGH_PAGES"
    );
}

#[test]
fn model_ignores_follow_bare_tmdl_folders_across_both_input_forms() {
    let dir = tempdir().unwrap();
    let names = ["sales", "other-sales"];
    for name in names {
        let model = dir.path().join(name);
        fs::create_dir_all(model.join("tables")).unwrap();
        fs::write(model.join("model.tmdl"), "model Sales\n\tref table Sales\n").unwrap();
        fs::write(
            model.join("tables/Sales.tmdl"),
            "table Sales\n\tmeasure Debug = EVALUATEANDLOG(1)\n\t\tformatString: 0\n",
        )
        .unwrap();
    }
    let sales = dir.path().join("sales");
    let mut req = request(dir.path());
    req.model = Some(sales.clone());
    let scope = IgnoreScope::Model(sales.clone());
    assert_eq!(lint::run(&req, &mut ()).unwrap().exit_code(), 1);
    assert_eq!(
        lint::set_ignore(&req, DEBUG, &scope, true).unwrap(),
        dir.path().join("ripbi.toml")
    );
    assert!(!sales.join("ripbi.toml").exists());
    let by_model = lint::run(&req, &mut ()).unwrap();
    assert_eq!(by_model.suppressed, 1);
    assert_eq!(by_model.exit_code(), 0);
    req.path = req.model.take();
    let by_path = lint::run(&req, &mut ()).unwrap();
    assert_eq!(by_path.suppressed, 1);
    assert_eq!(by_path.exit_code(), 0);
    req.path = Some(dir.path().join("other-sales"));
    assert_eq!(lint::run(&req, &mut ()).unwrap().exit_code(), 1);
}

#[test]
fn strict_coverage_distinguishes_an_unknown_page_property_from_an_unreadable_visual() {
    let dir = tempdir().unwrap();
    let cwd = dir.path();
    thin_project(cwd, "Thin");
    let page = cwd.join("Thin.Report/definition/pages/Tip");
    fs::write(
        page.join("page.json"),
        r#"{"name":"Tip","type":"Tooltip","visibility":"FutureMode"}"#,
    )
    .unwrap();
    let req = request(cwd);
    let budget = "RIPBI_REPORT_PAGE_BUDGET";
    let hidden = "HIDE_TOOLTIP_DRILLTROUGH_PAGES";
    lint::set_rule_options(&req, budget, Some(true), None, Some(100)).unwrap();
    let result = lint::run(&req, &mut ()).unwrap();
    assert_eq!(result.exit_code(), 2);
    let budget_row = result
        .coverage
        .iter()
        .find(|r| r.rule_id == budget)
        .unwrap();
    assert_eq!(budget_row.status, lint::CoverageStatus::Evaluated);
    assert_eq!((budget_row.checked, budget_row.unknown), (1, 0));
    let hidden_row = result
        .coverage
        .iter()
        .find(|r| r.rule_id == hidden)
        .unwrap();
    assert_eq!(hidden_row.status, lint::CoverageStatus::Incomplete);
    assert_eq!(hidden_row.unknown, 1);
    assert!(
        result
            .notices
            .iter()
            .any(|n| n.kind == "malformed_value" && n.location.as_deref() == Some("/visibility"))
    );

    lint::set_rule_options(&req, hidden, Some(false), None, None).unwrap();
    assert_eq!(lint::run(&req, &mut ()).unwrap().exit_code(), 0);
    let visual = page.join("visuals/Corrupt");
    fs::create_dir_all(&visual).unwrap();
    fs::write(visual.join("visual.json"), "{").unwrap();
    let incomplete = lint::run(&req, &mut ()).unwrap();
    assert_eq!(incomplete.exit_code(), 2);
    let coverage = |id| {
        incomplete
            .coverage
            .iter()
            .find(|row| row.rule_id == id)
            .unwrap()
    };
    let visuals = coverage("REMOVE_UNUSED_CUSTOM_VISUALS");
    assert_eq!(visuals.unknown, 1);
    assert_eq!(visuals.status, lint::CoverageStatus::Incomplete);
    let measures = coverage("AVOID_DUPLICATE_MEASURES");
    assert_eq!(measures.unknown, 0);
    assert_eq!(measures.status, lint::CoverageStatus::Evaluated);
}

#[test]
fn explicitly_selected_rdl_uses_project_rules_and_only_selected_reports() {
    let dir = tempdir().unwrap();
    let cwd = dir.path();
    let first = cwd.join("Invoices.rdl");
    let second = cwd.join("Orders.rdl");
    for path in [&first, &second] {
        fs::write(path, "<Report/>").unwrap();
    }
    thin_project(cwd, "Unrelated");
    fs::write(
        cwd.join("ripbi.toml"),
        "target = 'Unrelated.pbip'\nreports = ['Unrelated.Report']\n[lint]\nprofile = 'minimal'\n",
    )
    .unwrap();
    let mut req = request(cwd);
    req.path = Some("Invoices.rdl".into());
    let out = lint::run(&req, &mut ()).unwrap();
    assert!(out.model.is_none());
    assert_eq!(out.profile, lint::Profile::Minimal);
    assert_eq!(out.reports, std::slice::from_ref(&first));

    req.reports.push("Orders.rdl".into());
    let out = lint::run(&req, &mut ()).unwrap();
    assert_eq!(out.reports, [first, second]);
}

#[test]
fn a_standalone_workbook_and_a_thin_report_keep_separate_coverage() {
    let dir = tempdir().unwrap();
    let workbook = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ripbi-core/tests/fixtures/xlsx/olap-pivot-pbiazure-fields.xlsx")
        .canonicalize()
        .unwrap();
    let mut req = request(dir.path());
    req.path = Some(workbook);
    let workbook_only = lint::run(&req, &mut ()).unwrap();
    assert_eq!(workbook_only.exit_code(), 0);
    assert!(workbook_only.model.is_none());
    assert_eq!(workbook_only.coverage[0].artifact_kind, "workbook");
    assert_eq!(
        workbook_only.coverage[0].status,
        lint::CoverageStatus::Inapplicable
    );
    thin_project(dir.path(), "Thin");
    req.reports.push(dir.path().join("Thin.Report"));
    let combined = lint::run(&req, &mut ()).unwrap();
    assert_eq!(combined.exit_code(), 1);
    assert_eq!(combined.reports.len(), 2);
    assert_eq!(combined.findings.len(), 1);
    assert_eq!(combined.findings[0].owner, "Tip");
}
