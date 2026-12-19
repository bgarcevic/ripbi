use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self,
    accesskit::{Role, Toggled},
};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

use crate::{App, Tab};

const MIN_WINDOW: egui::Vec2 = egui::vec2(900.0, 560.0);

fn desktop_harness() -> Harness<'static, App> {
    Harness::builder()
        .with_size(MIN_WINDOW)
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
            crate::styled(ctx);
        })
        .build_eframe(|_| App::default())
}

pub(crate) fn analyze_model(model: &Path) -> Harness<'static, App> {
    let mut harness = desktop_harness();
    harness.state_mut().set_model(model.to_owned());
    harness.run_ok();
    wait_for_reports(&mut harness, "1 report will be checked");
    harness.get_by_label("AdventureWorks Sales.Report");
    harness.get_by_label("Analyze model").click();
    finish_scan(&mut harness);
    harness
}

fn wait_for_reports(harness: &mut Harness<'_, App>, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while harness.query_by_label(label).is_none() {
        assert!(
            Instant::now() < deadline,
            "sample report discovery timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
    harness.run_ok();
}

fn finish_scan(harness: &mut Harness<'_, App>) {
    let deadline = Instant::now() + Duration::from_secs(15);
    harness.step();
    while harness.state().busy() {
        assert!(Instant::now() < deadline, "sample scan timed out");
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
    assert!(
        harness.state().error.is_none(),
        "{:?}",
        harness.state().error
    );
    harness.run_ok();
}

#[test]
fn findings_and_checked_reports_follow_the_last_completed_scan() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../samples")
        .canonicalize()
        .unwrap();
    let model = samples.join("AdventureWorks Sales.SemanticModel");
    let first_report = "AdventureWorks Sales.Report";
    let second_report = "Quarterly review.Report";
    let extra = tempfile::tempdir().unwrap();
    let additional_report = extra.path().join(second_report);
    fs::create_dir_all(additional_report.join("definition")).unwrap();
    fs::write(additional_report.join("definition/report.json"), "{}").unwrap();
    fs::write(
        additional_report.join("definition.pbir"),
        serde_json::json!({"datasetReference": {"byPath": {"path": &model}}}).to_string(),
    )
    .unwrap();

    let mut harness = analyze_model(&model);

    harness.get_by_label_contains(first_report);
    harness.get_by_label("Scan details");
    assert!(harness.query_by_label("Reports to check").is_none());
    assert!(harness.query_by_label("Close details").is_none());
    let finding = &harness.state().analysis.as_ref().unwrap().output.findings[0].id;
    harness.get_by_label(finding).click();
    harness.run_ok();
    harness.get_by_label("Referenced by");
    harness.get_by_label("Close details").click();
    harness.run_ok();
    assert!(harness.query_by_label("Close details").is_none());

    harness.get_by_label("Edit inputs").click();
    harness.run_ok();
    harness.get_by_label("Reports to check");
    harness
        .state_mut()
        .add_reports(vec![samples.join(first_report), additional_report]);
    harness.run_ok();
    harness.get_by_label("Back to results").click();
    harness.run_ok();
    harness.get_by_label_contains("Reports changed");
    harness.get_by_label_contains("Export last scan");
    harness.get_by_label_contains(first_report);
    assert!(harness.query_by_label_contains(second_report).is_none());

    harness.get_by_label("Edit inputs").click();
    harness.run_ok();
    wait_for_reports(&mut harness, "2 reports will be checked");
    harness.get_by_label("Tenant");
    harness.get_by_label("Reports changed. Analyze again to update your results.");
    harness.get_by_label("Analyze again").click();
    finish_scan(&mut harness);
    assert!(harness.query_by_label_contains("Reports changed").is_none());
    assert!(harness.query_by_label("Reports to check").is_none());
    harness.get_by_label_contains(first_report);
    harness.get_by_label_contains(second_report);
    harness.get_by_label("Scan details").click();
    harness.run_ok();
    harness.get_by_label("Reports checked (2)");
    for path in &harness.state().analysis.as_ref().unwrap().output.reports {
        harness.get_by_label(path);
    }
}

#[test]
fn sidebar_keeps_scan_context_visible_across_results_views() {
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
    let mut harness = analyze_model(&model);
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, MIN_WINDOW);
    let destinations = [
        Tab::Unused,
        Tab::Cleanup,
        Tab::Broken,
        Tab::Dates,
        Tab::Coverage,
        Tab::Inventory,
        Tab::Search,
        Tab::Lineage,
        Tab::FilterPaths,
    ];

    for destination in destinations {
        let title = destination.title();
        let button = harness.get_by_role_and_label(Role::Button, title);
        assert!(viewport.contains_rect(button.rect()), "{title} is clipped");
        button.click();
        harness.run_ok();
        harness.get_by_role_and_label(Role::Heading, title);
        if destination == Tab::Search {
            harness.get_by_role_and_label(Role::ComboBox, "Expression search scope");
        }
        for label in ["AdventureWorks Sales", "AdventureWorks Sales.Report"] {
            let rect = harness.get_by_label(label).rect();
            assert!(
                viewport.contains_rect(rect),
                "{label} is clipped on {title}"
            );
        }
    }

    harness.get_by_label("Edit inputs").click();
    harness.run_ok();
    harness.get_by_label("Reports to check");
    for destination in destinations {
        assert!(
            harness
                .query_by_role_and_label(Role::Button, destination.title())
                .is_none(),
            "The sidebar still shows {} while editing inputs",
            destination.title()
        );
    }
    harness.get_by_label("Back to results").click();
    harness.run_ok();
    assert!(harness.query_by_label("Reports to check").is_none());
    let restored = harness.get_by_role_and_label(Role::Button, "Filter paths");
    assert_eq!(restored.accesskit_node().toggled(), Some(Toggled::True));
    harness.get_by_role_and_label(Role::Heading, "Filter paths");
}

