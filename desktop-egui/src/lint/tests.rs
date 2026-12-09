use super::*;
use eframe::egui::accesskit::{Role, Toggled};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use std::{
    fs,
    time::{Duration, Instant},
};

fn thin_report(root: &Path) -> PathBuf {
    let report = root.join("Help.Report");
    let page = report.join("definition/pages/Tip");
    fs::create_dir_all(&page).unwrap();
    fs::write(report.join("definition.pbir"), r#"{"version":"4.0","datasetReference":{"byConnection":{"connectionString":"Data Source=powerbi://remote;Initial Catalog=Remote"}}}"#).unwrap();
    fs::write(report.join("definition/report.json"), "{}").unwrap();
    fs::write(
        page.join("page.json"),
        r#"{"name":"Tip","displayName":"Help tooltip","type":"Tooltip"}"#,
    )
    .unwrap();
    report
}

fn run_from_setup(target: PathBuf, fail_on: Option<Severity>) -> Harness<'static, App> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_eframe(|_| App::default());
    harness.state_mut().set_model(target);
    harness.state_mut().lint.no_user_config = true;
    harness.state_mut().lint.fail_on = fail_on;
    harness.run_ok();
    // The discovery preview can move the action row between pointer press and release.
    let deadline = Instant::now() + Duration::from_secs(15);
    while harness.query_by_label("Finding reports…").is_some() {
        assert!(Instant::now() < deadline, "report discovery did not finish");
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
    harness.get_by_label("Lint project").click();
    harness.step();
    finish_lint(&mut harness);
    harness
}

fn finish_lint(harness: &mut Harness<'_, App>) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while harness.state().lint.job.is_some() {
        assert!(Instant::now() < deadline, "lint worker did not finish");
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
    harness.run_ok();
}

fn open_input_picker(harness: &mut Harness<'_, App>) {
    harness
        .get_by_role_and_label(Role::ComboBox, "Model or report")
        .click();
    harness.run();
}

fn toggle_findings_inputs(harness: &mut Harness<'_, App>, options: &[&str]) {
    open_input_picker(harness);
    for option in options {
        harness
            .get_by_role(Role::ListBox)
            .get_by_label(option)
            .click();
        harness.run();
    }
    harness.key_press(egui::Key::Escape);
    harness.run_ok();
}

#[test]
fn report_picker_search_keeps_selections_across_queries_and_sections() {
    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("Sales.bim");
    fs::write(&model, r#"{"model":{"tables":[]}}"#).unwrap();
    let long_name =
        "Driftøkonomi for medarbejdere med flere aktive ansættelser gennem regnskabsåret";
    let reports: Vec<_> = (1..=34)
        .map(|n| format!("Report {n:02}"))
        .chain(["Den Gode Drift", "Driftsdashboard", long_name].map(str::to_owned))
        .map(|name| format!("Reports/{name}.Report"))
        .collect();
    for path in &reports {
        let report = dir.path().join(path);
        fs::create_dir_all(report.join("definition")).unwrap();
        fs::write(
            report.join("definition.pbir"),
            r#"{"version":"4.0","datasetReference":{"byPath":{"path":"../../Sales.bim"}}}"#,
        )
        .unwrap();
        fs::write(report.join("definition/report.json"), "{}").unwrap();
    }
    fs::write(
        dir.path().join("ripbi.toml"),
        format!("reports = {}\n", serde_json::to_string(&reports).unwrap()),
    )
    .unwrap();
    let mut harness = run_from_setup(model, None);
    let size = egui::vec2(900.0, 560.0);
    harness.set_size(size).run_ok();
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    assert_eq!(
        harness.state().lint.result.as_ref().unwrap().reports.len(),
        37
    );
    let search = "Search models and reports";
    let matched_report = format!("Report · {long_name}");
    let model_option = "Semantic model · Sales";
    open_input_picker(&mut harness);
    let input = harness.get_by_role_and_label(Role::TextInput, search);
    assert!(input.is_focused());
    let replace_query = |harness: &mut Harness<'_, App>, text: &str| {
        let input = harness.get_by_role_and_label(Role::TextInput, search);
        input.focus();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        input.type_text(text);
        harness.run();
    };
    for narrow in ["drifts", "no matches"] {
        replace_query(&mut harness, narrow);
        replace_query(&mut harness, "dri");
        for name in ["Den Gode Drift", "Driftsdashboard", long_name] {
            let label = format!("Report · {name}");
            // AccessKit retains rows outside the scroll clip. Check what is actually painted.
            let (clip, text) = harness
                .output()
                .shapes
                .iter()
                .find_map(|entry| {
                    let egui::Shape::Text(text) = &entry.shape else {
                        return None;
                    };
                    (text.galley.text() == label).then(|| {
                        (
                            entry.clip_rect,
                            entry.transform_after_tessellation * text.visual_bounding_rect(),
                        )
                    })
                })
                .unwrap_or_else(|| {
                    panic!("{label} was not painted after changing {narrow} to dri")
                });
            assert!(
                clip.contains_rect(text),
                "{label} text {text:?} is clipped by {clip:?}"
            );
        }
    }
    replace_query(&mut harness, "ØKo");
    let options = harness.get_by_role(Role::ListBox);
    assert!(options.query_by_label(model_option).is_none());
    let matched = options.get_by_label(&matched_report);
    for (name, rect) in [
        (
            "search",
            harness
                .get_by_role_and_label(Role::TextInput, search)
                .rect(),
        ),
        (
            "reset",
            options.get_by_label("All models and reports").rect(),
        ),
        ("matching report", matched.rect()),
    ] {
        assert!(viewport.contains_rect(rect), "{name} is clipped: {rect:?}");
    }
    replace_query(&mut harness, "dri");
    harness
        .get_by_role(Role::ListBox)
        .get_by_label(&matched_report)
        .click();
    harness.run();
    replace_query(&mut harness, "sal");
    let options = harness.get_by_role(Role::ListBox);
    assert!(options.query_by_label(&matched_report).is_none());
    options.get_by_label(model_option).click();
    harness.run();
    replace_query(&mut harness, "no such report");
    harness.get_by_label("No matches");
    harness.key_press(egui::Key::Escape);
    harness.run_ok();

    open_input_picker(&mut harness);
    let input = harness.get_by_role_and_label(Role::TextInput, search);
    assert!(input.value().unwrap_or_default().is_empty());
    let options = harness.get_by_role(Role::ListBox);
    for label in [model_option, matched_report.as_str()] {
        assert_eq!(
            options.get_by_label(label).accesskit_node().toggled(),
            Some(Toggled::True)
        );
    }
    assert_eq!(
        options
            .get_by_label("Report · Report 01")
            .accesskit_node()
            .toggled(),
        Some(Toggled::False)
    );
    harness.key_press(egui::Key::Escape);
    harness.run_ok();
    harness
        .get_by_role_and_label(Role::Button, "Coverage")
        .click();
    harness.run_ok();
    assert!(
        harness
            .query_all_by_label_contains(&format!("{long_name}.Report ("))
            .next()
            .is_some()
    );
    assert!(
        harness
            .query_all_by_label_contains("Report 01.Report (")
            .next()
            .is_none()
    );
}

#[test]
fn findings_filter_distinguishes_same_named_reports_and_keeps_project_results() {
    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("Sales.bim");
    let data = serde_json::json!({"model": {"tables": [{"name": "Sales", "measures": [
        {"name": "Active debug", "expression": "EVALUATEANDLOG(2)"},
        {"name": "Ignored debug", "expression": "EVALUATEANDLOG(3)", "annotations": [
            {"name": "BestPracticeAnalyzer_IgnoreRules",
             "value": {"RuleIDs": ["EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS"]}}
        ]}
    ]}]}});
    fs::write(&model, data.to_string()).unwrap();
    let east = thin_report(&dir.path().join("East"));
    let west = thin_report(&dir.path().join("West"));
    for report in [&east, &west] {
        fs::write(
            report.join("definition.pbir"),
            r#"{"version":"4.0","datasetReference":{"byPath":{"path":"../../Sales.bim"}}}"#,
        )
        .unwrap();
    }
    fs::write(
        west.join("definition/pages/Tip/page.json"),
        r#"{"name":"Tip","displayName":"Overview"}"#,
    )
    .unwrap();
    let config =
        "reports = ['East/Help.Report', 'West/Help.Report']\n[lint]\nprofile = 'minimal'\n";
    let config_path = dir.path().join("ripbi.toml");
    fs::write(&config_path, config).unwrap();

    let mut harness = run_from_setup(model.clone(), None);
    let session = Arc::clone(harness.state().lint.session.as_ref().unwrap());
    let export_before =
        serde_json::to_value(harness.state().lint.result.as_ref().unwrap()).unwrap();
    let east_option = format!("Report · {}", east.display());
    let west_option = format!("Report · {}", west.display());
    let sales_option = "Semantic model · Sales";
    let model_finding = "'Sales'[Active debug]";
    harness.get_by_label(model_finding);
    harness.get_by_label("Help tooltip");

    toggle_findings_inputs(&mut harness, &[&east_option]);
    harness.get_by_label("Help tooltip");
    harness.get_by_label("Showing 1 of 2 findings");
    assert!(harness.query_by_label(model_finding).is_none());
    toggle_findings_inputs(&mut harness, &[sales_option]);
    harness.get_by_label("Showing 2 of 2 findings");
    harness.get_by_label("Help tooltip");
    harness.get_by_label(model_finding);
    toggle_findings_inputs(&mut harness, &[&east_option, &west_option, sales_option]);
    harness.get_by_label("No findings to display for this selection.");
    harness.get_by_label("Showing 0 of 2 findings");
    assert!(harness.query_by_label("Help tooltip").is_none());

    let coverage_tab = harness.get_by_role_and_label(Role::Button, "Coverage");
    let show_suppressed = harness.get_by_label("Show suppressed findings");
    assert!(!show_suppressed.rect().intersects(coverage_tab.rect()));
    coverage_tab.click();
    harness.run_ok();
    let shows_coverage = |path: &Path| {
        harness
            .query_all_by_label_contains(&format!("{} (", path.display()))
            .next()
            .is_some()
    };
    assert!(shows_coverage(&west));
    assert!(!shows_coverage(&east));
    assert!(!shows_coverage(&model));
    harness
        .get_by_role_and_label(Role::Button, "Findings")
        .click();
    harness.run_ok();
    harness.get_by_label("Showing 0 of 2 findings");

    toggle_findings_inputs(&mut harness, &[&west_option, sales_option]);
    harness.get_by_label(model_finding);
    assert!(harness.query_by_label("Help tooltip").is_none());
    assert!(harness.query_by_label("'Sales'[Ignored debug]").is_none());
    assert!(Arc::ptr_eq(
        &session,
        harness.state().lint.session.as_ref().unwrap()
    ));
    assert_eq!(
        serde_json::to_value(harness.state().lint.result.as_ref().unwrap()).unwrap(),
        export_before
    );

    harness.get_by_label("Show suppressed findings").click();
    harness.step();
    finish_lint(&mut harness);
    harness.get_by_label("'Sales'[Ignored debug]");
    harness.get_by_label("Showing 2 of 3 findings");
    assert!(harness.query_by_label("Help tooltip").is_none());
    toggle_findings_inputs(&mut harness, &["All models and reports"]);
    harness.get_by_label(model_finding);
    harness.get_by_label("'Sales'[Ignored debug]");
    harness.get_by_label("Help tooltip");
    assert_eq!(fs::read_to_string(config_path).unwrap(), config);

    // Keep the toggle reachable if a rerun clears the last suppression.
    let mut updated = data;
    updated["model"]["tables"][0]["measures"][1]["annotations"] = serde_json::json!([]);
    fs::write(model, updated.to_string()).unwrap();
    harness.get_by_label("Run lint").click();
    harness.step();
    finish_lint(&mut harness);
    assert_eq!(harness.state().lint.result.as_ref().unwrap().suppressed, 0);
    harness.get_by_label("Show suppressed findings").click();
    harness.step();
    finish_lint(&mut harness);
    assert!(harness.query_by_label("Show suppressed findings").is_none());
}

#[test]
fn findings_filter_distinguishes_the_model_and_report_in_one_pbix() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/Revenue Opportunities.pbix");
    let mut harness = run_from_setup(path, None);
    let measure = "'Calculations'[Avg Revenue]";
    let model = "Semantic model · Revenue Opportunities";
    let report = "Report · Revenue Opportunities";
    toggle_findings_inputs(&mut harness, &[model]);
    harness.get_by_label(measure);
    assert!(harness.query_by_label("Detail").is_none());
    toggle_findings_inputs(&mut harness, &[model, report]);
    harness.get_by_label("Detail");
    assert!(harness.query_by_label(measure).is_none());
}

