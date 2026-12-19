use std::ffi::OsString;
use std::path::{PathBuf, absolute};

use eframe::egui;

use crate::App;

pub(super) enum ScanDestination {
    Broken,
    FilterPaths {
        source: String,
        target: String,
        include_inactive: bool,
    },
}

enum Launch {
    Tenant,
    Local { model: PathBuf, view: LocalView },
}

enum LocalView {
    Setup,
    Lint,
    Scan(Option<ScanDestination>),
}

fn parse(args: impl Iterator<Item = OsString>) -> Result<Option<Launch>, String> {
    // Older versions of macOS pass a process serial number when Finder launches an app.
    let mut args = args
        .filter(|arg| !(cfg!(target_os = "macos") && arg.as_encoded_bytes().starts_with(b"-psn_")));
    let mut setup = false;
    let mut lint = false;
    let mut broken = false;
    let mut tenant = false;
    let mut model = None;
    let mut source = None;
    let mut target = None;
    let mut include_inactive = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some(flag @ ("--from" | "--to")) => {
                let slot = if flag == "--from" {
                    &mut source
                } else {
                    &mut target
                };
                let name = args
                    .next()
                    .and_then(|v| v.into_string().ok())
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| format!("{flag} requires a table name."))?;
                if slot.replace(name).is_some() {
                    return Err(format!("Pass {flag} only once."));
                }
            }
            Some("--tenant") => tenant = true,
            Some("--setup") => setup = true,
            Some("--lint") => lint = true,
            Some("--broken") => broken = true,
            Some("--include-inactive") => include_inactive = true,
            Some(flag) if flag.starts_with("--") => return Err(format!("Unknown option {flag}.")),
            _ => {
                if model.replace(PathBuf::from(arg)).is_some() {
                    return Err(
                        "Open one model at a time. Quote a path that contains spaces.".into(),
                    );
                }
            }
        }
    }
    if tenant {
        if model.is_some()
            || setup
            || lint
            || broken
            || source.is_some()
            || target.is_some()
            || include_inactive
        {
            return Err("Use --tenant on its own to open Tenant setup.".into());
        }
        return Ok(Some(Launch::Tenant));
    }
    let filter_path = match (source, target) {
        (None, None) if !include_inactive => None,
        (Some(source), Some(target)) => Some(ScanDestination::FilterPaths {
            source,
            target,
            include_inactive,
        }),
        _ => return Err("Specify both --from and --to to open Filter paths.".into()),
    };
    if broken && (lint || setup || filter_path.is_some()) {
        return Err("Use --broken alone with a project path.".into());
    }
    if lint && (setup || filter_path.is_some()) {
        return Err("Use --lint alone with a project path.".into());
    }
    if setup && filter_path.is_some() {
        return Err("Use --setup alone with a model path.".into());
    }
    match model {
        Some(path) => {
            if filter_path.is_some() && ripbi_core::ingest::is_rdl(&path) {
                return Err("Choose a semantic model to explore filter paths.".into());
            }
            let model = absolute(&path)
                .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
            let view = if lint {
                LocalView::Lint
            } else if setup {
                LocalView::Setup
            } else if broken {
                LocalView::Scan(Some(ScanDestination::Broken))
            } else {
                LocalView::Scan(filter_path)
            };
            Ok(Some(Launch::Local { model, view }))
        }
        None if lint => Err("Provide a project path to open Lint.".into()),
        None if broken => Err("Provide a project path to open Broken references.".into()),
        None if setup => Err("Provide a model path to open setup.".into()),
        None if filter_path.is_some() => Err("Provide a model path to open Filter paths.".into()),
        None => Ok(None),
    }
}