#[test]
fn broken_references_show_where_each_binding_or_expression_is_defined() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/ripbi-cli/tests/fixtures")
        .canonicalize()
        .unwrap();
    let project = fixtures.join("broken-visual-pbip");
    let extra = tempfile::tempdir().unwrap();
    let report = extra.path().join("Quarterly.Report");
    fs::create_dir_all(report.join("definition")).unwrap();
    fs::write(report.join("definition/report.json"), "{}").unwrap();
    fs::write(
        report.join("definition.pbir"),
        serde_json::json!({"datasetReference":{"byPath":{"path":project.join("Broken.SemanticModel")}}}).to_string(),
    )
    .unwrap();
    fs::write(
        report.join("definition/reportExtensions.json"),
        r#"{"entities":[{"name":"Sales","measures":[{"name":"Quarter target","expression":"SUM('Sales'[MissingTarget])"}]}]}"#,
    )
    .unwrap();

    let mut harness = desktop_harness();
    harness.set_size(egui::vec2(1100.0, 1150.0));
    harness.state_mut().set_model(project.join("Broken.Report"));
    harness
        .state_mut()
        .add_reports(vec![report, fixtures.join("rdl/Invoice.rdl")]);
    wait_for_reports(&mut harness, "3 reports will be checked");
    harness.get_by_label("Analyze model").click();
    finish_scan(&mut harness);
    harness
        .get_by_role_and_label(Role::Button, "Broken references")
        .click();
    harness.run_ok();

    for hint in [
        "field not found in the model",
        "field well 'Values'",
        "card visual 'Colors sold' (id 'V2') on page 'Overview' (id 'P1')",
        "card visual 'V3' on page 'Overview'",
        "bound artifact 'Sales'[Broken Total] has a DAX error",
        "'Sales'[Nope]",
        "Sales.tmdl:12",
        "report measure 'Quarter target'",
        "'Sales'[MissingTarget]",
        "reportExtensions.json",
        "field not found in the report dataset",
        "FilterValue of InvoiceRows",
        "Invoice.rdl:22",
    ] {
        assert!(
            harness.query_all_by_label_contains(hint).next().is_some(),
            "missing location or reason: {hint}"
        );
    }

    // The scan header also lists the checked reports. Verify ownership in the
    // finding itself, where someone following a broken reference needs it.
    let visual = harness.get_by_label("'Sales'[Color]").rect();
    let visual_site = harness
        .get_by_label_contains("card visual 'Colors sold'")
        .rect();
    assert!(harness.query_all_by_label("Broken.Report").any(|name| {
        let y = name.rect().center().y;
        visual.bottom() <= y && y < visual_site.top()
    }));
    let local_measure = harness
        .get_by_label("report measure 'Quarter target'")
        .rect();
    let definition = harness
        .get_by_label_contains("reportExtensions.json")
        .rect();
    assert!(harness.query_all_by_label("Quarterly.Report").any(|name| {
        let y = name.rect().center().y;
        local_measure.bottom() <= y && y < definition.top()
    }));

    let inherited_site = "card visual 'V3' on page 'Overview'";
    assert_eq!(
        harness.query_all_by_label_contains(inherited_site).count(),
        1
    );
    harness.get_by_label("Report locations (1)").click();
    harness.run_ok();
    assert_eq!(
        harness.query_all_by_label_contains(inherited_site).count(),
        2
    );
}