#[test]
fn landing_lint_sidebar_opens_filter_paths_and_returns_to_findings_without_a_scan() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/ripbi-cli/tests/fixtures/lint-project/Lint.pbip");
    let mut harness = run_from_setup(project, None);
    let session = Arc::clone(harness.state().lint.session.as_ref().unwrap());
    let lint = harness.get_by_role_and_label(Role::Button, "Lint");
    assert_eq!(lint.accesskit_node().toggled(), Some(Toggled::True));
    for label in ["Unused objects", "Scan coverage"] {
        let destination = harness.get_by_role_and_label(Role::Button, label);
        assert!(destination.accesskit_node().is_disabled(), "{label}");
    }

    harness
        .get_by_role_and_label(Role::Button, "Filter paths")
        .click();
    harness.step();
    let deadline = Instant::now() + Duration::from_secs(15);
    while harness.state().path_job.is_some() {
        assert!(Instant::now() < deadline, "filter paths did not load");
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
    harness.run_ok();
    harness.get_by_label("The model needs at least two tables to trace a filter path.");
    let paths = harness.get_by_role_and_label(Role::Button, "Filter paths");
    assert_eq!(paths.accesskit_node().toggled(), Some(Toggled::True));

    harness.get_by_role_and_label(Role::Button, "Lint").click();
    harness.run_ok();
    harness.get_by_label("Hide this tooltip or drillthrough page from report navigation.");
    assert!(Arc::ptr_eq(
        &session,
        harness.state().lint.session.as_ref().unwrap()
    ));
    assert!(harness.state().analysis.is_none());
}