/// Open the requested screen and start its local analysis when appropriate.
pub fn open_model(app: &mut App, ctx: &egui::Context, args: impl Iterator<Item = OsString>) {
    match parse(args) {
        Ok(Some(Launch::Tenant)) => app.source = crate::Source::Tenant,
        Ok(Some(Launch::Local { model, view })) => {
            if crate::session::is_session(&model) {
                app.open_session(&model, ctx);
                return;
            }
            app.set_model(model);
            match view {
                LocalView::Setup => {}
                LocalView::Lint => app.open_lint(ctx),
                LocalView::Scan(destination) => {
                    app.pending_scan_destination = destination;
                    app.start(ctx);
                }
            }
        }
        Ok(None) => {}
        Err(error) => app.error = Some(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn model_argument_starts_a_scan_and_discovers_the_connected_report() {
        let project = OsString::from("../samples/AdventureWorks Sales.pbip");
        let mut app = App::default();
        open_model(&mut app, &egui::Context::default(), [project].into_iter());
        let analysis = app
            .job
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(15))
            .unwrap()
            .unwrap();
        let reports = &analysis.output.reports;
        assert_eq!(reports.len(), 1);
        assert!(Path::new(&reports[0]).ends_with("AdventureWorks Sales.Report"));
        app.show(analysis);
        assert!(app.tab == crate::Tab::Unused);
    }

    #[test]
    fn filter_path_arguments_open_the_graph_after_the_report_scan() {
        let args = [
            "../samples/AdventureWorks Sales.pbip",
            "--from",
            "Date",
            "--to",
            "Sales",
            "--include-inactive",
        ];
        let mut harness = Harness::builder()
            .with_size(egui::vec2(900.0, 560.0))
            .with_context_setup(|ctx| {
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ))
            })
            .build_eframe(|cc| {
                let mut app = App::default();
                open_model(&mut app, &cc.egui_ctx, args.map(OsString::from).into_iter());
                app
            });
        let deadline = Instant::now() + Duration::from_secs(15);
        while harness
            .query_all_by_label_contains("ShipDateKey")
            .next()
            .is_none()
        {
            assert!(
                Instant::now() < deadline,
                "Expected the ship-date relationship at startup"
            );
            harness.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        harness.get_by_role_and_label(Role::Heading, "Filter paths");
        harness.get_by_label("AdventureWorks Sales.Report");
        let inactive = harness.get_by_label("Include inactive relationships");
        assert_eq!(inactive.accesskit_node().toggled(), Some(Toggled::True));
        assert!(harness.state().pending_scan_destination.is_none());
    }

    #[test]
    fn missing_table_operand_does_not_start_a_scan() {
        let mut app = App::default();
        let args = ["sample.pbip", "--to", "Sales"];
        open_model(
            &mut app,
            &egui::Context::default(),
            args.map(OsString::from).into_iter(),
        );
        assert!(app.error.as_deref().is_some_and(|s| s.contains("--from")));
        assert!(app.job.is_none());
    }

    #[test]
    fn launch_views_require_a_path_and_are_mutually_exclusive() {
        for args in [
            vec!["--lint"],
            vec!["--lint", "model.bim", "--setup"],
            vec!["--tenant", "--lint"],
            vec!["model.bim", "--lint", "--from", "Date", "--to", "Sales"],
            vec!["--broken"],
            vec!["model.bim", "--broken", "--lint"],
            vec!["model.bim", "--setup", "--broken"],
            vec!["--broken", "--tenant"],
            vec!["model.bim", "--broken", "--from", "Date", "--to", "Sales"],
        ] {
            assert!(parse(args.into_iter().map(OsString::from)).is_err());
        }
    }
}

#[cfg(test)]
mod setup_tests {
    use super::*;
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use std::{
        path::Path,
        sync::Arc,
        time::{Duration, Instant},
    };

    fn launch_harness(project: PathBuf, mode: &'static str) -> Harness<'static, App> {
        Harness::builder()
            .with_size(egui::vec2(900.0, 560.0))
            .with_context_setup(|ctx| {
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
                crate::styled(ctx);
            })
            .build_eframe(|cc| {
                let mut app = App::default();
                open_model(
                    &mut app,
                    &cc.egui_ctx,
                    [project.into_os_string(), OsString::from(mode)].into_iter(),
                );
                app
            })
    }

    fn wait_for(harness: &mut Harness<'_, App>, label: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            harness.step();
            if harness.query_by_label(label).is_some() {
                return;
            }
            assert!(Instant::now() < deadline, "missing {label}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn broken_launch_opens_the_colors_sold_visual_on_the_overview_page() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/ripbi-cli/tests/fixtures/broken-visual-pbip/Broken.pbip");
        let mut harness = launch_harness(project, "--broken");
        wait_for(&mut harness, "'Sales'[Color]");
        assert!(harness.state().tab == crate::Tab::Broken);
        harness.get_by_label_contains(
            "field well 'Values' — card visual 'Colors sold' (id 'V2') on page 'Overview'",
        );
        assert!(harness.state().pending_scan_destination.is_none());
    }

    #[test]
    fn lint_launch_opens_the_duplicate_measure_finding_without_starting_a_scan() {
        let project = tempfile::tempdir().unwrap();
        let model = project.path().join("Duplicates.bim");
        let contents = serde_json::json!({"model": {"tables": [{
            "name": "Sales",
            "columns": [{"name": "Amount", "dataType": "double"}],
            "measures": [
                {"name": "Units", "expression": "SUM(Sales[Amount])"},
                {"name": "Quantity", "expression": "sum('Sales'[Amount])"}
            ]
        }]}});
        std::fs::write(&model, contents.to_string()).unwrap();
        std::fs::write(
            project.path().join("ripbi.toml"),
            "[lint]\nprofile = 'essential'\n",
        )
        .unwrap();
        let mut harness = launch_harness(model, "--lint");
        wait_for(&mut harness, "Shared DAX");
        assert!(harness.state().tab == crate::Tab::Lint);
        assert!(harness.state().job.is_none() && harness.state().analysis.is_none());
    }

    #[test]
    fn source_switch_stays_in_place_across_setup_screens() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(900.0, 560.0))
            .with_context_setup(|ctx| {
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .build_eframe(|cc| {
                let mut app = App::default();
                open_model(
                    &mut app,
                    &cc.egui_ctx,
                    [OsString::from("--tenant")].into_iter(),
                );
                app
            });
        harness.run_ok();
        assert!(harness.state().source == crate::Source::Tenant && harness.state().fetch.is_none());
        let positions = |ui: &Harness<'_, App>| {
            [
                ui.get_by_label("Local files").rect(),
                ui.get_by_label("Tenant").rect(),
            ]
        };
        let initial = positions(&harness);
        harness.get_by_label("Local files").click();
        harness.run_ok();
        assert_eq!(positions(&harness), initial);
        let sample =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
        harness.state_mut().set_model(sample);
        wait_for(&mut harness, "AdventureWorks Sales.Report");
        assert_eq!(positions(&harness), initial);
        harness.get_by_label("Tenant").click();
        harness.run_ok();
        assert_eq!(positions(&harness), initial);
    }