#[test]
fn unused_table_keeps_its_members_together_and_search_reveals_them() {
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
    let mut harness = analyze_model(&model);
    harness.set_size(egui::vec2(1150.0, 900.0));
    harness.run_ok();
    let findings = &harness.state().analysis.as_ref().unwrap().output.findings;
    let indices: Vec<_> = (0..findings.len()).collect();
    let unused_tables = &harness.state().analysis.as_ref().unwrap().unused_tables;
    let rows = crate::grouped_findings(findings, unused_tables, &indices, &Default::default());
    harness.get_by_label("Unused tables · 1");
    let active_count = findings
        .iter()
        .filter(|f| f.table.as_ref().is_some_and(|t| !unused_tables.contains(t)))
        .count();
    harness.get_by_label(&format!("Unused objects in active tables · {active_count}"));
    harness.get_by_label("Collapse Customer");
    harness.get_by_label_contains("5 of 7 columns · 1 of 1 hierarchy");
    harness.get_by_label("'Customer'[City]");
    harness.get_by_label("Unused table");
    let mut displayed: Vec<_> = rows.iter().filter_map(|row| row.index).collect();
    displayed.sort_unstable();
    assert_eq!(displayed, indices);
    let name = "Time Intelligence";
    let header = rows
        .iter()
        .position(|row| row.group.is_some_and(|t| t.as_str() == name))
        .unwrap();
    let group = &rows[header];
    let table = &findings[group.index.unwrap()];
    assert_eq!(table.kind, "table");
    let members = &rows[header + 1..][..group.members];
    assert!(
        members
            .iter()
            .all(|row| row.child && findings[row.index.unwrap()].table == table.table)
    );
    let column = members
        .iter()
        .map(|row| &findings[row.index.unwrap()])
        .find(|f| f.kind == "column")
        .unwrap()
        .id
        .clone();
    let table_id = table.id.clone();
    assert!(harness.query_by_label(&column).is_none());
    harness.get_by_label("Expand Time Intelligence").click();
    harness.run_ok();
    let parent = harness.get_by_label(&table_id).rect();
    let child = harness.get_by_label(&column).rect();
    assert!(parent.left() < child.left() && parent.bottom() < child.top());
    harness.get_by_label("Collapse Time Intelligence").click();
    harness.run_ok();
    assert!(harness.query_by_label(&column).is_none());
    assert!(harness.state().unused.selected.is_none());
    harness.get_by_label("Collapse Customer").click();
    harness.run_ok();
    assert!(harness.query_by_label("'Customer'[City]").is_none());
    let search = harness.get_by_label("Find an object or table");
    search.focus();
    search.type_text(&column);
    harness.run_ok();
    harness.get_by_label("1 matching object");
    harness.get_by_label("1 unused");
    harness.get_by_label("Unused table");
    harness.get_by_label(&column).click();
    harness.run_ok();
    assert!(harness.state().unused.selected.is_some());
}

