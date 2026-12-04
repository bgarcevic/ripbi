mod options;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::{self, Color32, RichText, ScrollArea};

use crate::{App, analysis, file_name, model_display_name};

struct ReportRow {
    path: PathBuf,
    label: String,
}

pub(super) fn repeated_report_names(paths: &[impl AsRef<Path>]) -> HashSet<String> {
    let mut seen = HashSet::new();
    let mut repeated = HashSet::new();
    for path in paths {
        let name = file_name(path.as_ref());
        if !seen.insert(name.clone()) {
            repeated.insert(name);
        }
    }
    repeated
}

pub(super) fn report_label(path: &Path, repeated: &HashSet<String>) -> String {
    let name = file_name(path);
    if repeated.contains(&name) {
        path.display().to_string()
    } else {
        name
    }
}

fn report_rows(paths: Vec<PathBuf>) -> Vec<ReportRow> {
    let repeated = repeated_report_names(&paths);
    paths
        .into_iter()
        .map(|path| {
            let label = report_label(&path, &repeated);
            ReportRow { path, label }
        })
        .collect()
}

struct ReportPlan {
    folder: PathBuf,
    rows: Vec<ReportRow>,
}

type Reports = Result<ReportPlan, String>;

pub(super) struct Preview {
    inputs: Vec<PathBuf>,
    state: Discovery,
}

enum Discovery {
    Finding(Receiver<Reports>),
    Ready(Reports),
}

impl Preview {
    fn start(ctx: &egui::Context, model: PathBuf, inputs: Vec<PathBuf>) -> Self {
        let (send, receive) = channel();
        let ctx = ctx.clone();
        let reports = inputs.clone();
        std::thread::spawn(move || {
            let plan =
                analysis::preview_reports(&model, &reports).map(|(folder, paths)| ReportPlan {
                    folder,
                    rows: report_rows(paths),
                });
            let _ = send.send(plan);
            ctx.request_repaint();
        });
        Self {
            inputs,
            state: Discovery::Finding(receive),
        }
    }

    pub(super) fn scope_changed(&self, inputs: &[PathBuf], last: &analysis::Analysis) -> bool {
        if self.inputs != inputs {
            return false;
        }
        let Discovery::Ready(Ok(ReportPlan { rows, .. })) = &self.state else {
            return false;
        };
        if rows.len() != last.report_coverage.len() {
            return true;
        }
        let previous: HashSet<_> = last
            .report_coverage
            .iter()
            .map(|report| &report.path)
            .collect();
        rows.iter().any(|row| !previous.contains(&row.path))
    }

    fn poll(&mut self) {
        if let Discovery::Finding(job) = &self.state {
            self.state = match job.try_recv() {
                Ok(reports) => Discovery::Ready(reports),
                Err(TryRecvError::Disconnected) => {
                    Discovery::Ready(Err("Report discovery stopped unexpectedly.".into()))
                }
                Err(TryRecvError::Empty) => return,
            };
        }
    }
}

impl Discovery {
    /// Returns true if the user requests a new search after a discovery error.
    fn show(&self, ui: &mut egui::Ui) -> bool {
        match self {
            Self::Finding(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Finding reports…");
                });
            }
            Self::Ready(Err(error)) => {
                ui.label(error);
                return ui.button("Retry discovery").clicked();
            }
            Self::Ready(Ok(plan)) if plan.rows.is_empty() => {
                ui.label(
                    "No reports found. Add report files, Excel workbooks or a folder to search.",
                );
            }
            Self::Ready(Ok(ReportPlan { rows, .. })) => {
                let noun = if rows.len() == 1 { "report" } else { "reports" };
                ui.weak(format!("{} {noun} will be checked", rows.len()));
                ScrollArea::vertical()
                    .id_salt("planned-reports")
                    .max_height(136.0)
                    .show(ui, |ui| {
                        for row in rows {
                            ui.label(&row.label)
                                .on_hover_text(row.path.display().to_string());
                        }
                    });
            }
        }
        false
    }
}

