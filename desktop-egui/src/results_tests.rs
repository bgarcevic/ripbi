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

pub(crate) fn analyze_model(model: &Path) -> Harness<'static, App> {
    let mut harness = Harness::builder()
        .with_size(MIN_WINDOW)
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
            crate::styled(ctx);
        })
        .build_eframe(|_| App::default());
    harness.state_mut().set_model(model.to_owned());
    harness.run_ok();
    let deadline = Instant::now() + Duration::from_secs(15);
    while harness.query_by_label("1 report will be checked").is_none() {
        assert!(
            Instant::now() < deadline,
            "sample report discovery timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
    harness.get_by_label("AdventureWorks Sales.Report");
    harness.get_by_label("Analyze model").click();
    finish_scan(&mut harness);
    harness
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
    let deadline = Instant::now() + Duration::from_secs(10);
    while harness
        .query_by_label("2 reports will be checked")
        .is_none()
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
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