#[test]
fn lint_sidebar_starts_analysis_and_returns_to_the_same_findings() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples");
    let download = tempfile::tempdir().unwrap();
    let configured_model = download.path().join("models/Sales.bim");
    fs::create_dir(configured_model.parent().unwrap()).unwrap();
    fs::write(&configured_model, r#"{"model":{"tables":[]}}"#).unwrap();
    let configured_report = thin_report(&download.path().join("reports/HR"));
    fs::write(
        download.path().join("ripbi.toml"),
        "target = 'models/Sales.bim'\nreports = ['reports/HR/Help.Report']\n",
    )
    .unwrap();
    let sample_report = samples.join("Revenue Opportunities.Report");
    for (input, expected_report) in [
        (samples.join("Revenue Opportunities.pbip"), &sample_report),
        (sample_report.clone(), &sample_report),
        (download.path().into(), &configured_report),
    ] {
        let mut harness = run_from_setup(input, None);
        let session = Arc::clone(harness.state().lint.session.as_ref().unwrap());
        let lint_result = harness.state().lint.result.as_ref().unwrap();
        let expected_report = expected_report.canonicalize().unwrap();
        assert_eq!(lint_result.reports.len(), 1);
        assert_eq!(
            lint_result.reports[0].canonicalize().unwrap(),
            expected_report
        );
        let lint_model = lint_result.model.as_ref().unwrap().canonicalize().unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let analyze = harness.get_by_role_and_label(Role::Button, "Analyze model");
            if !analyze.accesskit_node().is_disabled() {
                analyze.click();
                break;
            }
            assert!(
                Instant::now() < deadline,
                "analysis unavailable for {}",
                expected_report.display()
            );
            std::thread::sleep(Duration::from_millis(5));
            harness.step();
        }
        harness.step();
        let deadline = Instant::now() + Duration::from_secs(15);
        while harness.state().job.is_some() {
            assert!(Instant::now() < deadline, "analysis did not finish");
            assert!(harness.query_by_label("Reports to check").is_none());
            std::thread::sleep(Duration::from_millis(5));
            harness.step();
        }
        harness.run_ok();
        assert!(
            harness.state().error.is_none(),
            "{:?}",
            harness.state().error
        );
        harness.get_by_role_and_label(Role::Heading, "Unused objects");
        let analysis = harness.state().analysis.as_ref().unwrap();
        assert_eq!(analysis.report_coverage.len(), 1);
        assert_eq!(
            analysis.report_coverage[0].path.canonicalize().unwrap(),
            expected_report
        );
        assert_eq!(
            Path::new(&analysis.output.target).canonicalize().unwrap(),
            lint_model
        );

        harness.get_by_role_and_label(Role::Button, "Lint").click();
        harness.run_ok();
        harness.get_by_label("Hide this tooltip or drillthrough page from report navigation.");
        assert!(Arc::ptr_eq(
            &session,
            harness.state().lint.session.as_ref().unwrap()
        ));
    }
}