#[test]
fn largest_first_keeps_unknown_sizes_last_and_preserves_selection() {
    use ripbi_app::output::UnusedStorage;
    use ripbi_core::{SizeBasis, StorageStats};

    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
    let mut harness = analyze_model(&model);
    let output = &mut harness.state_mut().analysis.as_mut().unwrap().output;
    output.findings.truncate(3);
    for finding in &mut output.findings {
        finding.storage = None;
    }
    output.unused_storage = None;
    harness.run_ok();
    assert!(harness.query_by_label("Largest first").is_none());
    assert!(harness.query_by_label("Unused storage").is_none());
    let output = &mut harness.state_mut().analysis.as_mut().unwrap().output;
    output.model_bytes = Some(4096);
    output.unused_storage = Some(UnusedStorage {
        bytes: 2048,
        objects: 2,
        lower_bound: true,
        in_memory: false,
    });
    output.findings[1].storage = Some(StorageStats {
        bytes: Some(0),
        ..Default::default()
    });
    output.findings[2].storage = Some(StorageStats {
        bytes: Some(2048),
        basis: SizeBasis::LowerBound,
        ..Default::default()
    });
    let ids: Vec<_> = output.findings.iter().map(|f| f.id.clone()).collect();
    harness.run_ok();
    harness.get_by_label("at least 2.0 KB of 4.0 KB on disk");
    harness.get_by_label("≥ 2.0 KB");
    harness.get_by_label(&ids[2]).click();
    harness.run_ok();
    harness.get_by_label("Largest first").click();
    harness.run_ok();
    assert_eq!(harness.state().unused.selected, Some(2));
    let row_top = |id: &str| harness.get_by_role_and_label(Role::Button, id).rect().top();
    assert!(row_top(&ids[2]) < row_top(&ids[1]));
    assert!(row_top(&ids[1]) < row_top(&ids[0]));
}

#[test]
fn comparison_and_evidence_edits_take_effect_on_the_next_scan() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../samples")
        .canonicalize()
        .unwrap();
    let mut harness = analyze_model(&samples.join("AdventureWorks Sales.pbip"));
    harness.set_size(egui::vec2(1000.0, 900.0));
    harness.run_ok();
    harness.get_by_label("Edit inputs").click();
    harness.run_ok();
    wait_for_reports(&mut harness, "1 report will be checked");
    harness.get_by_label("Comparison and evidence").click();
    harness.run_ok();
    harness.get_by_label("Choose baseline…");
    harness.get_by_label("Choose storage file…");
    harness.get_by_label("Choose query log…");
    assert!(!harness.state().scan_options.ignore_keep);
    harness
        .get_by_label("Ignore ripbi_keep annotations")
        .click();
    harness.run_ok();
    harness
        .get_by_label("Disable external storage statistics")
        .click();
    harness.run_ok();
    assert_eq!(
        harness.state().scan_options.stats_from.as_deref(),
        Some(Path::new("none"))
    );
    let log_dir = tempfile::tempdir().unwrap();
    let query_log = log_dir.path().join("queries.csv");
    fs::write(&query_log, "EventText\nEVALUATE VALUES('Customer'[City])\n").unwrap();
    let options = &mut harness.state_mut().scan_options;
    options.compare_root = Some(samples);
    options.queries_from = Some(query_log);
    harness.run_ok();
    harness.get_by_label("Back to results").click();
    harness.run_ok();
    harness.get_by_label_contains("Scan inputs changed");
    harness.get_by_label("Export last scan");
    let previous = harness.state().analysis.as_ref().unwrap();
    assert!(!previous.options.ignore_keep);
    assert!(previous.output.compare.is_none());
    assert!(previous.unused_ids().contains("'Customer'[City]"));

    harness.get_by_label("Analyze again").click();
    finish_scan(&mut harness);
    let last = harness.state().analysis.as_ref().unwrap();
    assert!(last.options.ignore_keep);
    assert_eq!(last.output.reported(), 0);
    assert!(last.output.compare.as_ref().unwrap().existing > 0);
    assert!(last.output.queried > 0);
    assert!(!last.unused_ids().contains("'Customer'[City]"));
    assert_eq!(last.options.stats_from.as_deref(), Some(Path::new("none")));
    harness
        .get_by_label_contains("0 new findings · 0 fixed")
        .click();
    harness.run_ok();
    harness.get_by_label_contains("Baseline folder · ");
    assert!(harness.query_by_label("Export last scan").is_none());
}

