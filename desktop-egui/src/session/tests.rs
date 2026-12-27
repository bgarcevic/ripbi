use super::*;
use std::fs;
use std::time::{Duration, Instant};

use crate::{analysis, where_used::copy_tree};
use egui_kittest::{Harness, kittest::Queryable};
use ripbi_app::output::SkipNoticeOut;

fn mini() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/ripbi-cli/tests/fixtures/mini-pbip");
    copy_tree(&fixture, dir.path());
    dir
}

fn wait_for_inputs(review: &mut Opened) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while review.pending.is_some() {
        assert!(Instant::now() < end, "local input check timed out");
        if review.poll() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

#[test]
fn filtered_adventureworks_review_survives_restart_without_a_new_scan() {
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
    let mut previous = crate::results_tests::analyze_model(&model);
    let app = previous.state_mut();
    let analysis = app.analysis.as_ref().unwrap();
    let object = "'Sales'[Sales MTD]";
    let count = analysis.output.findings.len();
    let notices = analysis.output.skips.len();
    let time = analysis.snapshot.scanned_at.clone();
    app.unused.selected = analysis.output.findings.iter().position(|f| f.id == object);
    assert!(app.unused.selected.is_some());
    app.unused.query = "Sales MTD".into();
    app.unused.kind = Some("measure".into());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.ripbi-session");
    app.save_session(&path).unwrap();
    drop(previous);

    let mut fresh = Harness::builder()
        .with_size(egui::vec2(900.0, 560.0))
        .build_eframe(|cc| {
            let mut app = App::default();
            crate::startup::open_model(
                &mut app,
                &cc.egui_ctx,
                std::iter::once(path.into_os_string()),
            );
            app
        });
    let app = fresh.state_mut();
    assert!(app.error.is_none(), "{:?}", app.error);
    assert!(app.analysis.is_none() && app.job.is_none() && app.fetch.is_none());
    assert!(app.model.is_none() && app.lineage.is_none() && !app.tenant.signing_in());
    let saved = app.saved.as_mut().unwrap();
    assert!(!wait_for_inputs(saved));
    assert!(saved.statuses.iter().all(|s| *s == Status::Current));
    assert_eq!(saved.document.inputs.scanned_at, time);
    assert_eq!(saved.document.results.notices.len(), notices);
    assert_eq!(saved.document.results.reports.len(), 1);
    assert_eq!(saved.rows.findings.len(), count);
    assert_eq!(saved.view.query, "Sales MTD");
    assert_eq!(saved.view.kind.as_deref(), Some("measure"));
    assert_eq!(saved.rows.findings[saved.view.selected.unwrap()].id, object);
    fresh.run_ok();
    fresh.get_by_label("Saved results");
    fresh.get_by_label(&format!("Scanned {time}"));
    fresh.get_by_label("Referenced by");
    assert!(fresh.query_by_label("Show lineage  →").is_none());
    assert!(fresh.state().analysis.is_none());
}

#[test]
fn relink_a_moved_report_then_detect_changes_before_reanalysis() {
    let project = mini();
    let root = project.path();
    let mut app = App::default();
    let report = root.join("Mini.Report");
    app.show(analysis::run(&root.join("Mini.pbip"), std::slice::from_ref(&report)).unwrap());
    let path = root.join("review.ripbi-session");
    app.save_session(&path).unwrap();
    let moved = root.join("Renamed.Report");
    fs::rename(&report, &moved).unwrap();
    let ctx = egui::Context::default();
    app.open_session(&path, &ctx);
    let saved = app.saved.as_mut().unwrap();
    assert!(!wait_for_inputs(saved));
    let index = saved
        .document
        .inputs
        .files
        .iter()
        .position(|f| f.role == Role::Report)
        .unwrap();
    assert_eq!(saved.document.inputs.files[index].path, report);
    assert_eq!(saved.statuses[index], Status::Missing);
    assert!(!saved.rows.findings.is_empty());
    saved.locate(index, moved.clone(), &ctx);
    assert!(!wait_for_inputs(saved));
    assert!(saved.statuses.iter().all(|s| *s == Status::Current));
    fs::write(moved.join("new.json"), "{}").unwrap();
    saved.check(&ctx, true);
    assert!(!wait_for_inputs(saved), "new changes need confirmation");
    assert_eq!(saved.statuses[index], Status::Changed);
    saved.check(&ctx, true);
    assert!(wait_for_inputs(saved));
    app.save_session(&path).unwrap();
    let (doc, _, _) = Document::open(&path).unwrap();
    let (model, reports, options) = doc.inputs.request().unwrap();
    assert_eq!(reports, [moved]);
    assert!(model.ends_with("Mini.SemanticModel"));
    app.show(analysis::run_with_options(&model, &reports, &options).unwrap());
    assert!(app.saved.is_none());
    assert!(app.analysis.is_some());
    assert!(!report.exists());
}

#[test]
fn evidence_is_referenced_but_diagnostics_secrets_and_query_rows_stay_out() {
    let project = mini();
    let root = project.path();
    let query = root.join("logs.csv");
    fs::write(
        &query,
        "EventText\nEVALUATE VALUES('Sales'[Amount]) // PrivateQueryRow\n",
    )
    .unwrap();
    let options = analysis::ScanOptions {
        queries_from: Some(query.clone()),
        ..Default::default()
    };
    let mut scan = analysis::run_with_options(&root.join("Mini.pbip"), &[], &options).unwrap();
    scan.log.push("bearer PrivateCredential".into());
    scan.output.skips.push(SkipNoticeOut {
        path: "logs.csv".into(),
        location: Some("line 2".into()),
        kind: "stale_state",
        detail: "PrivateDiagnostic".into(),
    });
    let doc = Document::capture(&scan, &UnusedView::default(), Page::Coverage);
    let path = root.join("review.ripbi-session");
    assert!(doc.save(&root.join("Mini.pbip")).is_err());
    assert!(
        doc.save(&root.join("Mini.SemanticModel/review.ripbi-session"))
            .is_err()
    );
    doc.save(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("Private"));
    assert!(!text.contains("EVALUATE"));
    let (saved, _, _) = Document::open(&path).unwrap();
    assert!(
        saved
            .results
            .notices
            .iter()
            .any(|n| n.contains("stale_state") && n.contains("line 2"))
    );
    assert_eq!(saved.inputs.request().unwrap().2.queries_from, Some(query));
    assert!(saved.page == Page::Coverage);
}

#[test]
fn invalid_inputs_or_versions_preserve_the_current_live_or_saved_review() {
    let project = mini();
    let mut app = App::default();
    let root = project.path();
    let model = root.join("Mini.pbip");
    let path = root.join("review.ripbi-session");
    let bad = root.join("invalid.ripbi-session");
    let ctx = egui::Context::default();
    app.show(analysis::run(&model, &[]).unwrap());
    app.save_session(&path).unwrap();
    fs::write(&bad, b"{").unwrap();
    app.open_session(&bad, &ctx);
    assert!(app.error.as_ref().unwrap().contains("corrupt"));
    assert!(app.analysis.is_some());
    app.open_session(&path, &ctx);
    let saved = app.saved.as_mut().unwrap();
    wait_for_inputs(saved);
    saved.view.query = "still here".into();
    let original = serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap();
    for (pointer, value, message) in [
        (
            "/version",
            serde_json::json!(999),
            "Unsupported session version 999",
        ),
        (
            "/inputs/files/0/path",
            serde_json::json!("https://example.invalid"),
            "non-local",
        ),
        (
            "/results/findings/0/kind",
            serde_json::json!("alien"),
            "Unknown saved finding",
        ),
    ] {
        let mut data = original.clone();
        *data.pointer_mut(pointer).unwrap() = value;
        fs::write(&bad, serde_json::to_vec(&data).unwrap()).unwrap();
        app.open_session(&bad, &ctx);
        assert!(app.error.as_ref().unwrap().contains(message));
        assert_eq!(app.saved.as_ref().unwrap().view.query, "still here");
        assert!(app.job.is_none() && app.fetch.is_none());
    }
}