#[test]
fn landing_lint_sidebar_disables_model_actions_for_a_standalone_thin_report() {
    let dir = tempfile::tempdir().unwrap();
    let harness = run_from_setup(thin_report(dir.path()), None);
    let lint = harness.get_by_role_and_label(Role::Button, "Lint");
    assert_eq!(lint.accesskit_node().toggled(), Some(Toggled::True));
    for label in ["Filter paths", "Analyze model"] {
        let button = harness.get_by_role_and_label(Role::Button, label);
        assert!(button.accesskit_node().is_disabled(), "{label}");
    }
    harness.get_by_label("Help tooltip");
    assert!(harness.state().analysis.is_none());
}

#[test]
fn lint_sidebar_disables_analysis_for_a_model_without_reports() {
    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("model.bim");
    fs::write(&model, r#"{"name":"Sales","model":{"tables":[]}}"#).unwrap();
    let harness = run_from_setup(model, None);
    assert!(harness.state().lint.resolved_model().is_some());
    let analyze = harness.get_by_role_and_label(Role::Button, "Analyze model");
    assert!(analyze.accesskit_node().is_disabled());
}

#[test]
fn findings_show_readable_names_and_reveal_exact_evidence_on_demand() {
    let dir = tempfile::tempdir().unwrap();
    let report = thin_report(dir.path());
    let source = report
        .join("definition")
        .join("pages")
        .join("Tip")
        .join("page.json");
    let mut harness = run_from_setup(report, None);
    let id = "HIDE_TOOLTIP_DRILLTROUGH_PAGES";
    let title = &harness
        .state()
        .lint
        .result
        .as_ref()
        .unwrap()
        .rules
        .iter()
        .find(|r| r.id == id)
        .unwrap()
        .title;
    harness.get_by_label(title);
    harness.get_by_label("Help tooltip");
    harness.get_by_label("Hide this tooltip or drillthrough page from report navigation.");
    assert!(harness.query_by_label(id).is_none());
    assert!(
        harness
            .query_by_label(&source.display().to_string())
            .is_none()
    );
    harness.get_all_by_label("Details").next().unwrap().click();
    harness.run_ok();
    harness.get_by_label(id);
    harness.get_by_label("Tip");
    harness.get_by_label(&source.display().to_string());
    harness.get_by_label("/type");
}

#[test]
fn essential_displays_duplicate_expressions_in_one_rule_card_under_the_semantic_model() {
    let dir = tempfile::tempdir().unwrap();
    let tables = dir
        .path()
        .join("Sales.SemanticModel")
        .join("definition")
        .join("tables");
    fs::create_dir_all(&tables).unwrap();
    fs::write(
        tables.join("../model.tmdl"),
        "model Sales\nref table Sales\n",
    )
    .unwrap();
    let expression = "SUM('Sales'[Amount])";
    fs::write(
        tables.join("Sales.tmdl"),
        format!("table Sales\n\tmeasure Net = {expression}\n\t\tformatString: 0.00\n\tmeasure 'Z Retail' = AVERAGE('Sales'[Amount])\n\tmeasure 'Z Wholesale' = AVERAGE('Sales'[Amount])\n\tmeasure Debug = EVALUATEANDLOG([Net])\n\tcolumn Amount\n\t\tdataType: double\n\t\tsourceColumn: Amount\n"),
    ).unwrap();
    let report = dir.path().join("Quarterly.Report");
    let definition = report.join("definition");
    fs::create_dir_all(&definition).unwrap();
    fs::write(
        report.join("definition.pbir"),
        r#"{"version":"4.0","datasetReference":{"byPath":{"path":"../Sales.SemanticModel"}}}"#,
    )
    .unwrap();
    fs::write(definition.join("report.json"), "{}").unwrap();
    fs::write(
        definition.join("reportExtensions.json"),
        r#"{"entities":[{"name":"Sales","measures":[{"name":"Local Net","expression":"sum(Sales[Amount])"}]}]}"#,
    ).unwrap();

    let mut harness = run_from_setup(report, None);
    harness.set_size(egui::vec2(1000.0, 1000.0));
    harness.run_ok();
    assert_eq!(
        harness.state().lint.result.as_ref().unwrap().profile,
        Profile::Essential
    );
    let model = harness.get_by_label("Semantic model").rect();
    let duplicate = harness.get_by_label("Duplicate measures").rect();
    let other_rule = harness.get_by_label("Debug logging in a measure").rect();
    assert!(model.bottom() <= duplicate.top() && duplicate.bottom() <= other_rule.top());
    assert_eq!(harness.get_all_by_label("Shared DAX").count(), 2);
    harness.get_by_label(
        "Review the shared DAX and consolidate measures that serve the same purpose.",
    );
    harness.get_by_label("'Sales'[Net]");
    harness.get_by_label("report measure 'Local Net'");
    harness.get_by_label("in Quarterly.Report");
    assert!(harness.query_by_label(expression).is_none());
    harness
        .get_all_by_label("Shared DAX")
        .next()
        .unwrap()
        .click();
    harness.run_ok();
    harness.get_by_label(expression);
    harness.get_all_by_label("Details").next().unwrap().click();
    harness.run_ok();
    harness.get_by_label(&tables.join("Sales.tmdl").display().to_string());
    harness.get_by_label(
        &definition
            .join("reportExtensions.json")
            .display()
            .to_string(),
    );

    toggle_findings_inputs(&mut harness, &["Report · Quarterly"]);
    assert!(harness.query_by_label("Duplicate measures").is_none());
    toggle_findings_inputs(
        &mut harness,
        &["Report · Quarterly", "Semantic model · Sales"],
    );
    harness.get_by_label("Duplicate measures");

    harness.get_by_role_and_label(Role::Button, "Rules").click();
    harness.run_ok();
    let search = harness.get_by_role_and_label(Role::TextInput, "Search rules");
    search.focus();
    search.type_text("avoid_duplicate_measures");
    harness.run_ok();
    harness.get_by_label("Duplicate measures").click();
    harness.run_ok();
    harness.get_by_label("Ignore rule").click();
    harness.run_ok();
    harness.get_by_label("Ignore for this model").click();
    harness.step();
    finish_lint(&mut harness);
    let visible: Vec<_> = harness
        .state()
        .lint
        .result
        .as_ref()
        .unwrap()
        .findings
        .iter()
        .filter(|f| f.duplicate_group.is_some())
        .map(|f| f.owner.as_str())
        .collect();
    assert_eq!(visible, ["report measure 'Local Net'"]);
    harness
        .get_by_role_and_label(Role::Button, "Findings")
        .click();
    harness.run_ok();
    assert!(
        harness.get_by_label("Semantic model").rect().bottom()
            <= harness.get_by_label("Duplicate measures").rect().top()
    );
    harness.get_by_label("Suppressed");
}

#[test]
fn report_local_duplicate_measures_appear_with_the_standalone_reports_findings() {
    let dir = tempfile::tempdir().unwrap();
    let report = thin_report(dir.path());
    fs::write(report.join("definition/reportExtensions.json"), r#"{"entities":[{"name":"Sales","measures":[{"name":"Net","expression":"SUM(Sales[Amount])"},{"name":"Local Net","expression":"SUM('Sales'[Amount])"}]}]}"#).unwrap();
    let harness = run_from_setup(report, None);
    let heading = harness.get_by_label("Report").rect();
    let duplicate = harness.get_by_label("Duplicate measures").rect();
    assert!(heading.bottom() <= duplicate.top());
    assert!(harness.query_by_label("Semantic model").is_none());
    harness.get_by_label("report measure 'Local Net'");
    harness.get_by_label("report measure 'Net'");
}

#[test]
fn rules_explain_the_essential_selection_offline() {
    let dir = tempfile::tempdir().unwrap();
    let mut harness = run_from_setup(thin_report(dir.path()), None);
    harness.get_by_role_and_label(Role::Button, "Rules").click();
    harness.run_ok();
    harness.get_by_label("Why Essential?").click();
    harness.run_ok();
    harness.get_by_label_contains("ripbi curates the profiles.");
    harness.get_by_label("Model definitions and client behavior");
    harness.get_by_label("Relationships, security and dates");
    harness.get_by_label("Report behavior");
    harness.get_by_label("DAX and measure maintenance").click();
    harness.run_ok();
    harness.get_by_label_contains("Measures with matching DAX can drift");
}

#[test]
fn rules_scroll_from_the_right_edge_with_filters_staying_in_place() {
    let rule = "Table-qualified measure reference";
    for size in [egui::vec2(1440.0, 900.0), egui::vec2(900.0, 560.0)] {
        let dir = tempfile::tempdir().unwrap();
        let mut harness = run_from_setup(thin_report(dir.path()), None);
        harness.set_size(size).run_ok();
        harness.get_by_role_and_label(Role::Button, "Rules").click();
        harness.run_ok();
        let search = harness.get_by_label("Search rules").rect();
        for expanded in [false, true] {
            if expanded {
                harness.get_by_label(rule).click();
                harness.run_ok();
                harness.get_by_role_and_label(Role::CheckBox, "Enabled");
            }
            let before = harness.get_by_label(rule).rect().top();
            harness.event(egui::Event::PointerMoved(egui::pos2(size.x - 24.0, before)));
            harness.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -48.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_ok();
            let after = harness.get_by_label(rule).rect().top();
            assert!(
                after < before,
                "wheel at right edge of {size:?}, expanded={expanded}: {before} -> {after}"
            );
            assert_eq!(harness.get_by_label("Search rules").rect(), search);
        }
    }
}

#[test]
fn rules_sort_by_effective_severity_and_combine_search_with_status_and_severity() {
    let dir = tempfile::tempdir().unwrap();
    let pack_rules = [
        ("A_INFO", "Review page titles", "info"),
        ("B_WARNING", "Review hidden pages", "warning"),
        ("C_ERROR", "Review page count", "info"),
    ]
    .map(|(id, title, severity)| {
        serde_json::json!({
            "id": id, "title": title, "scope": "report", "severity": severity,
            "message": "Review this report.", "when": {"field":"desktop_page_count", "gt":12}
        })
    });
    let pack = serde_json::json!({"version":1,"rules":pack_rules});
    fs::write(dir.path().join("team.json"), pack.to_string()).unwrap();
    let config = "[lint]\npacks = ['team.json']\ndefaults = false\n[lint.rules.C_ERROR]\nseverity = 'error'\nenabled = false\n";
    let config_path = dir.path().join("ripbi.toml");
    fs::write(&config_path, config).unwrap();
    let mut harness = run_from_setup(thin_report(dir.path()), None);
    harness.get_by_role_and_label(Role::Button, "Rules").click();
    harness.run_ok();

    harness.get_by_label("Showing 3 of 3 rules");
    let mut last_bottom = 0.0;
    for label in [
        "Error",
        "Review page count",
        "Warning",
        "Review hidden pages",
        "Info",
        "Review page titles",
    ] {
        let rect = harness.get_by_label(label).rect();
        assert!(rect.top() >= last_bottom, "{label} out of order");
        last_bottom = rect.bottom();
    }

    let search = harness.get_by_role_and_label(Role::TextInput, "Search rules");
    search.focus();
    search.type_text("c_ERROR");
    harness.run_ok();
    harness.get_by_label("Showing 1 of 3 rules");
    harness.get_by_label("Review page count");
    assert!(harness.query_by_label("Review hidden pages").is_none());
    let select = |harness: &mut Harness<'_, App>, filter: &str, choice: &str| {
        harness
            .get_by_role_and_label(Role::ComboBox, filter)
            .click();
        harness.run();
        harness
            .get_by_role(Role::ListBox)
            .get_by_label(choice)
            .click();
        harness.run_ok();
    };
    select(&mut harness, "Rule severity", "Warning");
    harness.get_by_label("No rules match these filters.");
    select(&mut harness, "Rule severity", "Error");
    select(&mut harness, "Rule status", "Disabled");
    harness.get_by_label("Review page count");
    select(&mut harness, "Rule status", "Enabled");
    harness.get_by_label("No rules match these filters.");
    assert!(harness.query_by_label("Review page count").is_none());
    harness.get_by_label("Clear filters").click();
    harness.run_ok();
    harness.get_by_label("Showing 3 of 3 rules");
    assert_eq!(fs::read_to_string(config_path).unwrap(), config);
}

#[test]
fn run_settings_changes_the_failure_threshold_without_reparsing_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let mut harness = run_from_setup(thin_report(dir.path()), None);
    let size = egui::vec2(900.0, 560.0);
    harness.set_size(size).run_ok();
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    for label in ["Run lint", "Run settings", "Export"] {
        assert!(
            viewport.contains_rect(harness.get_by_label(label).rect()),
            "{label}"
        );
    }
    let session = Arc::clone(harness.state().lint.session.as_ref().unwrap());
    harness.get_by_label("Run settings").click();
    harness.run();
    harness.get_by_label("Skip personal settings");
    harness.get_by_label("Fail on incomplete coverage");
    harness.get_by_label("Failure threshold");
    harness.get_by_role_and_label(Role::Button, "Error").click();
    harness.step();
    finish_lint(&mut harness);
    let view = &harness.state().lint;
    assert_eq!(view.result.as_ref().unwrap().fail_on, Severity::Error);
    assert_eq!(view.result.as_ref().unwrap().exit_code(), 0);
    assert!(Arc::ptr_eq(&session, view.session.as_ref().unwrap()));
}