#[test]
fn analyzing_from_lint_uses_the_selected_comparison_and_evidence() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../samples")
        .canonicalize()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("queries.csv");
    fs::write(&log, "EventText\nEVALUATE VALUES('Customer'[City])\n").unwrap();
    let mut harness = desktop_harness();
    let app = harness.state_mut();
    app.set_model(samples.join("AdventureWorks Sales.Report"));
    app.scan_options.compare_root = Some(samples);
    app.scan_options.queries_from = Some(log);
    harness.run_ok();
    harness.get_by_label("Lint project").click();
    harness.step();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let analyze = harness.get_by_role_and_label(Role::Button, "Analyze model");
        if harness.query_by_label("Rules").is_some() && !analyze.accesskit_node().is_disabled() {
            analyze.click();
            break;
        }
        assert!(Instant::now() < deadline, "analysis unavailable from lint");
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
    finish_scan(&mut harness);
    let output = &harness.state().analysis.as_ref().unwrap().output;
    assert!(output.compare.as_ref().unwrap().existing > 0);
    assert!(output.queried > 0);
    harness.get_by_role_and_label(Role::Button, "Lint").click();
    harness.run_ok();
    harness.get_by_label("Rules");
}

#[test]
fn comparison_discloses_fixed_and_unverified_findings_and_parse_uncertainty() {
    use ripbi_app::compare::{Coverage, Entry};
    use ripbi_app::output::{CompareOut, SkipNoticeOut};

    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
    let mut harness = analyze_model(&model);
    let scan = &mut harness.state_mut().analysis.as_mut().unwrap().output;
    scan.compare = Some(CompareOut {
        root: "baseline".into(),
        label: "baseline".into(),
        coverage: Coverage::Skipped,
        coverage_detail: Some("Only stub reports found".into()),
        impact: None,
        existing: 0,
        fixed: vec![Entry::broken_visual(
            "Sales[Status]",
            "field_not_found",
            "chart filter",
        )],
        unverified: vec![Entry::unused("measure", "Sales[Total]")],
    });
    scan.skips.push(SkipNoticeOut {
        path: "model.tmdl".into(),
        location: None,
        kind: "unknown_object",
        detail: "Unknown model object".into(),
    });
    harness.run_ok();
    harness.get_by_label_contains("Unverified usage findings · 1");
    harness
        .get_by_label_contains("1 fixed · 0 existing in baseline")
        .click();
    harness.run_ok();
    harness.get_by_label("Only stub reports found");
    harness.get_by_label_contains("Some findings may appear fixed");
    harness.get_by_label_contains("Fixed · broken visual · Sales[Status]");
    harness.get_by_label("Unverified · measure · Sales[Total]");
}

#[test]
fn workspace_coverage_keeps_uncertain_fields_and_long_item_names_readable() {
    use ripbi_app::manifest::{Analysis, Artifact, Status};
    use ripbi_core::{ObjectId, consumer::Field};

    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
    let mut harness = analyze_model(&model);
    let size = egui::vec2(900.0, 1100.0);
    harness.set_size(size);
    let name = "Monthly revenue forecasting notebook ".repeat(4);
    let output = &mut harness.state_mut().analysis.as_mut().unwrap().output;
    let id = ObjectId::Measure {
        table: "Sales".into(),
        measure: "Sales MTD".into(),
    };
    output.possibly_used.push(id.clone());
    output.consumer_coverage = Some(Analysis {
        artifacts: vec![Artifact {
            kind: "Notebook".into(),
            name: name.clone(),
            discovery: "inventory".into(),
            status: Status::Unresolved,
            reason: Some("Dynamic target".into()),
            fields: vec![Field::from_id(&id, true, "Notebook".into()).unwrap()],
            ..Default::default()
        }],
        ..Default::default()
    });
    harness.run_ok();
    harness
        .get_by_role_and_label(Role::Button, "Scan coverage")
        .click();
    harness.run_ok();
    harness.get_by_label("Possibly used by workspace consumers (1)");
    harness.get_by_label("Workspace consumers · incomplete");
    let item = harness.get_by_label_contains(&name);
    assert!(item.rect().right() <= size.x, "workspace item is clipped");
    item.click();
    harness.run_ok();
    harness.get_by_label("Dynamic target");
    harness.get_by_label("'Sales'[Sales MTD] · possible");
}

