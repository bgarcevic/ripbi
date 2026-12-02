use std::ffi::OsString;
use std::path::{PathBuf, absolute};

use eframe::egui;

use crate::App;

pub(super) struct FilterPathPreset {
    pub source: String,
    pub target: String,
    pub include_inactive: bool,
}

enum Launch {
    Tenant,
    Local {
        setup: bool,
        model: PathBuf,
        filter_path: Option<FilterPathPreset>,
    },
}

fn parse(args: impl Iterator<Item = OsString>) -> Result<Option<Launch>, String> {
    // Older versions of macOS pass a process serial number when Finder launches an app.
    let mut args = args
        .filter(|arg| !(cfg!(target_os = "macos") && arg.as_encoded_bytes().starts_with(b"-psn_")));
    let mut setup = false;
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
        if model.is_some() || setup || source.is_some() || target.is_some() || include_inactive {
            return Err("Use --tenant on its own to open Tenant setup.".into());
        }
        return Ok(Some(Launch::Tenant));
    }
    let filter_path = match (source, target) {
        (None, None) if !include_inactive => None,
        (Some(source), Some(target)) => Some(FilterPathPreset {
            source,
            target,
            include_inactive,
        }),
        _ => return Err("Specify both --from and --to to open Filter paths.".into()),
    };
    if setup && filter_path.is_some() {
        return Err("Use --setup alone with a model path.".into());
    }
    match model {
        Some(path) => {
            let model = absolute(&path)
                .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
            Ok(Some(Launch::Local {
                model,
                filter_path,
                setup,
            }))
        }
        None if setup => Err("Provide a model path to open setup.".into()),
        None if filter_path.is_some() => Err("Provide a model path to open Filter paths.".into()),
        None => Ok(None),
    }
}

/// Open the requested setup screen or launch a local model scan.
pub fn open_model(app: &mut App, ctx: &egui::Context, args: impl Iterator<Item = OsString>) {
    match parse(args) {
        Ok(Some(Launch::Tenant)) => app.source = crate::Source::Tenant,
        Ok(Some(Launch::Local {
            model,
            filter_path,
            setup,
        })) => {
            app.set_model(model);
            app.pending_filter_path = filter_path;
            if !setup {
                app.start(ctx);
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
        assert!(harness.state().pending_filter_path.is_none());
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

    fn setup_harness() -> Harness<'static, App> {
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
                let project = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../samples/AdventureWorks Sales.pbip");
                open_model(
                    &mut app,
                    &cc.egui_ctx,
                    [OsString::from("--setup"), project.into_os_string()].into_iter(),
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
        let mut harness = setup_harness();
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
            "No reports found. Add a report project or a folder to search before analyzing.",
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
}