#[test]
fn selecting_a_profile_persists_the_project_policy_and_reuses_the_parsed_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let report = thin_report(dir.path());
    fs::write(
        dir.path().join("ripbi.toml"),
        "# Team settings\n[lint]\nprofile = 'minimal'\n",
    )
    .unwrap();
    let mut harness = run_from_setup(report, None);
    let current = &harness.state().lint;
    assert_eq!(current.result.as_ref().unwrap().profile, Profile::Minimal);
    let session = current.session.clone().unwrap();
    harness.get_by_label("Minimal profile");
    assert!(harness.query_by_label("Full").is_none());
    for (label, profile) in [("Full", Profile::Full), ("Essential", Profile::Essential)] {
        harness.get_by_label("Run settings").click();
        harness.run();
        harness.get_by_label(label).click();
        harness.step();
        finish_lint(&mut harness);
        let current = &harness.state().lint;
        assert!(Arc::ptr_eq(&session, current.session.as_ref().unwrap()));
        assert_eq!(current.result.as_ref().unwrap().profile, profile);
        assert!(harness.query_by_label("Project profile").is_none());
        harness.get_by_label(&format!("{label} profile"));
        assert_eq!(
            lint::run(current.request.as_ref().unwrap(), &mut ())
                .unwrap()
                .profile,
            profile
        );
        assert!(
            fs::read_to_string(dir.path().join("ripbi.toml"))
                .unwrap()
                .contains("# Team settings")
        );
    }
}