#[test]
fn coverage_shows_the_charts_reports_notices_and_logs_without_scan_details() {
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
    let mut harness = analyze_model(&model);
    // Include the end of the coverage page when comparing the section order.
    harness.set_size(egui::vec2(1000.0, 1000.0));
    let analysis = harness.state_mut().analysis.as_mut().unwrap();
    let expected_log = analysis.log[0].clone();
    analysis
        .output
        .skips
        .push(ripbi_app::output::SkipNoticeOut {
            path: "report.json".into(),
            location: None,
            kind: "unknown_object",
            detail: "Coverage test notice".into(),
        });
    harness.run_ok();
    harness.get_by_label("Scan details").click();
    harness.run_ok();
    harness
        .get_by_role_and_label(Role::Button, "Scan coverage")
        .click();
    harness.run_ok();
    assert!(harness.query_by_label("Scan details").is_none());
    let mut bottom = harness.get_by_label("Usage at a glance").rect().bottom();
    for label in [
        "Reports checked (1)",
        "AdventureWorks Sales.Report · 1 page · 17 visuals",
        "Coverage test notice",
        "Discovery & configuration log",
        &expected_log,
    ] {
        let rect = harness.get_by_label(label).rect();
        assert!(rect.top() >= bottom, "{label} appeared out of order");
        bottom = rect.bottom();
    }

    harness.get_by_label("Overview · 17 visuals").click();
    harness.run_ok();
    harness.get_by_label_contains("Product details");
    assert!(harness.query_all_by_label("shape").next().is_some());
}

#[test]
fn cleanup_filters_and_retains_a_choice_without_editing_the_sample() {
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
    let mut harness = analyze_model(&model);
    harness
        .get_by_role_and_label(Role::Button, "Cleanup preview")
        .click();
    harness.run_ok();
    let filter = harness.get_by_role_and_label(Role::TextInput, "Filter candidates");
    filter.focus();
    filter.type_text("Sales MTD");
    harness.run_ok();
    harness.get_by_label("'Sales'[Sales MTD]");
    harness.get_by_label("Remove").click();
    harness.run_ok();
    harness.get_by_label("1 to remove · 0 to keep");
    harness.get_by_label("Keep").click();
    harness.run_ok();
    let reason = harness.get_by_role_and_label(Role::TextInput, "Reason for keeping");
    reason.focus();
    reason.type_text("Finance");
    harness.run_ok();
    harness.get_by_label("0 to remove · 1 to keep");
    harness.get_by_label("Clear selection").click();
    harness.run_ok();
    harness.get_by_label("0 to remove · 0 to keep");
}

#[test]
#[ignore = "uses the installed tomix CLI with batch removal and annotation support"]
fn cleanup_previews_kept_dependencies_and_discards_the_copy() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples");
    let table = samples.join("AdventureWorks Sales.SemanticModel/definition/tables/Sales.tmdl");
    let original = fs::read(&table).unwrap();
    let mut harness = analyze_model(&samples.join("AdventureWorks Sales.pbip"));
    harness
        .get_by_role_and_label(Role::Button, "Cleanup preview")
        .click();
    harness.run_ok();
    for (query, action) in [("Sales MTD", "Remove"), ("Order Quantity]", "Keep")] {
        let filter = harness.get_by_role_and_label(Role::TextInput, "Filter candidates");
        filter.focus();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        filter.type_text(query);
        harness.run_ok();
        harness.get_by_label(action).click();
        harness.run_ok();
    }
    let reason = harness.get_by_role_and_label(Role::TextInput, "Reason for keeping");
    reason.focus();
    reason.type_text("Finance");
    harness.run_ok();
    harness.get_by_label("1 to remove · 1 to keep");
    harness.get_by_label("Preview changes").click();
    let deadline = Instant::now() + Duration::from_secs(30);
    while harness.query_by_label("Discard preview").is_none() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the tomix preview"
        );
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
    harness.run_ok();
    harness.get_by_label("1 report · 1 removal · 0 new broken references · coverage gaps 0 → 0");
    harness.get_by_label("Keep 'Sales'[Order Quantity] · Finance");
    harness.get_by_label("Retained · 'Sales'[Order Quantity (base)]");
    harness.get_by_label("Remove · 'Sales'[Sales MTD]");
    harness.get_by_label("Export patch…");
    harness.get_by_label("Export project copy…");
    harness.get_by_label("Discard preview").click();
    harness.run_ok();
    harness.get_by_label("0 to remove · 0 to keep");
    assert_eq!(fs::read(table).unwrap(), original);
}