impl App {
    /// Setup and the sidebar use the scan's own discovery to enable Analyze model.
    pub(super) fn scan_readiness(&mut self, ctx: &egui::Context) -> Result<(), &'static str> {
        if self.busy() {
            return Err("Wait for the current operation to finish.");
        }
        let model = self
            .model
            .as_ref()
            .ok_or("Select a local semantic model in Edit inputs.")?;
        if self
            .setup_preview
            .as_ref()
            .is_some_and(|p| p.inputs != self.reports)
        {
            self.setup_preview = None;
        }
        let preview = self
            .setup_preview
            .get_or_insert_with(|| Preview::start(ctx, model.clone(), self.reports.clone()));
        preview.poll();
        match &preview.state {
            Discovery::Finding(_) => Err("Looking for connected reports…"),
            Discovery::Ready(Err(_)) => Err("Check the model and reports in Edit inputs."),
            Discovery::Ready(Ok(plan)) if plan.rows.is_empty() => {
                Err("Add a connected report in Edit inputs to analyze this model.")
            }
            Discovery::Ready(Ok(_)) => Ok(()),
        }
    }

    pub(super) fn setup_form(&mut self, ui: &mut egui::Ui) {
        let Some(model) = self.model.clone() else {
            return;
        };
        let standalone_rdl = ripbi_core::ingest::is_rdl(&model);
        ui.heading(
            RichText::new(model_display_name(&model))
                .size(30.0)
                .strong(),
        );
        ui.horizontal_wrapped(|ui| {
            ui.weak(file_name(&model))
                .on_hover_text(model.display().to_string());
            self.model_picker(ui, !standalone_rdl);
        });
        if self.model.as_ref() != Some(&model) {
            return;
        }
        ui.add_space(16.0);
        let scan_ready = self.scan_readiness(ui.ctx()).is_ok();
        let card = egui::Frame::group(ui.style())
            .fill(ui.visuals().panel_fill)
            .inner_margin(16)
            .corner_radius(10);
        let retry = card
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.heading("Reports to check");
                ui.add_space(6.0);
                let retry = self
                    .setup_preview
                    .as_ref()
                    .is_some_and(|preview| preview.state.show(ui));
                ui.add_space(8.0);
                ui.separator();
                self.report_controls(ui);
                retry
            })
            .inner;
        if retry {
            self.setup_preview = None;
        }
        let plan = self
            .setup_preview
            .as_ref()
            .and_then(|preview| match &preview.state {
                Discovery::Ready(Ok(plan)) if preview.inputs == self.reports => Some(plan),
                _ => None,
            });
        let ready = scan_ready && plan.is_some();
        options::show(
            ui,
            plan.map(|plan| plan.folder.as_path()),
            standalone_rdl,
            &mut self.scan_options,
        );
        let after_scan = self.analysis.is_some();
        if after_scan {
            ui.add_space(8.0);
            if let Some(change) = self.pending_input_change() {
                ui.colored_label(
                    crate::hue(ui, crate::Tone::Warn),
                    format!("{change}. Analyze again to update your results."),
                );
            } else if ready {
                ui.weak("The scan inputs match the last scan.");
            }
        }
        ui.add_space(14.0);
        ui.horizontal_wrapped(|ui| {
            let primary = egui::Button::new(
                RichText::new(if after_scan {
                    "Analyze again"
                } else if standalone_rdl {
                    "Analyze reports"
                } else {
                    "Analyze model"
                })
                .color(Color32::WHITE),
            )
            .min_size(crate::SETUP_ACTION_SIZE)
            .fill(Color32::from_rgb(35, 105, 66));
            if ui.add_enabled(ready, primary).clicked() {
                self.start(ui.ctx());
            }
            if ui
                .add(egui::Button::new("Lint project").min_size(crate::SETUP_ACTION_SIZE))
                .clicked()
            {
                self.open_lint(ui.ctx());
            }
            if !standalone_rdl
                && ui
                    .add(
                        egui::Button::new("Explore filter paths")
                            .min_size(crate::SETUP_ACTION_SIZE),
                    )
                    .on_hover_text("Explore model relationships without scanning reports")
                    .clicked()
            {
                self.open_filter_paths(ui.ctx());
            }
        });
    }

    pub(super) fn open_filter_paths(&mut self, ctx: &egui::Context) {
        self.tab = crate::Tab::FilterPaths;
        self.editing_inputs = false;
        if self.analysis.is_some() || self.model_paths.is_some() || self.path_job.is_some() {
            return;
        }
        let Some(model) = self.lint.resolved_model().or(self.model.as_deref()) else {
            return;
        };
        let model = model.to_owned();
        let (send, receive) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = ripbi_app::filter_paths::load(Path::new("."), Some(&model), true, &mut ())
                .map_err(|error| error.to_string());
            let _ = send.send(result);
            ctx.request_repaint();
        });
        self.path_job = Some(receive);
        self.error = None;
    }
}