#[test]
fn lint_runs_on_a_thin_report_from_setup_and_exports_the_shared_result() {
    let dir = tempfile::tempdir().unwrap();
    let mut harness = run_from_setup(thin_report(dir.path()), None);
    harness.get_by_label("Run lint");
    assert!(harness.query_by_label("Show suppressed findings").is_none());
    assert!(harness.query_by_label("Export JSON").is_none());
    assert!(harness.query_by_label("Export SARIF").is_none());
    harness.get_by_label("Export").click();
    harness.run();
    harness.get_by_label("Export JSON");
    harness.get_by_label("Export SARIF");
    let view = &harness.state().lint;
    let result = view
        .result
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", view.message));
    assert!(result.model.is_none());
    assert!(
        result
            .findings
            .iter()
            .any(|f| f.label.contains("Help tooltip"))
    );
    let cli = lint::run(view.request.as_ref().unwrap(), &mut ()).unwrap();
    let json = dir.path().join("lint.json");
    export(result, Export::Json, &json).unwrap();
    let mut expected = Vec::new();
    cli.write_json(&mut expected).unwrap();
    assert_eq!(fs::read(json).unwrap(), expected);
    let sarif = dir.path().join("lint.sarif");
    export(result, Export::Sarif, &sarif).unwrap();
    expected.clear();
    cli.write_sarif(&mut expected).unwrap();
    assert_eq!(fs::read(sarif).unwrap(), expected);
}