    #[test]
    fn setup_previews_the_report_scope_before_analyzing() {
        let project =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
        let mut harness = launch_harness(project, "--setup");
        wait_for(&mut harness, "AdventureWorks Sales.Report");
        assert!(harness.state().analysis.is_none() && harness.state().job.is_none());
        let analyze = harness.get_by_label("Analyze model");
        assert!(!analyze.accesskit_node().is_disabled());
        assert!(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 560.0))
                .contains_rect(analyze.rect())
        );
        let empty = tempfile::tempdir().unwrap();
        harness
            .state_mut()
            .add_reports(vec![empty.path().to_owned()]);
        wait_for(
            &mut harness,
            "No reports found. Add report files, Excel workbooks or a folder to search.",
        );
        assert!(
            harness
                .query_by_label("AdventureWorks Sales.Report")
                .is_none()
        );
        assert!(
            harness
                .get_by_label("Analyze model")
                .accesskit_node()
                .is_disabled()
        );
        harness.state_mut().reports.clear();
        wait_for(&mut harness, "AdventureWorks Sales.Report");
        assert!(
            !harness
                .get_by_label("Analyze model")
                .accesskit_node()
                .is_disabled()
        );
    }

    #[test]
    fn standalone_rdl_setup_scans_the_report_and_keeps_its_lineage_in_scope() {
        let project = tempfile::tempdir().unwrap();
        let report = project.path().join("Invoice.RDL");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../crates/ripbi-cli/tests/fixtures/rdl/Invoice.rdl"),
            &report,
        )
        .unwrap();
        std::fs::write(
            project.path().join("ripbi.toml"),
            "target = \"Unrelated.SemanticModel\"\nreports = [\"Unrelated.Report\"]\n",
        )
        .unwrap();

        let mut harness = launch_harness(report.clone(), "--setup");
        wait_for(&mut harness, "1 report will be checked");
        harness.get_by_label("Lint project");
        assert!(harness.query_by_label("Explore filter paths").is_none());
        harness.get_by_label("Analyze reports").click();
        wait_for(&mut harness, "Scan details");
        assert!(!harness.state().reports_changed());
        let scan = harness.state().analysis.as_ref().unwrap();
        assert_eq!(scan.output.reports, [report.display().to_string()]);
        assert!(scan.output.findings.iter().any(|f| f.kind == "rdl_field"));
        assert!(
            scan.output
                .broken
                .iter()
                .any(|b| b.reason == "rdl_field_not_found")
        );
        assert!(
            ripbi_app::deps::load(&scan.deps, &mut ())
                .unwrap()
                .object_ids()
                .any(|id| matches!(id, ripbi_core::ObjectId::Paginated { .. }))
        );
        assert!(harness.query_by_label("Filter paths").is_none());
        harness.get_by_label("Lint").click();
        wait_for(&mut harness, "No findings to display.");
        harness.get_by_label("Coverage").click();
        harness.run_ok();
        assert!(
            harness
                .query_all_by_label_contains("Invoice.RDL (paginated_report)")
                .next()
                .is_some()
        );
    }

    #[test]
    fn dropping_reports_before_their_model_still_uses_the_model() {
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/ripbi-core/tests/fixtures/xlsx");
        let workbook = fixtures.join("olap-pivot-pbiazure-fields.xlsx");
        let report = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/ripbi-cli/tests/fixtures/rdl/Invoice.rdl");
        let model = fixtures.join("model.bim");
        let mut app = App::default();
        app.add_dropped_paths(vec![workbook.clone()]);
        assert!(app.model.is_none());
        assert!(
            app.error
                .as_deref()
                .unwrap()
                .contains("Open a semantic model")
        );
        app.add_dropped_paths(vec![report.clone(), workbook.clone(), model.clone()]);
        assert_eq!(app.model.as_ref(), Some(&model));
        let (_, reports) = crate::analysis::preview_reports(&model, &app.reports).unwrap();
        assert!(reports.contains(&report) && reports.contains(&workbook));
    }
}