#[test]
fn shared_project_exports_both_expected_owners_and_source_locations() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/ripbi-cli/tests/fixtures/lint-project")
        .canonicalize()
        .unwrap();
    let harness = run_from_setup(root.join("Lint.pbip"), Some(Severity::Info));
    let view = &harness.state().lint;
    let result = view
        .result
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", view.message));
    let dir = tempfile::tempdir().unwrap();
    let json = dir.path().join("lint.json");
    let sarif = dir.path().join("lint.sarif");
    export(result, Export::Json, &json).unwrap();
    export(result, Export::Sarif, &sarif).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&fs::read(json).unwrap()).unwrap();
    let sarif: serde_json::Value = serde_json::from_slice(&fs::read(sarif).unwrap()).unwrap();
    assert_eq!(json["verdict"], "findings");
    assert_eq!(json["fail_on"], "info");
    let findings = json["findings"].as_array().unwrap();
    let results = sarif["runs"][0]["results"].as_array().unwrap();
    assert_eq!(findings.len(), 2);
    assert_eq!(results.len(), 2);

    for (id, owner, path, line, pointer) in [
        (
            "EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS",
            "'Sales'[Debug Margin]",
            "Lint.SemanticModel/definition/tables/Sales.tmdl",
            Some(4),
            None,
        ),
        (
            "HIDE_TOOLTIP_DRILLTROUGH_PAGES",
            "Tip",
            "Lint.Report/definition/pages/Tip/page.json",
            None,
            Some("/type"),
        ),
    ] {
        let finding = findings.iter().find(|f| f["rule_id"] == id).unwrap();
        assert_eq!(finding["owner"], owner);
        assert_eq!(
            Path::new(finding["location"]["path"].as_str().unwrap()),
            root.join(path)
        );
        assert_eq!(finding["location"]["line"].as_u64(), line);
        assert_eq!(finding["location"]["pointer"].as_str(), pointer);

        let row = results.iter().find(|r| r["ruleId"] == id).unwrap();
        let location = &row["locations"][0];
        assert_eq!(location["logicalLocations"][0]["fullyQualifiedName"], owner);
        assert_eq!(
            location["physicalLocation"]["artifactLocation"]["uri"],
            path
        );
        assert_eq!(
            location["physicalLocation"]["region"]["startLine"].as_u64(),
            line
        );
        assert_eq!(row["properties"]["jsonPointer"].as_str(), pointer);
    }
}

#[test]
fn report_policy_edits_reuse_the_session_and_are_visible_to_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let report = thin_report(dir.path());
    let pack = dir.path().join("team.yaml");
    fs::write(&pack, STARTER_PACK.replace("gt: 12", "gt: 0")).unwrap();
    fs::write(dir.path().join("ripbi.toml"), "# Keep this comment.\n").unwrap();
    let request = LintRequest {
        cwd: dir.path().into(),
        path: Some(report),
        no_input: true,
        no_user_config: true,
        ..Default::default()
    };
    let session = Arc::new(lint::load(&request, &mut ()).unwrap());
    let ctx = egui::Context::default();
    let mut view = View {
        request: Some(request.clone()),
        session: Some(session.clone()),
        no_user_config: true,
        ..Default::default()
    };
    let await_update = |view: &mut View| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while view.job.is_some() {
            assert!(Instant::now() < deadline);
            view.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(Arc::ptr_eq(view.session.as_ref().unwrap(), &session));
    };
    view.apply(&ctx, Action::AddPack(pack));
    await_update(&mut view);
    let id = "TEAM_REPORT_PAGE_BUDGET";
    let has_budget = |r: &LintOutcome| r.findings.iter().any(|f| f.rule_id == id);
    assert!(has_budget(view.result.as_ref().unwrap()));
    let settings = dir.path().join("ripbi.toml");
    let valid_config = fs::read(&settings).unwrap();
    let invalid_pack = dir.path().join("typo.yaml");
    fs::write(
        &invalid_pack,
        STARTER_PACK.replace("desktop_page_count", "unknown_count"),
    )
    .unwrap();
    view.apply(&ctx, Action::AddPack(invalid_pack));
    assert!(matches!(&view.message, Some(Err(message)) if message.contains("unknown_count")));
    assert_eq!(fs::read(&settings).unwrap(), valid_config);
    view.apply(&ctx, Action::Ignore(id.into(), IgnoreScope::Project, true));
    await_update(&mut view);
    assert!(!has_budget(&lint::run(&request, &mut ()).unwrap()));
    view.show_suppressed = true;
    view.apply(&ctx, Action::Refresh);
    await_update(&mut view);
    let shown = view.result.as_ref().unwrap();
    assert!(
        shown
            .findings
            .iter()
            .any(|f| f.rule_id == id && !f.suppressions.is_empty())
    );
    view.apply(&ctx, Action::Ignore(id.into(), IgnoreScope::Project, false));
    await_update(&mut view);
    assert!(has_budget(&lint::run(&request, &mut ()).unwrap()));
    assert!(
        fs::read_to_string(dir.path().join("ripbi.toml"))
            .unwrap()
            .contains("# Keep this comment.")
    );
}

#[test]
fn revenue_opportunities_archive_and_project_flag_the_same_detail_page() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples");
    for extension in ["pbix", "pbip"] {
        let request = LintRequest {
            cwd: samples.clone(),
            path: Some(samples.join(format!("Revenue Opportunities.{extension}"))),
            no_user_config: true,
            no_input: true,
            ..Default::default()
        };
        let outcome = lint::run(&request, &mut ()).unwrap();
        let found: Vec<_> = outcome
            .findings
            .iter()
            .filter(|finding| finding.rule_id == "HIDE_TOOLTIP_DRILLTROUGH_PAGES")
            .map(|finding| finding.owner.as_str())
            .collect();
        assert_eq!(found, ["ReportSection9380eec50a2a0165bb4b"], "{extension}");
    }
}

#[test]
fn changing_inputs_discards_the_in_flight_worker() {
    let mut app = App::default();
    app.set_model("/project/A.pbip".into());
    let (send, receive) = channel();
    app.lint.request = Some(LintRequest {
        path: app.model.clone(),
        ..Default::default()
    });
    app.lint.job = Some(receive);
    app.add_reports(vec!["/reports/Sales.Report".into()]);
    app.sync_lint_inputs();
    assert!(send.send(Err("late result".into())).is_err());
    assert!(app.lint.stale);
}

#[test]
fn add_tabular_editor_file_persists_rules_and_exposes_skipped_reasons() {
    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("model.bim");
    fs::write(&model, r#"{"model":{"tables":[{"name":"Sales","measures":[{"name":"Draft revenue","expression":"2"}]}]}}"#).unwrap();
    let pack = dir.path().join("BPARules.json");
    fs::write(&pack,r#"[{"ID":"DRAFT","Name":"Draft measure","Scope":"Measure","Expression":"Name.StartsWith(\"Draft\")"},{"ID":"OTHER","Name":"Other","Scope":"Measure","Expression":"UnknownMethod()"}]"#).unwrap();
    let request = LintRequest {
        cwd: dir.path().into(),
        path: Some(model),
        no_input: true,
        no_user_config: true,
        ..Default::default()
    };
    let mut view = View {
        session: Some(Arc::new(lint::load(&request, &mut ()).unwrap())),
        request: Some(request.clone()),
        ..Default::default()
    };
    view.apply(&egui::Context::default(), Action::AddPack(pack));
    let deadline = Instant::now() + Duration::from_secs(10);
    while view.job.is_some() {
        assert!(Instant::now() < deadline);
        view.poll();
        std::thread::sleep(Duration::from_millis(2));
    }
    let result = view.result.as_ref().unwrap();
    assert!(
        result
            .findings
            .iter()
            .any(|f| f.rule_id == "DRAFT" && f.owner == "'Sales'[Draft revenue]")
    );
    assert!(result.coverage.iter().any(|c|c.rule_id=="OTHER" && c.reason.as_deref().unwrap().contains("UnknownMethod")));
    assert!(
        lint::rules(&request)
            .unwrap()
            .iter()
            .any(|r| r.id == "DRAFT")
    );
}
